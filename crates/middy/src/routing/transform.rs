use super::notes::{self, ChannelMode, NoteAction, NoteFormat, NoteKey};
use super::{classify, invalid, message_wire_bytes, remap, Delivery, Router};
use crate::events::{self, Payload};
use crate::messages::{AnyMessage, Message};
use crate::midi;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

pub(crate) type Transform<'a> = dyn FnMut(Payload) -> midi::Result<Vec<Payload>> + 'a;

/// A transform can filter an input, replace it or produce several messages.
/// Use a payload, Option, array or Vec. A fallible result belongs outside
/// the collection so an error cannot silently turn into an empty iterator.
pub trait ForwardMessages {
    /// Messages in delivery order.
    fn into_messages(self) -> Vec<Payload>;
}

impl ForwardMessages for Payload {
    fn into_messages(self) -> Vec<Payload> {
        vec![self]
    }
}
impl ForwardMessages for Option<Payload> {
    fn into_messages(self) -> Vec<Payload> {
        self.into_iter().collect()
    }
}
impl ForwardMessages for Vec<Payload> {
    fn into_messages(self) -> Vec<Payload> {
        self
    }
}
impl<const N: usize> ForwardMessages for [Payload; N] {
    fn into_messages(self) -> Vec<Payload> {
        self.into()
    }
}

// Count empty mappings too. A missing key-up must not grow the map forever.
const PAIR_LIMIT: usize = 65_536;
type Key = (Arc<str>, NoteKey);
type Press = Vec<(u64, NoteKey)>;

#[derive(Clone, Default)]
pub(super) struct Pairs {
    channel: Option<u8>,
    presses: BTreeMap<Key, VecDeque<Press>>,
    size: usize,
    // If a release is queued before the attack reaches the device, its fate
    // depends on the attack. Do not replay an orphan release after expiry.
    pending: BTreeMap<u64, Option<u64>>,
    generations: BTreeMap<u64, u64>,
    suppressed: BTreeSet<u64>,
}

impl Pairs {
    pub(super) fn new(channel: Option<u8>) -> Box<Self> {
        Box::new(Self {
            channel,
            ..Default::default()
        })
    }

    fn press(&mut self, key: Key, attacks: Press) -> midi::Result<()> {
        self.size += 1 + attacks.len();
        if self.size > PAIR_LIMIT {
            return Err(invalid("too many outstanding transformed notes").into());
        }
        for (id, _) in &attacks {
            self.pending.insert(*id, None);
        }
        self.presses.entry(key).or_default().push_back(attacks);
        Ok(())
    }

    fn release(&mut self, key: Key, first_id: u64, velocity: u16) -> Option<Vec<Payload>> {
        let queue = self.presses.get_mut(&key)?;
        let press = queue.pop_front()?;
        if queue.is_empty() {
            self.presses.remove(&key);
        }
        self.size -= 1 + press.len();
        Some(
            press
                .into_iter()
                .enumerate()
                .map(|(index, (attack, note))| {
                    if let Some(release) = self.pending.get_mut(&attack) {
                        *release = Some(first_id + index as u64);
                    } else if let Some(generation) = self.generations.remove(&attack) {
                        self.generations.insert(first_id + index as u64, generation);
                    }
                    let Payload::Message(AnyMessage::NoteOff(off)) = note.release() else {
                        unreachable!()
                    };
                    let velocity = match (key.1.channel.format, note.channel.format) {
                        (NoteFormat::Midi2(_), NoteFormat::Midi2(_)) => velocity,
                        (NoteFormat::Midi2(_), _) => velocity >> 9,
                        (_, NoteFormat::Midi2(_)) => {
                            crate::translation::scale_up(velocity.into(), 7, 16).unwrap() as u16
                        }
                        _ => velocity,
                    };
                    off.with_velocity(velocity.into())
                        .expect("validated release velocity")
                        .into()
                })
                .collect(),
        )
    }

    pub(super) fn completed(&mut self, delivery: &Delivery, generation: Option<u64>) {
        self.generations.remove(&delivery.id);
        self.suppressed.remove(&delivery.id);
        match (self.pending.remove(&delivery.id), generation) {
            (Some(release), Some(stamp)) if stamp != 0 => {
                self.generations
                    .insert(release.unwrap_or(delivery.id), stamp);
            }
            (Some(Some(release)), None) => {
                self.suppressed.insert(release);
            }
            (Some(None), None) => {
                for press in self.presses.values_mut().flatten() {
                    let before = press.len();
                    press.retain(|(id, _)| *id != delivery.id);
                    self.size -= before - press.len();
                }
            }
            _ => {}
        }
    }

    pub(super) fn disconnect(&mut self, stream: &str) {
        self.presses.retain(|key, queue| {
            if !events::source_matches(stream, Some(&key.0)) {
                return true;
            }
            for press in queue {
                self.size -= 1 + press.len();
                for (id, _) in press {
                    self.pending.remove(id);
                    self.generations.remove(id);
                }
            }
            false
        });
    }

    // A transform may split one key over several output channels. Channel
    // mode messages affect only the pitches sent to that channel.
    fn reset(&mut self, matches: impl Fn(NoteKey) -> bool) {
        self.presses.retain(|_, queue| {
            queue.retain_mut(|press| {
                let before = press.len();
                press.retain(|(id, note)| {
                    if !matches(*note) {
                        return true;
                    }
                    self.pending.remove(id);
                    self.generations.remove(id);
                    false
                });
                self.size -= before - press.len();
                if before > 0 && press.is_empty() {
                    self.size -= 1;
                    return false;
                }
                true
            });
            !queue.is_empty()
        });
    }
}

impl Router {
    pub(super) fn paired_release(&self, id: u64) -> Option<u64> {
        self.pairs.as_ref()?.generations.get(&id).copied()
    }

    pub(super) fn is_suppressed(&self, delivery: &Delivery) -> bool {
        self.pairs
            .as_ref()
            .is_some_and(|p| p.suppressed.contains(&delivery.id))
    }

    pub(super) fn transform(
        &mut self,
        input: Payload,
        callback: &mut Transform<'_>,
    ) -> midi::Result<()> {
        let Some(info) = self.select(&input)? else {
            return Ok(());
        };
        let route = &self.routes[0];
        let metadata = input.metadata().expect("selected source").clone();
        let stream = metadata.stream.as_ref().unwrap();
        let mut attack = None;
        let mut releases = None;
        if let Some(pairs) = &mut self.pairs {
            match notes::classify(&input, None, info.encoding) {
                Some(NoteAction::On(key)) => attack = Some((stream.clone(), key)),
                Some(NoteAction::Off(key)) => {
                    let velocity = match &input {
                        Payload::Message(AnyMessage::NoteOff(m)) => m.velocity(),
                        _ => 0,
                    };
                    releases = pairs.release((stream.clone(), key), self.report.admitted, velocity);
                }
                _ => {}
            }
        }
        let outputs = match releases {
            Some(notes) => notes,
            None => callback(input)?,
        };
        let count = outputs.len();
        let end = self
            .report
            .admitted
            .checked_add(count as u64)
            .ok_or_else(|| invalid("delivery count exhausted"))?;
        let mut bytes = self.report.queued_bytes;
        let mut staged = Vec::new();
        if count <= self.event_limit - self.queue.len() {
            for event in outputs {
                event.validate()?;
                let event = event
                    .resolve_channel(None)?
                    .with_metadata(metadata.clone())?;
                let outgoing = classify(&event)?;
                if outgoing.encoding != route.encoding || !outgoing.forwardable {
                    return Err(invalid(
                        "transform must return routable messages with the input encoding",
                    )
                    .into());
                }
                let message = remap(&event, route, &outgoing)?;
                let wire_bytes = match &message {
                    Payload::Message(m) => message_wire_bytes(m, &outgoing)?,
                    Payload::Ump(_) => outgoing.ump_bytes,
                    Payload::Command(_) => unreachable!(),
                };
                bytes = bytes.saturating_add(wire_bytes);
                if bytes > self.byte_limit {
                    break;
                }
                staged.push(Delivery {
                    id: self.report.admitted + staged.len() as u64,
                    route: route.name.clone(),
                    destination: route.destination.clone(),
                    message,
                    wire_bytes,
                });
            }
        }
        let report = self.report.routes.get_mut(&route.name).unwrap();
        if staged.len() != count {
            self.report.capacity_rejections += count as u64;
            report.capacity_rejections += count as u64;
            return Err(invalid("transform exceeds routing queue capacity").into());
        }
        if let Some(pairs) = &mut self.pairs {
            let mut attacks = Vec::new();
            for delivery in &staged {
                match notes::classify(&delivery.message, pairs.channel, info.encoding) {
                    Some(NoteAction::On(key)) if attack.is_some() => {
                        attacks.push((delivery.id, key))
                    }
                    Some(NoteAction::SystemReset(group)) => {
                        let matches = |key: NoteKey| key.channel.format.group() == group;
                        pairs.reset(matches);
                        attacks.retain(|(_, note)| !matches(*note));
                    }
                    Some(NoteAction::ChannelMode(
                        channel,
                        ChannelMode::AllSoundOff | ChannelMode::AllNotesOff,
                    )) => {
                        let matches = |key: NoteKey| {
                            key.channel.format.group() == channel.format.group()
                                && key.channel.channel == channel.channel
                        };
                        pairs.reset(matches);
                        attacks.retain(|(_, note)| !matches(*note));
                    }
                    _ => {}
                }
            }
            if let Some(key) = attack {
                pairs.press(key, attacks)?;
            }
        }
        if count == 0 {
            self.report.filtered += 1;
        }
        report.admitted += count as u64;
        self.report.admitted = end;
        self.queue.extend(staged);
        self.report.pending = self.queue.len();
        self.report.queued_bytes = bytes;
        Ok(())
    }
}

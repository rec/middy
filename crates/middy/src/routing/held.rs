use super::notes::{classify, ChannelKey, ChannelMode, NoteAction, NoteFormat, NoteKey, Pedal};
use super::{Delivery, Encoding};
use crate::{drivers::Sender, events, messages::Message};
use std::collections::{BTreeMap, VecDeque};

// Versions can share a pitch on the same UMP group and channel. Preserve the
// original version for the release, but exclude it from the collision key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Control {
    Note(u8),
    Pedal(Pedal),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Address {
    output: usize,
    group: Option<u8>,
    channel: u8,
    control: Control,
}

struct Owner {
    source: String,
    format: NoteFormat,
    count: usize,
}

#[derive(Default)]
struct Hold {
    owners: Vec<Owner>,
    deferred: Vec<(NoteFormat, usize)>,
}

#[derive(Default)]
pub(super) struct Held {
    bindings: BTreeMap<String, (usize, Option<u8>)>,
    destinations: Vec<String>,
    holds: BTreeMap<Address, Hold>,
    pub(super) sharing: bool,
    pub(super) ready: VecDeque<(Delivery, usize)>,
}

impl Held {
    pub(super) fn new<'a, S: Sender + 'a>(
        outputs: impl IntoIterator<Item = (&'a str, &'a S)>,
    ) -> Self {
        let mut held = Self::default();
        let mut aliases = BTreeMap::new();
        for (name, sender) in outputs {
            held.bind(name, sender, &mut aliases);
        }
        held
    }

    fn bind(&mut self, name: &str, sender: &impl Sender, aliases: &mut BTreeMap<usize, usize>) {
        let next = self.destinations.len();
        let output = sender
            .routing_identity()
            .map_or(next, |id| *aliases.entry(id).or_insert(next));
        if output == next {
            self.destinations.push(name.to_owned());
        }
        self.bindings
            .insert(name.to_owned(), (output, sender.routing_channel()));
    }

    pub(super) fn destination<'a>(&'a self, name: &'a str) -> &'a str {
        self.bindings
            .get(name)
            .map_or(name, |(id, _)| &self.destinations[*id])
    }

    pub(super) fn observe(&mut self, d: &Delivery, confirmed: bool) {
        let Some(&(output, channel)) = self.bindings.get(&d.destination) else {
            return;
        };
        let events::Payload::Message(message) = &d.message else {
            return;
        };
        let encoding = if message.group().is_some() {
            Encoding::Ump
        } else {
            Encoding::Midi1Bytes
        };
        let Some(action) = classify(&d.message, channel, encoding) else {
            return;
        };
        let (key, control, down) = match action {
            NoteAction::On(k) => (k.channel, Control::Note(k.note), true),
            NoteAction::Off(k) => (k.channel, Control::Note(k.note), false),
            NoteAction::Pedal(k, p, down) => (k, Control::Pedal(p), down),
            NoteAction::SystemReset(group) => {
                self.holds
                    .retain(|a, _| a.output != output || a.group != group);
                self.refresh_sharing();
                return;
            }
            NoteAction::ChannelMode(k, mode) => {
                self.holds.retain(|a, _| {
                    a.output != output
                        || a.group != k.format.group()
                        || a.channel != k.channel
                        || match mode {
                            ChannelMode::ResetAllControllers => {
                                matches!(a.control, Control::Note(_))
                            }
                            ChannelMode::AllNotesOff | ChannelMode::AllSoundOff => {
                                matches!(a.control, Control::Pedal(_))
                            }
                        }
                });
                self.refresh_sharing();
                return;
            }
        };
        let Some(source) = d.message.stream() else {
            return;
        };
        let address = Address {
            output,
            group: key.format.group(),
            channel: key.channel,
            control,
        };
        if down {
            if !confirmed {
                return;
            }
            let hold = self.holds.entry(address).or_default();
            if let Some(owner) = hold
                .owners
                .iter_mut()
                .find(|o| o.source == source && o.format == key.format)
            {
                if matches!(control, Control::Note(_)) {
                    owner.count += 1;
                }
            } else {
                hold.owners.push(Owner {
                    source: source.into(),
                    format: key.format,
                    count: 1,
                });
            }
        } else if let Some(hold) = self.holds.get_mut(&address) {
            if let Some(i) = hold
                .owners
                .iter()
                .position(|o| o.source == source && o.format == key.format)
            {
                hold.owners[i].count -= 1;
                if hold.owners[i].count == 0 {
                    hold.owners.swap_remove(i);
                }
            }
            if hold.owners.is_empty() {
                let deferred = !hold.deferred.is_empty();
                Self::release(&self.destinations[output], address, hold, &mut self.ready);
                self.holds.remove(&address);
                if deferred {
                    self.refresh_sharing();
                }
            }
        }
    }

    pub(super) fn disconnect(&mut self, stream: &str) {
        self.holds.retain(|&address, hold| {
            let mut i = 0;
            while i < hold.owners.len() {
                if events::source_matches(stream, Some(&hold.owners[i].source)) {
                    let owner = hold.owners.swap_remove(i);
                    // A shared pedal is a switch. Its remaining owner will lift it.
                    if matches!(address.control, Control::Note(_)) || hold.owners.is_empty() {
                        if let Some((_, count)) = hold
                            .deferred
                            .iter_mut()
                            .find(|(format, _)| *format == owner.format)
                        {
                            *count += owner.count;
                        } else {
                            hold.deferred.push((owner.format, owner.count));
                        }
                    }
                } else {
                    i += 1;
                }
            }
            if !hold.owners.is_empty() {
                return true;
            }
            Self::release(
                &self.destinations[address.output],
                address,
                hold,
                &mut self.ready,
            );
            false
        });
        self.refresh_sharing();
    }

    fn refresh_sharing(&mut self) {
        self.sharing = self.holds.values().any(|hold| !hold.deferred.is_empty());
    }

    fn release(
        destination: &str,
        address: Address,
        hold: &mut Hold,
        ready: &mut VecDeque<(Delivery, usize)>,
    ) {
        for (format, count) in hold.deferred.drain(..) {
            let channel = ChannelKey {
                format,
                channel: address.channel,
            };
            let event = match address.control {
                Control::Note(note) => NoteKey { channel, note }.release(),
                Control::Pedal(pedal) => channel.pedal_off(pedal),
            };
            let wire_bytes = match format {
                NoteFormat::Midi1 => 3,
                NoteFormat::UmpMidi1(_) => 4,
                NoteFormat::Midi2(_) => 8,
            };
            ready.push_back((
                Delivery {
                    id: u64::MAX,
                    route: String::new(),
                    destination: destination.to_owned(),
                    message: event,
                    wire_bytes,
                },
                count,
            ));
        }
    }
}

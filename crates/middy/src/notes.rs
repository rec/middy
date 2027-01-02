mod pitch;
use crate::{
    events::{InputItemRef, Payload},
    messages::{self, Message},
};
pub use pitch::{IntoNote, Note, NoteNamer, NoteOverflow, NoteRangeError, TransposeOptions, NAMER};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
#[doc = notes_doc!(NoteState)]
pub struct NoteState {
    #[doc = notes_doc!(NoteState.note)]
    pub note: crate::Note,
    #[doc = notes_doc!(NoteState.held)]
    pub held: u64,
    #[doc = notes_doc!(NoteState.released)]
    pub released: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[doc = notes_doc!(ChannelState)]
pub struct ChannelState {
    #[doc = notes_doc!(ChannelState.source)]
    pub source: String,
    #[doc = notes_doc!(ChannelState.group)]
    pub group: Option<u8>,
    #[doc = notes_doc!(ChannelState.channel)]
    pub channel: u8,
    #[doc = notes_doc!(ChannelState.version)]
    pub version: u8,
    #[doc = notes_doc!(ChannelState.notes)]
    pub notes: Vec<NoteState>,
    #[doc = notes_doc!(ChannelState.sustain)]
    pub sustain: Option<u32>,
    #[doc = notes_doc!(ChannelState.sostenuto)]
    pub sostenuto: Option<u32>,
    #[doc = notes_doc!(ChannelState.unmatched_releases)]
    pub unmatched_releases: u64,
    #[doc = notes_doc!(ChannelState.uncertain)]
    pub uncertain: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[doc = notes_doc!(Report)]
pub struct Report {
    #[doc = notes_doc!(Report.channels)]
    pub channels: Vec<ChannelState>,
    #[doc = notes_doc!(Report.omitted_events)]
    pub omitted_events: u64,
    #[doc = notes_doc!(Report.boundaries)]
    pub boundaries: u64,
}

#[derive(Clone, Debug)]
#[doc = notes_doc!(Tracker)]
pub struct Tracker {
    detail_limit: usize,
    channels: BTreeMap<(String, Option<u8>, u8, u8), Channel>,
    // Index zero tracks ungrouped traffic.
    sources: BTreeMap<String, [bool; 17]>,
    omitted_events: u64,
    boundaries: u64,
}

impl Default for Tracker {
    fn default() -> Self {
        Self {
            detail_limit: 128,
            channels: BTreeMap::new(),
            sources: BTreeMap::new(),
            omitted_events: 0,
            boundaries: 0,
        }
    }
}

impl Tracker {
    #[doc = notes_doc!(Tracker.new)]
    pub fn new(detail_limit: usize) -> std::io::Result<Self> {
        if detail_limit == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "detail limit must be positive",
            ));
        }
        Ok(Self {
            detail_limit,
            ..Self::default()
        })
    }

    #[doc = notes_doc!(Tracker.feed)]
    pub fn feed<'a>(&mut self, item: impl Into<InputItemRef<'a>>) -> std::io::Result<()> {
        match item.into() {
            InputItemRef::Message(message) => {
                let stream = message.stream().ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "message requires a stream",
                    )
                })?;
                self.observe(
                    stream,
                    message,
                    message.timestamp().map(|t| t.clock.identity()),
                );
            }
            InputItemRef::Diagnostic(d) => self.invalidate(&d.stream),
        }
        Ok(())
    }
    #[doc = notes_doc!(Tracker.snapshot)]
    pub fn snapshot(&self) -> Report {
        Report {
            channels: self.channels.iter().map(|(k, v)| v.snapshot(k)).collect(),
            omitted_events: self.omitted_events,
            boundaries: self.boundaries,
        }
    }

    #[doc = notes_doc!(Tracker.channel_states)]
    pub fn channel_states(
        &self,
        source: &str,
        group: Option<u8>,
        channel: u8,
    ) -> Vec<ChannelState> {
        self.channels
            .iter()
            .filter(|(k, _)| k.0 == source && k.1 == group && k.2 == channel)
            .map(|(k, v)| v.snapshot(k))
            .collect()
    }

    #[doc = notes_doc!(Tracker.invalidate)]
    pub fn invalidate(&mut self, source: &str) {
        let limit = self.detail_limit;
        self.boundaries = self.boundaries.saturating_add(1);
        if let Some(uncertain) = self.admit_source(source, limit) {
            uncertain.fill(true);
        }
        for (k, c) in &mut self.channels {
            if k.0 == source {
                c.invalidate();
            }
        }
    }

    /// Only note/pedal/mode messages admit a channel. Limits never evict a
    /// previously admitted channel; omitted_events counts untracked messages.
    pub(crate) fn observe(&mut self, source: &str, message: &Payload, clock: Option<&str>) {
        let limit = self.detail_limit;
        if let Some(clock) = clock {
            if self
                .channels
                .iter()
                .any(|(k, c)| k.0 == source && c.clock.as_deref().is_some_and(|v| v != clock))
            {
                self.invalidate(source);
            }
            for (k, c) in &mut self.channels {
                if k.0 == source {
                    c.clock = Some(clock.into());
                }
            }
        }
        let Some((group, version, channel, action)) = action(message) else {
            return;
        };
        let Some(uncertain) = self.admit_source(source, limit) else {
            return;
        };
        let group_index = usize::from(group.unwrap_or(0));
        if matches!(action, Action::Reset) {
            uncertain[group_index] = true;
            self.boundaries = self.boundaries.saturating_add(1);
            for (k, c) in &mut self.channels {
                if k.0 == source && k.1 == group {
                    c.invalidate();
                }
            }
            return;
        }
        let uncertain = uncertain[group_index];
        let key = (source.into(), group, channel, version);
        if !self.channels.contains_key(&key) && self.channels.len() >= limit {
            self.omitted_events = self.omitted_events.saturating_add(1);
            return;
        }
        let c = self.channels.entry(key).or_insert_with(|| Channel {
            uncertain,
            ..Channel::default()
        });
        if let Some(clock) = clock {
            c.clock = Some(clock.into());
        }
        match action {
            Action::On(note) => {
                let count = &mut c.notes[usize::from(note)].0;
                c.uncertain |= *count == u64::MAX;
                *count = count.saturating_add(1);
            }
            Action::Off(note) => {
                let n = &mut c.notes[usize::from(note)];
                if n.0 == 0 {
                    c.unmatched_releases = c.unmatched_releases.saturating_add(1);
                    c.uncertain = true;
                } else {
                    n.0 -= 1;
                    c.uncertain |= n.1 == u64::MAX;
                    n.1 = n.1.saturating_add(1);
                }
            }
            Action::Control(controller, value) => match controller {
                64 => c.sustain = Some(value),
                66 => c.sostenuto = Some(value),
                120 => {
                    for n in &mut c.notes {
                        n.0 = 0;
                    }
                }
                121 => {
                    c.sustain = None;
                    c.sostenuto = None;
                }
                123..=127 => {
                    for n in &mut c.notes {
                        c.uncertain |= n.1.checked_add(n.0).is_none();
                        n.1 = n.1.saturating_add(n.0);
                        n.0 = 0;
                    }
                }
                _ => unreachable!("selected control"),
            },
            Action::Reset => unreachable!("reset handled before channel admission"),
        }
    }

    fn admit_source(&mut self, source: &str, limit: usize) -> Option<&mut [bool; 17]> {
        if !self.sources.contains_key(source) && self.sources.len() >= limit {
            self.omitted_events = self.omitted_events.saturating_add(1);
            return None;
        }
        Some(self.sources.entry(source.into()).or_default())
    }
}

#[derive(Clone, Debug)]
struct Channel {
    notes: [(u64, u64); 128],
    sustain: Option<u32>,
    sostenuto: Option<u32>,
    unmatched_releases: u64,
    uncertain: bool,
    clock: Option<String>,
}
impl Default for Channel {
    fn default() -> Self {
        Self {
            notes: [(0, 0); 128],
            sustain: None,
            sostenuto: None,
            unmatched_releases: 0,
            uncertain: false,
            clock: None,
        }
    }
}
impl Channel {
    fn snapshot(&self, key: &(String, Option<u8>, u8, u8)) -> ChannelState {
        ChannelState {
            source: key.0.clone(),
            group: key.1,
            channel: key.2,
            version: key.3,
            notes: self
                .notes
                .iter()
                .enumerate()
                .filter(|(_, n)| n.0 != 0 || n.1 != 0)
                .map(|(n, c)| NoteState {
                    note: crate::Note::from_number(n as u8),
                    held: c.0,
                    released: c.1,
                })
                .collect(),
            sustain: self.sustain,
            sostenuto: self.sostenuto,
            unmatched_releases: self.unmatched_releases,
            uncertain: self.uncertain,
        }
    }
    fn invalidate(&mut self) {
        *self = Self {
            uncertain: true,
            ..Self::default()
        };
    }
}

enum Action {
    On(u8),
    Off(u8),
    Control(u8, u32),
    Reset,
}

fn action(message: &Payload) -> Option<(Option<u8>, u8, u8, Action)> {
    let Payload::Message(v) = message else {
        return None;
    };
    midi1(v).map(|(c, a)| (v.group(), v.version(), c, a))
}
fn midi1(message: &messages::AnyMessage) -> Option<(u8, Action)> {
    use messages::AnyMessage::*;
    match message {
        NoteOn(v) if v.version() == 2 || v.velocity() != 0 => {
            Some((v.channel()?, Action::On(v.note().number())))
        }
        NoteOn(v) => Some((v.channel()?, Action::Off(v.note().number()))),
        NoteOff(v) => Some((v.channel()?, Action::Off(v.note().number()))),
        ControlChange(v) if selected_control(v.controller()) => {
            Some((v.channel()?, Action::Control(v.controller(), v.value())))
        }
        SystemReset(_) => Some((0, Action::Reset)),
        _ => None,
    }
}
fn selected_control(controller: u8) -> bool {
    matches!(controller, 64 | 66 | 120 | 121 | 123..=127)
}

macro_rules! constant {
    ($upper:ident, $lower:ident, $number:literal, $name:literal) => {
        #[allow(non_upper_case_globals)]
        #[doc = concat!($name, " (MIDI ", stringify!($number), ").")]
        pub const $upper: Note = Note::literal(&($number, $name));
        #[allow(non_upper_case_globals)]
        #[doc = concat!($name, " (MIDI ", stringify!($number), ").")]
        pub const $lower: Note = $upper;
    };
}
include!("notes/constants.rs");

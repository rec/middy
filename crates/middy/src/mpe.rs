pub use crate::event_views::Mpe as Tracker;
use crate::messages::{AnyMessage, Command, ParameterSet, ValueError};
use crate::transport::{Encoding, Packet};
use std::collections::BTreeSet;

// Both playback loops track attempted attacks and confirmed releases so they
// can clean up an interrupted lower-zone phrase. These updates depend on send order.
#[doc(hidden)]
pub struct PlaybackState {
    members: u8,
    encoding: Encoding,
    sounding: BTreeSet<(u8, u8)>,
}

impl PlaybackState {
    pub fn new(members: u8, encoding: Encoding) -> Self {
        Self {
            members,
            encoding,
            sounding: BTreeSet::new(),
        }
    }

    /// Assume an attack may sound even when the driver reports an error.
    pub fn attempt(&mut self, message: &crate::events::Payload) {
        if let crate::events::Payload::Message(AnyMessage::NoteOn(note)) = message {
            if let Some(channel) = note.channel() {
                self.sounding.insert((channel, note.note().number()));
            }
        }
    }

    pub fn confirm(&mut self, message: &crate::events::Payload) {
        if let crate::events::Payload::Message(AnyMessage::NoteOff(note)) = message {
            if let Some(channel) = note.channel() {
                self.sounding.remove(&(channel, note.note().number()));
            }
        }
    }

    pub fn cleanup(self) -> Result<Vec<Packet>, ValueError> {
        use crate::messages::{NoteOff, PitchBend, PrimitiveMessage};
        use crate::ump::UmpValue;
        let mut messages = Vec::new();
        for (channel, note) in self.sounding {
            messages.push(AnyMessage::NoteOff(
                NoteOff::new(note)?.with_channel(channel.into())?,
            ));
        }
        for channel in 2..=1 + i64::from(self.members) {
            messages.push(AnyMessage::PitchBend(
                PitchBend::new()?.with_channel(channel)?,
            ));
        }
        messages.extend(ZoneConfiguration::new(1, 0)?.expand()?);
        messages
            .into_iter()
            .map(|message| match self.encoding {
                Encoding::Midi1Bytes => message.encode().map(Packet::Bytes),
                Encoding::Ump => message.with_group(1)?.encode_words().map(Packet::Ump),
            })
            .collect()
    }
}

#[derive(Clone, Debug)]
#[doc = mpe_doc!(ZoneConfiguration)]
pub struct ZoneConfiguration {
    metadata: Option<std::sync::Arc<crate::messages::Metadata>>,
    group: Option<u8>,
    manager_channel: u8,
    members: u8,
}
impl ZoneConfiguration {
    crate::messages::group_methods!();
    #[doc = fields_doc!(with_channel)]
    pub fn with_channel(self, channel: i64) -> Result<Self, ValueError> {
        let group = self.group;
        let metadata = self.metadata;
        let mut value = Self::new(channel, self.members.into())?;
        value.group = group;
        value.metadata = metadata;
        Ok(value)
    }
    #[doc = mpe_doc!(ZoneConfiguration.new)]
    pub fn new(manager_channel: i64, members: i64) -> Result<Self, ValueError> {
        if manager_channel != 1 && manager_channel != 16 {
            return Err(ValueError("manager_channel must be 1 or 16".into()));
        }
        if !(0..=15).contains(&members) {
            return Err(ValueError("members must be in 0..=15".into()));
        }
        Ok(Self {
            metadata: None,
            group: None,
            manager_channel: manager_channel as u8,
            members: members as u8,
        })
    }
    #[doc = mpe_doc!(ZoneConfiguration.manager_channel)]
    pub fn manager_channel(&self) -> u8 {
        self.manager_channel
    }
    #[doc = mpe_doc!(ZoneConfiguration.members)]
    pub fn members(&self) -> u8 {
        self.members
    }
}
crate::messages::value_metadata!(ZoneConfiguration {
    group,
    manager_channel,
    members
});
impl Command for ZoneConfiguration {
    fn expand(&self) -> Result<Vec<AnyMessage>, ValueError> {
        crate::messages::inherit_command(
            self,
            self.group(),
            ParameterSet::new(6, self.members.into())
                .and_then(|m| m.with_resolution(7))
                .and_then(|m| m.with_channel(self.manager_channel.into()))
                .expect("validated MPE configuration fields")
                .expand()?,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = mpe_doc!(Voice)]
pub struct Voice {
    id: u64,
    channel: u8,
    note: crate::Note,
    velocity: u8,
}
impl Voice {
    #[doc = mpe_doc!(Voice.id)]
    pub fn id(&self) -> u64 {
        self.id
    }
    #[doc = mpe_doc!(Voice.channel)]
    pub fn channel(&self) -> u8 {
        self.channel
    }
    #[doc = mpe_doc!(Voice.note)]
    pub fn note(&self) -> crate::Note {
        self.note.clone()
    }
    #[doc = mpe_doc!(Voice.velocity)]
    pub fn velocity(&self) -> u8 {
        self.velocity
    }
    #[doc = mpe_doc!(Voice.note_on)]
    pub fn note_on(&self) -> crate::messages::NoteOn {
        crate::messages::NoteOn::new(&self.note)
            .and_then(|m| m.with_velocity(self.velocity.into()))
            .and_then(|m| m.with_channel(self.channel.into()))
            .expect("validated voice")
    }
}
#[derive(Clone, Debug)]
#[doc = mpe_doc!(Allocator)]
pub struct Allocator {
    zone: ZoneConfiguration,
    voices: [Option<Voice>; 15],
    released: [bool; 15],
    sustain: bool,
    next_id: u64,
}
impl Allocator {
    #[doc = mpe_doc!(Allocator.new)]
    pub fn new(zone: ZoneConfiguration) -> Self {
        Self {
            zone,
            voices: std::array::from_fn(|_| None),
            released: [false; 15],
            sustain: false,
            next_id: 0,
        }
    }
    #[doc = mpe_doc!(Allocator.allocate)]
    pub fn allocate(
        &mut self,
        note: impl crate::notes::IntoNote,
        velocity: i64,
    ) -> Result<Voice, ValueError> {
        let note = crate::Note::new(note)?;
        crate::messages::NoteOn::new(&note)
            .and_then(|m| m.with_velocity(velocity))
            .and_then(|m| m.with_channel(1))?;
        if velocity == 0 {
            return Err(ValueError(
                "allocation requires a sounding NoteOn velocity".into(),
            ));
        }
        let channels = member_channels(&self.zone);
        let index = (0..channels.len())
            .find(|&i| self.voices[i].is_none())
            .ok_or_else(|| ValueError("MPE zone is full; explicitly release a voice".into()))?;
        let next = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| ValueError("voice token space exhausted".into()))?;
        let voice = Voice {
            id: self.next_id,
            channel: channels[index],
            note,
            velocity: velocity as u8,
        };
        self.next_id = next;
        self.voices[index] = Some(voice.clone());
        self.released[index] = false;
        Ok(voice)
    }
    #[doc = mpe_doc!(Allocator.release)]
    pub fn release(
        &mut self,
        id: u64,
        velocity: i64,
    ) -> Result<crate::messages::NoteOff, ValueError> {
        let i = self
            .voices
            .iter()
            .position(|v| v.as_ref().is_some_and(|v| v.id == id))
            .ok_or_else(|| ValueError("unknown voice token".into()))?;
        if self.released[i] {
            return Err(ValueError("voice already released".into()));
        }
        let v = self.voices[i].as_ref().expect("located voice");
        let message = crate::messages::NoteOff::new(&v.note)
            .and_then(|m| m.with_velocity(velocity))
            .and_then(|m| m.with_channel(v.channel.into()))?;
        if self.sustain {
            self.released[i] = true;
        } else {
            self.voices[i] = None;
        }
        Ok(message)
    }
    #[doc = mpe_doc!(Allocator.set_sustain)]
    pub fn set_sustain(&mut self, enabled: bool) -> crate::messages::ControlChange {
        self.sustain = enabled;
        if !enabled {
            for i in 0..15 {
                if self.released[i] {
                    self.voices[i] = None;
                    self.released[i] = false;
                }
            }
        }
        crate::messages::ControlChange::new(64, if enabled { 127 } else { 0 })
            .and_then(|m| m.with_channel(self.zone.manager_channel.into()))
            .expect("valid sustain")
    }
    #[doc = mpe_doc!(Allocator.reset)]
    pub fn reset(&mut self) {
        self.voices.fill(None);
        self.released.fill(false);
        self.sustain = false;
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = mpe_doc!(NoteState)]
pub struct NoteState {
    #[doc = mpe_doc!(NoteState.note)]
    pub note: crate::Note,
    #[doc = mpe_doc!(NoteState.held)]
    pub held: u16,
    #[doc = mpe_doc!(NoteState.sustained)]
    pub sustained: u16,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = mpe_doc!(ChannelState)]
pub struct ChannelState {
    #[doc = mpe_doc!(ChannelState.channel)]
    pub channel: u8,
    #[doc = mpe_doc!(ChannelState.notes)]
    pub notes: Vec<NoteState>,
    #[doc = mpe_doc!(ChannelState.pitch_bend)]
    pub pitch_bend: Option<i16>,
    #[doc = mpe_doc!(ChannelState.pressure)]
    pub pressure: Option<u8>,
    #[doc = mpe_doc!(ChannelState.timbre)]
    pub timbre: Option<u8>,
    #[doc = mpe_doc!(ChannelState.sustain)]
    pub sustain: Option<bool>,
    #[doc = mpe_doc!(ChannelState.ambiguous)]
    pub ambiguous: bool,
}
#[derive(Clone, Debug)]
struct Channel {
    held: [u16; 128],
    sustained: [u16; 128],
    bend: Option<i16>,
    pressure: Option<u8>,
    timbre: Option<u8>,
    sustain: Option<bool>,
}
impl Default for Channel {
    fn default() -> Self {
        Self {
            held: [0; 128],
            sustained: [0; 128],
            bend: None,
            pressure: None,
            timbre: None,
            sustain: None,
        }
    }
}
#[derive(Clone, Debug)]
pub(crate) struct TrackerState {
    zone: ZoneConfiguration,
    channels: [Channel; 16],
}
impl TrackerState {
    pub fn new(zone: ZoneConfiguration) -> Self {
        Self {
            zone,
            channels: std::array::from_fn(|_| Channel::default()),
        }
    }
    pub fn configure(&mut self, zone: ZoneConfiguration) {
        self.zone = zone;
        self.reset();
    }
    pub fn reset(&mut self) {
        self.channels = std::array::from_fn(|_| Channel::default());
    }
    pub fn snapshot(&self, channel: i64) -> Result<ChannelState, ValueError> {
        if !(1..=16).contains(&channel) {
            return Err(ValueError("channel must be 1..16".into()));
        }
        let c = &self.channels[(channel - 1) as usize];
        let notes = (0..128)
            .filter(|&n| c.held[n] != 0 || c.sustained[n] != 0)
            .map(|n| NoteState {
                note: crate::Note::from_number(n as u8),
                held: c.held[n],
                sustained: c.sustained[n],
            })
            .collect();
        // Member expression belongs to currently held notes only, never release tails.
        let active: u32 = c.held.iter().map(|&v| u32::from(v)).sum();
        Ok(ChannelState {
            channel: channel as u8,
            notes,
            pitch_bend: c.bend,
            pressure: c.pressure,
            timbre: c.timbre,
            sustain: if channel == i64::from(self.zone.manager_channel)
                || member_channels(&self.zone).contains(&(channel as u8))
            {
                self.channels[usize::from(self.zone.manager_channel - 1)].sustain
            } else {
                None
            },
            ambiguous: active > 1 && member_channels(&self.zone).contains(&(channel as u8)),
        })
    }
    /// Returns changed channel snapshots. Repeated pitches retain counts; no
    /// arbitrary voice matching or per-note expression attribution is invented.
    pub fn feed(
        &mut self,
        message: &crate::messages::AnyMessage,
    ) -> Result<Vec<ChannelState>, ValueError> {
        if message.version() != 1 {
            return Err(ValueError("MPE requires MIDI 1 messages".into()));
        }
        use crate::messages::AnyMessage::*;
        if matches!(message, SystemReset(_)) {
            self.reset();
            return Ok(Vec::new());
        }
        let channel = match message {
            NoteOn(v) => v.channel(),
            NoteOff(v) => v.channel(),
            PitchBend(v) => v.channel(),
            ChannelPressure(v) => v.channel(),
            ControlChange(v) => v.channel(),
            _ => return Ok(Vec::new()),
        };
        let channel = channel.ok_or_else(|| ValueError("message channel is unassigned".into()))?;
        let manager = channel == self.zone.manager_channel;
        if !manager && !member_channels(&self.zone).contains(&channel) {
            return Ok(Vec::new());
        }
        if !manager && matches!(message, ControlChange(v) if v.controller()==64) {
            return Ok(Vec::new());
        }
        let manager_sustain = self.channels[usize::from(self.zone.manager_channel - 1)].sustain;
        let manager_sustain = manager_sustain == Some(true) && !manager;
        let c = &mut self.channels[usize::from(channel - 1)];
        match message {
            NoteOn(v) if v.velocity() != 0 => {
                let n = usize::from(v.note().number());
                let count = c.held[n]
                    .checked_add(1)
                    .ok_or_else(|| ValueError("MPE repeated-note count exhausted".into()))?;
                // Reserve enough count space for subsequent sustain transfer.
                if u32::from(count) + u32::from(c.sustained[n]) > u32::from(u16::MAX) {
                    return Err(ValueError("MPE note count exhausted".into()));
                }
                c.held[n] = count;
            }
            NoteOn(v) => release_note(c, v.note().number(), manager_sustain),
            NoteOff(v) => release_note(c, v.note().number(), manager_sustain),
            PitchBend(v) => c.bend = Some(v.value() as i16),
            ChannelPressure(v) => c.pressure = Some(v.pressure() as u8),
            ControlChange(v) => match v.controller() {
                64 => {
                    c.sustain = Some(v.value() >= 64);
                    if c.sustain != Some(true) && !manager_sustain {
                        c.sustained.fill(0);
                    }
                }
                74 => c.timbre = Some(v.value() as u8),
                120 => {
                    c.held.fill(0);
                    c.sustained.fill(0);
                }
                123..=127 => {
                    for n in 0..128 {
                        if c.sustain == Some(true) || manager_sustain {
                            c.sustained[n] += c.held[n];
                        }
                        c.held[n] = 0;
                    }
                }
                121 => {
                    c.bend = None;
                    c.pressure = None;
                    c.timbre = None;
                    c.sustain = None;
                    if !manager_sustain {
                        c.sustained.fill(0);
                    }
                }
                _ => return Ok(Vec::new()),
            },
            _ => return Ok(Vec::new()),
        }
        let mut changed = vec![self.snapshot(channel.into())?];
        let sustain_now = self.channels[usize::from(channel - 1)].sustain;
        if manager {
            if let ControlChange(v) = message {
                if matches!(v.controller(), 64 | 120 | 121 | 123..=127) {
                    for member in member_channels(&self.zone) {
                        let c = &mut self.channels[usize::from(member - 1)];
                        match v.controller() {
                            64 if v.value() < 64 => c.sustained.fill(0),
                            120 => {
                                c.held.fill(0);
                                c.sustained.fill(0);
                            }
                            121 => {
                                c.bend = None;
                                c.pressure = None;
                                c.timbre = None;
                                c.sustain = None;
                                c.sustained.fill(0);
                            }
                            123..=127 => {
                                for n in 0..128 {
                                    if sustain_now == Some(true) {
                                        c.sustained[n] += c.held[n];
                                    }
                                    c.held[n] = 0;
                                }
                            }
                            _ => {}
                        }
                        changed.push(self.snapshot(member.into())?);
                    }
                }
            }
        }
        Ok(changed)
    }
}
fn release_note(c: &mut Channel, note: u8, manager_sustain: bool) {
    let n = usize::from(note);
    if c.held[n] > 0 {
        c.held[n] -= 1;
        if c.sustain == Some(true) || manager_sustain {
            c.sustained[n] += 1;
        }
    }
}
fn member_channels(zone: &ZoneConfiguration) -> Vec<u8> {
    if zone.manager_channel == 1 {
        (2..2 + zone.members).collect()
    } else {
        (16 - zone.members..16).collect()
    }
}

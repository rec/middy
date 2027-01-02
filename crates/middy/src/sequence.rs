//! Full notes and rests use typed elapsed time or exact musical beats.

use crate::events::{Payload, Rational};
use crate::messages::{AnyCommand, AnyMessage, NoteOff, NoteOn, PitchBend, ValueError};
use crate::mpe::{Allocator, ZoneConfiguration};
use crate::{NoteOverflow, NoteRangeError, TransposeOptions};
use std::cmp::Ordering;
use std::io;
use std::time::Duration;

#[doc = messages_doc!(Beats)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Beats(Rational);

impl Beats {
    #[doc = messages_doc!(Beats.new)]
    pub fn new(numerator: u64, denominator: u64) -> io::Result<Self> {
        Ok(Self(Rational::new(numerator.into(), denominator.into())?))
    }

    #[doc = messages_doc!(Beats.value)]
    pub fn value(self) -> Rational {
        self.0
    }
}

impl From<u32> for Beats {
    fn from(value: u32) -> Self {
        Self(Rational::new(value.into(), 1).expect("whole beats fit Rational"))
    }
}

impl TryFrom<Rational> for Beats {
    type Error = ValueError;

    fn try_from(value: Rational) -> Result<Self, ValueError> {
        if value.numerator() < 0 {
            return Err(ValueError("beats must be nonnegative".into()));
        }
        Ok(Self(value))
    }
}

/// A duration in elapsed time or musical beats for notes, rests and gaps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MusicalDuration {
    #[doc = messages_doc!(Time)]
    Time(Duration),
    #[doc = messages_doc!(Beats)]
    Beats(Beats),
}

impl MusicalDuration {
    /// Resolve musical time at an explicit tempo in quarter-note beats per minute.
    pub fn seconds(self, bpm: Option<Rational>) -> io::Result<Rational> {
        match self {
            Self::Time(duration) => Rational::new(duration.as_nanos() as i128, 1_000_000_000),
            Self::Beats(beats) => {
                let bpm = bpm.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "beats require a tempo")
                })?;
                if bpm.numerator() <= 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "tempo must be positive",
                    ));
                }
                beats
                    .value()
                    .multiply(60, 1)?
                    .multiply(bpm.denominator(), bpm.numerator())
            }
        }
    }
}

impl From<Duration> for MusicalDuration {
    fn from(value: Duration) -> Self {
        Self::Time(value)
    }
}

impl From<Beats> for MusicalDuration {
    fn from(value: Beats) -> Self {
        Self::Beats(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = messages_doc!(TimedNote)]
pub struct TimedNote {
    duration: MusicalDuration,
    attack: NoteOn,
    start: MusicalDuration,
    bends: Vec<(MusicalDuration, i64)>,
}

impl TimedNote {
    #[doc = messages_doc!(TimedNote.new)]
    pub fn new(
        duration: impl Into<MusicalDuration>,
        note: impl crate::notes::IntoNote,
    ) -> Result<Self, ValueError> {
        Ok(Self {
            duration: duration.into(),
            attack: NoteOn::new(note)?,
            start: Duration::ZERO.into(),
            bends: Vec::new(),
        })
    }
    #[doc = messages_doc!(with_velocity)]
    pub fn with_velocity(mut self, velocity: i64) -> Result<Self, ValueError> {
        self.attack = self.attack.with_velocity(velocity)?;
        Ok(self)
    }
    #[doc = fields_doc!(with_channel)]
    pub fn with_channel(mut self, channel: i64) -> Result<Self, ValueError> {
        self.attack = self.attack.with_channel(channel)?;
        Ok(self)
    }
    #[doc = messages_doc!(without_channel)]
    pub fn without_channel(mut self) -> Self {
        self.attack = self.attack.without_channel();
        self
    }
    #[doc = messages_doc!(TimedNote.with_note)]
    pub fn with_note(mut self, note: impl crate::notes::IntoNote) -> Result<Self, ValueError> {
        self.attack = self.attack.with_note(note)?;
        Ok(self)
    }
    #[doc = messages_doc!(with_duration)]
    pub fn with_duration(mut self, duration: impl Into<MusicalDuration>) -> Self {
        self.duration = duration.into();
        self
    }
    #[doc = messages_doc!(TimedNote.duration)]
    pub fn duration(&self) -> MusicalDuration {
        self.duration
    }

    /// Delay this note relative to its chord or sequence position.
    pub fn with_start(mut self, start: impl Into<MusicalDuration>) -> Self {
        self.start = start.into();
        self
    }

    #[doc = messages_doc!(TimedNote.start)]
    pub fn start(&self) -> MusicalDuration {
        self.start
    }

    #[doc = messages_doc!(TimedNote.bend)]
    pub fn bend(
        mut self,
        at: impl Into<MusicalDuration>,
        semitones: f64,
    ) -> Result<Self, ValueError> {
        self.bends.push((at.into(), bend_value(semitones)?));
        Ok(self)
    }

    #[doc = messages_doc!(TimedNote.note)]
    pub fn note(&self) -> crate::Note {
        self.attack.note()
    }

    #[doc = messages_doc!(TimedNote.velocity)]
    pub fn velocity(&self) -> u8 {
        self.attack.velocity() as u8
    }

    #[doc = messages_doc!(TimedNote.channel)]
    pub fn channel(&self) -> Option<u8> {
        self.attack.channel()
    }

    #[doc = messages_doc!(TimedNote.transpose)]
    pub fn transpose(self, semitones: i64) -> Option<Self> {
        self.transpose_with(semitones, NoteOverflow::Drop)
            .expect("drop cannot fail")
    }

    #[doc = notes_doc!(NoteOverflow)]
    pub fn transpose_with(
        mut self,
        semitones: i64,
        options: impl Into<TransposeOptions>,
    ) -> Result<Option<Self>, NoteRangeError> {
        let Some(attack) = self.attack.transpose_with(semitones, options)? else {
            return Ok(None);
        };
        self.attack = attack;
        Ok(Some(self))
    }

    pub(crate) fn resolve(&self, bpm: Option<Rational>) -> io::Result<ResolvedNote> {
        let bends = self
            .bends
            .iter()
            .map(|(at, value)| Ok((at.seconds(bpm)?, *value)))
            .collect::<io::Result<_>>()?;
        Ok(ResolvedNote {
            attack: self.attack.clone(),
            start: self.start.seconds(bpm)?,
            duration: self.duration.seconds(bpm)?,
            bends,
        })
    }
}

/// Convert an authored semitone bend to the signed value for a 48-semitone range.
#[doc(hidden)]
pub fn bend_value(semitones: f64) -> Result<i64, ValueError> {
    if !(-48.0..=48.0).contains(&semitones) {
        return Err(ValueError("bend must be within ±48 semitones".into()));
    }
    let value = (semitones * 8192.0 / 48.0).round_ties_even() as i64;
    Ok(value.min(8191))
}

// The Python binding passes notes to the shared scheduler after resolving
// beats to exact seconds. Callers supply TimedNote and Chord instead.
#[doc(hidden)]
pub struct ResolvedNote {
    attack: NoteOn,
    start: Rational,
    duration: Rational,
    bends: Vec<(Rational, i64)>,
}

impl ResolvedNote {
    pub fn new(attack: NoteOn, start: Rational, duration: Rational) -> Result<Self, ValueError> {
        if start.numerator() < 0 || duration.numerator() < 0 {
            return Err(ValueError("note timing must be nonnegative".into()));
        }
        Ok(Self {
            attack,
            start,
            duration,
            bends: Vec::new(),
        })
    }

    pub fn bend(&mut self, at: Rational, semitones: f64) -> Result<(), ValueError> {
        if at.numerator() < 0 {
            return Err(ValueError("bend offset must be nonnegative".into()));
        }
        self.bends.push((at, bend_value(semitones)?));
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = messages_doc!(Chord)]
pub struct Chord {
    notes: Vec<TimedNote>,
}

impl Chord {
    #[doc = messages_doc!(Chord.new)]
    pub fn new(notes: impl IntoIterator<Item = TimedNote>) -> Self {
        Self {
            notes: notes.into_iter().collect(),
        }
    }

    #[doc = messages_doc!(Chord.notes)]
    pub fn notes(&self) -> &[TimedNote] {
        &self.notes
    }

    #[doc = messages_doc!(Chord.with_notes)]
    pub fn with_notes(mut self, notes: impl IntoIterator<Item = TimedNote>) -> Self {
        self.notes = notes.into_iter().collect();
        self
    }

    #[doc = messages_doc!(Chord.transpose)]
    pub fn transpose(self, semitones: i64) -> Option<Self> {
        self.transpose_with(semitones, NoteOverflow::Drop)
            .expect("drop cannot fail")
    }

    #[doc = messages_doc!(Chord.transpose)]
    pub fn transpose_with(
        self,
        semitones: i64,
        options: impl Into<TransposeOptions>,
    ) -> Result<Option<Self>, NoteRangeError> {
        let options = options.into();
        let notes = self
            .notes
            .into_iter()
            .filter_map(|note| note.transpose_with(semitones, options).transpose())
            .collect::<Result<Vec<_>, _>>()?;
        Ok(
            (!notes.is_empty() || options.overflow() != NoteOverflow::Drop)
                .then_some(Self { notes }),
        )
    }
}

#[derive(Clone, Copy)]
enum Action {
    Release,
    Attack,
    Bend(i64),
}

pub(crate) fn check_event_limit(notes: &[TimedNote], mut remaining: usize) -> io::Result<()> {
    for note in notes {
        remaining = remaining
            .checked_sub(note.bends.len().saturating_add(2))
            .ok_or_else(|| invalid("untimed playback exceeds the sequence limit"))?;
    }
    Ok(())
}

// The scheduler returns events and MPE allocation details to both playback
// loops. Only the loops need the member count for setup and cleanup.
#[doc(hidden)]
pub struct NoteSchedule {
    pub events: Vec<(Rational, Payload)>,
    pub duration: Rational,
    pub members: u8,
}

// Both output implementations share the planner. Its resolved notes and
// channel allocation are intermediate steps of send.
#[doc(hidden)]
pub fn schedule_notes(
    notes: &[ResolvedNote],
    channel: Option<u8>,
    encoding: crate::transport::Encoding,
) -> io::Result<NoteSchedule> {
    let mpe = notes.iter().any(|note| !note.bends.is_empty());
    if mpe && (channel.is_some() || notes.iter().any(|note| note.attack.channel().is_some())) {
        return Err(invalid(
            "automatic MPE requires automatic channel assignment",
        ));
    }

    let mut actions = Vec::new();
    let mut end = Rational::from(0);
    for (i, note) in notes.iter().enumerate() {
        let start = note.start;
        let duration = note.duration;
        let release = start.checked_add(duration)?;
        if compare_time(release, end).is_gt() {
            end = release;
        }
        if mpe && (duration.numerator() == 0 || note.attack.velocity() == 0) {
            return Err(invalid("MPE notes require positive duration and velocity"));
        }
        actions.push((start, false, i, Action::Attack));
        for &(at, value) in &note.bends {
            if !compare_time(at, duration).is_lt() {
                return Err(invalid("bend offset must be before the note ends"));
            }
            actions.push((start.checked_add(at)?, false, i, Action::Bend(value)));
        }
        actions.push((release, duration.numerator() != 0, i, Action::Release));
    }
    // At a shared boundary, release sounding notes before reusing their channels.
    actions.sort_by(|a, b| compare_time(a.0, b.0).then_with(|| b.1.cmp(&a.1)));

    let mut allocator = Allocator::new(ZoneConfiguration::new(1, 15)?);
    let mut voices = vec![None; notes.len()];
    let mut members = 0;
    let mut events = Vec::new();
    for (at, _, i, action) in actions {
        let note = &notes[i];
        let channel = i64::from(channel.or(note.attack.channel()).unwrap_or(1));
        let message = match action {
            Action::Attack if mpe => {
                let voice =
                    allocator.allocate(note.attack.note(), note.attack.velocity().into())?;
                members = members.max(voice.channel() - 1);
                let attack = voice.note_on();
                voices[i] = Some(voice);
                AnyMessage::NoteOn(attack)
            }
            Action::Attack => AnyMessage::NoteOn(note.attack.clone().with_channel(channel)?),
            Action::Release if mpe => {
                let voice = voices[i].take().expect("attack precedes release");
                let release = allocator.release(voice.id(), 0)?;
                events.push((at, AnyMessage::NoteOff(release).into()));
                AnyMessage::PitchBend(PitchBend::new()?.with_channel(voice.channel().into())?)
            }
            Action::Release => {
                AnyMessage::NoteOff(NoteOff::new(note.attack.note())?.with_channel(channel)?)
            }
            Action::Bend(value) => {
                let voice = voices[i].as_ref().expect("bend is within note");
                AnyMessage::PitchBend(
                    PitchBend::new()?
                        .with_value(value)?
                        .with_channel(voice.channel().into())?,
                )
            }
        };
        events.push((at, message.into()));
    }
    if mpe {
        let zero = Rational::from(0);
        let mut setup = vec![(
            zero,
            Payload::Command(AnyCommand::ZoneConfiguration(ZoneConfiguration::new(
                1,
                members.into(),
            )?)),
        )];
        for channel in 2..=i64::from(members) + 1 {
            setup.push((
                zero,
                Payload::Command(AnyCommand::ParameterSet(
                    crate::controls::pitch_bend_sensitivity(channel, 48, 0)?,
                )),
            ));
            setup.push((
                zero,
                AnyMessage::PitchBend(PitchBend::new()?.with_channel(channel)?).into(),
            ));
        }
        setup.append(&mut events);
        setup.push((
            end,
            Payload::Command(AnyCommand::ZoneConfiguration(ZoneConfiguration::new(1, 0)?)),
        ));
        events = setup;
        if encoding == crate::transport::Encoding::Ump {
            for (_, payload) in &mut events {
                *payload = match payload {
                    Payload::Command(command) => Payload::Command(command.clone().with_group(1)?),
                    Payload::Message(message) => Payload::Message(message.clone().with_group(1)?),
                    Payload::Ump(_) => unreachable!("authored MPE uses MIDI 1 messages"),
                };
            }
        }
    }
    Ok(NoteSchedule {
        events,
        duration: end,
        members,
    })
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

// Compare nonnegative fractions without multiplying large denominators.
fn compare_time(a: Rational, b: Rational) -> Ordering {
    let (mut n, mut d) = (a.numerator(), a.denominator());
    let (mut m, mut e) = (b.numerator(), b.denominator());
    let mut order = Ordering::Equal;
    loop {
        let whole = (n / d).cmp(&(m / e));
        if !whole.is_eq() {
            return if order.is_lt() {
                whole.reverse()
            } else {
                whole
            };
        }
        let (r, s) = (n % d, m % e);
        if r == 0 || s == 0 {
            let remainder = r.cmp(&s);
            return if order.is_lt() {
                remainder.reverse()
            } else {
                remainder
            };
        }
        ((n, d), (m, e)) = ((d, r), (e, s));
        order = if order.is_lt() {
            Ordering::Greater
        } else {
            Ordering::Less
        };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = messages_doc!(Rest)]
pub struct Rest {
    duration: MusicalDuration,
}

impl Rest {
    #[doc = messages_doc!(Rest.new)]
    pub fn new(duration: impl Into<MusicalDuration>) -> Self {
        Self {
            duration: duration.into(),
        }
    }

    #[doc = messages_doc!(Rest.duration)]
    pub fn duration(self) -> MusicalDuration {
        self.duration
    }

    #[doc = messages_doc!(with_duration)]
    pub fn with_duration(self, duration: impl Into<MusicalDuration>) -> Self {
        Self::new(duration)
    }
}

use crate::messages::ValueError;
use std::{
    cmp::Ordering,
    fmt,
    hash::{Hash, Hasher},
    str::FromStr,
    sync::{Arc, LazyLock},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[doc = notes_doc!(Overflow)]
pub enum Overflow {
    /// Omit the note.
    #[default]
    Drop,
    /// Return a NoteRangeError.
    Fail,
    /// Move by whole octaves until the note is in range.
    Fold,
    /// Clamp to the nearest endpoint.
    Clip,
}

/// A validated inclusive range and overflow policy for `transpose_with`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TransposeOptions {
    overflow: Overflow,
    min: u8,
    max: u8,
}

impl From<Overflow> for TransposeOptions {
    fn from(overflow: Overflow) -> Self {
        Self {
            overflow,
            min: 0,
            max: 127,
        }
    }
}

impl TransposeOptions {
    /// Policy applied outside the range.
    pub fn overflow(self) -> Overflow {
        self.overflow
    }
    /// Lowest permitted note number.
    pub fn min(self) -> u8 {
        self.min
    }
    /// Highest permitted note number.
    pub fn max(self) -> u8 {
        self.max
    }
}

impl Overflow {
    /// Set both inclusive endpoints. Folding needs at least twelve pitches.
    pub fn with_range(
        self,
        min: impl IntoNote,
        max: impl IntoNote,
    ) -> Result<TransposeOptions, ValueError> {
        let min = min.into_note()?.number();
        let max = max.into_note()?.number();
        if min > max {
            return Err(ValueError("min must not exceed max".into()));
        }
        if self == Self::Fold && max - min < 11 {
            return Err(ValueError(
                "fold requires at least 12 consecutive pitches".into(),
            ));
        }
        Ok(TransposeOptions {
            overflow: self,
            min,
            max,
        })
    }

    /// Set the lowest permitted pitch, keeping 127 as the upper bound.
    pub fn with_min(self, min: impl IntoNote) -> Result<TransposeOptions, ValueError> {
        self.with_range(min, 127)
    }

    /// Set the highest permitted pitch, keeping 0 as the lower bound.
    pub fn with_max(self, max: impl IntoNote) -> Result<TransposeOptions, ValueError> {
        self.with_range(0, max)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc = midi_doc!(NoteRangeError)]
pub struct NoteRangeError {
    /// Requested MIDI number before applying the range policy.
    pub number: i128,
    /// Lowest permitted note number.
    pub min: u8,
    /// Highest permitted note number.
    pub max: u8,
}

impl fmt::Display for NoteRangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "note must be in {}..={}, got {}",
            self.min, self.max, self.number
        )
    }
}

impl std::error::Error for NoteRangeError {}

#[derive(Clone, Debug)]
#[doc = notes_doc!(Note)]
pub struct Note(Pitch);

// Keep decoded notes allocation-free and share authored names across message copies.
#[derive(Clone, Debug)]
enum Pitch {
    Number(u8),
    Literal(&'static (u8, &'static str)),
    Written(Arc<(u8, String)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = notes_doc!(NoteNamer)]
pub struct NoteNamer {
    middle_c: i64,
    flats: bool,
    unicode: bool,
}

#[doc = notes_doc!(namer)]
pub const NAMER: NoteNamer = NoteNamer {
    middle_c: 4,
    flats: false,
    unicode: true,
};

impl Default for NoteNamer {
    fn default() -> Self {
        NAMER
    }
}

impl NoteNamer {
    #[doc = notes_doc!(NoteNamer.new)]
    pub fn new(middle_c: i64, flats: bool, unicode: bool) -> Result<Self, ValueError> {
        if !(3..=5).contains(&middle_c) {
            return Err(ValueError("middle_c must be 3, 4 or 5".into()));
        }
        Ok(Self {
            middle_c,
            flats,
            unicode,
        })
    }

    #[doc = notes_doc!(NoteNamer.middle_c)]
    pub fn middle_c(&self) -> i64 {
        self.middle_c
    }

    #[doc = notes_doc!(NoteNamer.flats)]
    pub fn flats(&self) -> bool {
        self.flats
    }
    #[doc = notes_doc!(NoteNamer.unicode)]
    pub fn unicode(&self) -> bool {
        self.unicode
    }

    #[doc = notes_doc!(NoteNamer.name)]
    pub fn name(&self, note: &Note) -> String {
        self.format(note.number())
    }

    fn format(&self, number: u8) -> String {
        let scale = if self.flats {
            "CDDEEFGGAABB"
        } else {
            "CCDDEFFGGAAB"
        };
        let letter = scale.as_bytes()[usize::from(number % 12)] as char;
        let delta = i64::from(number % 12) - natural(letter).unwrap();
        format!(
            "{letter}{}{}",
            signs(delta, self.unicode),
            i64::from(number / 12) + self.middle_c - 5
        )
    }

    #[doc = notes_doc!(NoteNamer.parse)]
    pub fn parse(&self, name: &str) -> Result<Note, ValueError> {
        let invalid = || ValueError("expected a note name such as C4, C♯4 or Db4".into());
        let mut chars = name.chars();
        let letter = chars.next().ok_or_else(invalid)?.to_ascii_uppercase();
        let base = natural(letter).ok_or_else(invalid)?;
        let mut delta: i64 = 0;
        let mut spelling = letter.to_string();
        while let Some(c) = chars.as_str().chars().next() {
            let Some(step) = accidental(c) else { break };
            if delta != 0 && delta.signum() != step.signum() {
                return Err(invalid());
            }
            delta += step;
            spelling.push(if c == 's' { '♯' } else { c });
            chars.next();
        }
        let suffix = chars.as_str();
        let digits = suffix.strip_prefix(['-', '_']).unwrap_or(suffix);
        if !digits.bytes().all(|c| c.is_ascii_digit()) {
            return Err(invalid());
        }
        let mut octave = digits.parse::<i32>().map_err(|_| invalid())?;
        if digits.len() != suffix.len() {
            octave = -octave;
        }
        let number = 60 + (i64::from(octave) - self.middle_c) * 12 + base + delta;
        spelling.push_str(&octave.to_string());
        Ok(Note::written(checked(number)?, spelling))
    }
}

impl Note {
    #[doc = notes_doc!(Note.new)]
    pub fn new(value: impl IntoNote) -> Result<Self, ValueError> {
        value.into_note()
    }

    pub(super) const fn literal(value: &'static (u8, &'static str)) -> Self {
        Self(Pitch::Literal(value))
    }

    pub(crate) fn from_number(number: u8) -> Self {
        Self(Pitch::Number(number))
    }

    fn written(number: u8, name: String) -> Self {
        Self(Pitch::Written(Arc::new((number, name))))
    }

    #[doc = notes_doc!(Note.number)]
    pub fn number(&self) -> u8 {
        match &self.0 {
            Pitch::Number(n) => *n,
            Pitch::Literal(pair) => pair.0,
            Pitch::Written(pair) => pair.0,
        }
    }
    #[doc = notes_doc!(Note.name)]
    pub fn name(&self) -> &str {
        static NAMES: LazyLock<[String; 128]> =
            LazyLock::new(|| std::array::from_fn(|i| NAMER.format(i as u8)));
        match &self.0 {
            Pitch::Number(n) => &NAMES[usize::from(*n)],
            Pitch::Literal(pair) => pair.1,
            Pitch::Written(pair) => &pair.1,
        }
    }
    #[doc = notes_doc!(Note.letter)]
    pub fn letter(&self) -> char {
        self.name().as_bytes()[0] as char
    }
    #[doc = notes_doc!(Note.accidental)]
    pub fn accidental(&self) -> i64 {
        self.name()[1..].chars().map_while(accidental).sum()
    }
    #[doc = notes_doc!(Note.pitch_class)]
    pub fn pitch_class(&self) -> u8 {
        self.number() % 12
    }
    #[doc = notes_doc!(Note.octave)]
    pub fn octave(&self) -> i32 {
        self.name()[1..]
            .trim_start_matches(|c| accidental(c).is_some())
            .parse()
            .unwrap()
    }

    #[doc = notes_doc!(Note.middle_c)]
    pub fn middle_c(&self) -> i64 {
        if !matches!(&self.0, Pitch::Written(_)) {
            return NAMER.middle_c;
        }
        i64::from(self.octave())
            + (60 + natural(self.letter()).unwrap() + self.accidental() - i64::from(self.number()))
                / 12
    }

    #[doc = notes_doc!(Note.transpose)]
    pub fn transpose(&self, semitones: i64) -> Option<Self> {
        self.transpose_with(semitones, Overflow::Drop)
            .expect("drop cannot fail")
    }

    #[doc = notes_doc!(Overflow)]
    pub fn transpose_with(
        &self,
        semitones: i64,
        options: impl Into<TransposeOptions>,
    ) -> Result<Option<Self>, NoteRangeError> {
        let TransposeOptions { overflow, min, max } = options.into();
        let low = i128::from(min);
        let high = i128::from(max);
        let number = i128::from(self.number()) + i128::from(semitones);
        let number = match overflow {
            _ if (low..=high).contains(&number) => {
                if semitones == 0 {
                    return Ok(Some(self.clone()));
                }
                number
            }
            Overflow::Drop => return Ok(None),
            Overflow::Fail => return Err(NoteRangeError { number, min, max }),
            Overflow::Clip => number.clamp(low, high),
            Overflow::Fold if number < low => low + (number - low).rem_euclid(12),
            Overflow::Fold => high - (high - number).rem_euclid(12),
        } as u8;
        let middle_c = self.middle_c();
        if middle_c == NAMER.middle_c {
            return Ok(Some(Self::from_number(number)));
        }
        let namer = NoteNamer { middle_c, ..NAMER };
        Ok(Some(Self::written(number, namer.format(number))))
    }

    #[doc = notes_doc!(Note.distance)]
    pub fn distance(&self, other: &Self) -> i16 {
        i16::from(self.number()) - i16::from(other.number())
    }

    fn respell(&self, flats: bool) -> Self {
        let namer = NoteNamer {
            middle_c: self.middle_c(),
            flats,
            unicode: !self.name().is_ascii(),
        };
        Self::written(self.number(), namer.name(self))
    }
    #[doc = notes_doc!(Note.as_sharp)]
    pub fn as_sharp(&self) -> Self {
        self.respell(false)
    }
    #[doc = notes_doc!(Note.as_flat)]
    pub fn as_flat(&self) -> Self {
        self.respell(true)
    }
    fn with_signs(&self, unicode: bool) -> Self {
        Self::written(
            self.number(),
            format!(
                "{}{}{}",
                self.letter(),
                signs(self.accidental(), unicode),
                self.octave()
            ),
        )
    }
    #[doc = notes_doc!(Note.ascii)]
    pub fn ascii(&self) -> Self {
        self.with_signs(false)
    }
    #[doc = notes_doc!(Note.unicode)]
    pub fn unicode(&self) -> Self {
        self.with_signs(true)
    }
    #[doc = notes_doc!(Note.spell)]
    pub fn spell(&self, letter: char) -> Result<Self, ValueError> {
        let letter = letter.to_ascii_uppercase();
        let base =
            natural(letter).ok_or_else(|| ValueError("expected a letter A through G".into()))?;
        let offset = i64::from(self.number()) - base;
        let delta = (offset + 5).rem_euclid(12) - 5;
        let octave = (offset - delta) / 12 + self.middle_c() - 5;
        let unicode = !self.name().is_ascii() || self.accidental() == 0;
        Ok(Self::written(
            self.number(),
            format!("{letter}{}{octave}", signs(delta, unicode)),
        ))
    }
}

impl PartialEq for Note {
    fn eq(&self, other: &Self) -> bool {
        self.number() == other.number()
    }
}
impl Eq for Note {}
impl PartialEq<u8> for Note {
    fn eq(&self, other: &u8) -> bool {
        self.number() == *other
    }
}
impl PartialEq<Note> for u8 {
    fn eq(&self, other: &Note) -> bool {
        *self == other.number()
    }
}
impl PartialOrd<u8> for Note {
    fn partial_cmp(&self, other: &u8) -> Option<Ordering> {
        self.number().partial_cmp(other)
    }
}
impl PartialOrd<Note> for u8 {
    fn partial_cmp(&self, other: &Note) -> Option<Ordering> {
        self.partial_cmp(&other.number())
    }
}
impl Ord for Note {
    fn cmp(&self, other: &Self) -> Ordering {
        self.number().cmp(&other.number())
    }
}
impl PartialOrd for Note {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Hash for Note {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.number().hash(state)
    }
}
impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&NAMER.name(self))
    }
}
impl FromStr for Note {
    type Err = ValueError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        NAMER.parse(s)
    }
}
impl TryFrom<&str> for Note {
    type Error = ValueError;
    fn try_from(s: &str) -> Result<Self, Self::Error> {
        s.parse()
    }
}
impl From<&Note> for Note {
    fn from(n: &Note) -> Self {
        n.clone()
    }
}
impl From<Note> for u8 {
    fn from(n: Note) -> Self {
        n.number()
    }
}

#[doc = notes_doc!(IntoNote)]
pub trait IntoNote {
    #[doc = notes_doc!(IntoNote.into_note)]
    fn into_note(self) -> Result<Note, ValueError>;
}
impl<T: TryInto<Note, Error: Into<ValueError>>> IntoNote for T {
    fn into_note(self) -> Result<Note, ValueError> {
        self.try_into().map_err(Into::into)
    }
}
impl From<std::convert::Infallible> for ValueError {
    fn from(value: std::convert::Infallible) -> Self {
        match value {}
    }
}
impl TryFrom<String> for Note {
    type Error = ValueError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}
impl TryFrom<&String> for Note {
    type Error = ValueError;
    fn try_from(value: &String) -> Result<Self, Self::Error> {
        value.parse()
    }
}
macro_rules! numbers {
    ($($t:ty),*) => {$(
        impl TryFrom<$t> for Note {
            type Error=ValueError;
            fn try_from(n:$t)->Result<Self,ValueError>{ Ok(Self::from_number(checked(i64::from(n))?)) }
        }
    )*}
}
numbers!(i64, i32, u8);

fn checked(n: i64) -> Result<u8, ValueError> {
    if !(0..=127).contains(&n) {
        return Err(ValueError("note must be in 0..=127".into()));
    }
    Ok(n as u8)
}
fn natural(c: char) -> Option<i64> {
    Some(match c {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    })
}
fn accidental(c: char) -> Option<i64> {
    Some(match c {
        '#' | '♯' | 's' => 1,
        'b' | '♭' => -1,
        '𝄪' => 2,
        '𝄫' => -2,
        _ => return None,
    })
}
fn signs(delta: i64, unicode: bool) -> String {
    let (single, double) = if delta < 0 {
        ("♭", "𝄫")
    } else {
        ("♯", "𝄪")
    };
    let count = delta.unsigned_abs() as usize;
    if !unicode {
        return (if delta < 0 { "b" } else { "#" }).repeat(count);
    }
    double.repeat(count / 2) + if count % 2 == 1 { single } else { "" }
}

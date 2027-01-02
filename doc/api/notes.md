# notes

Use `Note` to name a MIDI pitch and `NoteNamer` to choose how to display it.
Use `Tracker` to count note attacks and releases and follow the pedals on
each channel.

The constants `C4` and `c4` both mean middle C. Use `s` for a sharp,
`b` for a flat and an underscore for a negative octave. For example,
`Cs4` and `Db4` both have MIDI number 61, and `C_1` has number 0.
Constants cover naturals, single and double accidentals.

## Note

An immutable MIDI pitch with a written spelling.

Notes compare, sort and hash by MIDI number. D♭4 and C♯4 are equal.
Compare their names when the spelling matters. MIDI carries only the
number, so a received note uses the default spelling.

```python
import middy as md

note = md.Note("Db4")
assert note == md.notes.Cs4 == 61
assert note.name == "Db4"
assert str(note) == "C♯4"
assert note + 12 == md.notes.Db5
assert note - md.notes.C4 == 1
```

```rust
use middy::{notes, Note};

fn main() -> Result<(), middy::messages::ValueError> {
    let note = Note::new("Db4")?;
    assert_eq!(note, notes::Cs4);
    assert_eq!(note.name(), "Db4");
    assert_eq!(note.to_string(), "C♯4");
    assert_eq!(note.transpose(12), Some(notes::Db5));
    assert_eq!(note.distance(&notes::C4), 1);
    Ok(())
}
```

### new

Create a note from a MIDI number, a name or another note.

Numbers run from 0 to 127. Names use the default convention, with
middle C at C4. Use a `NoteNamer` to read a different octave convention.

### number

The MIDI number from 0 to 127. Middle C is always 60.

### name

The written name, including the octave. For example, a note entered
as `Db4` keeps that spelling even though it displays as C♯4 by default.

### letter

The written letter from A to G, in uppercase.

### accidental

The signed number of semitones from the natural letter.
A double flat gives −2 and a natural gives 0.

### octave

The written octave. B♯3 has octave 3 even though it sounds like C4.

### middle_c

The octave number assigned to middle C when interpreting this spelling.

### pitch_class

The MIDI number modulo 12. C is 0, C♯ and D♭ are 1, and B is 11.

### transpose

Shift the pitch by a signed number of semitones. A positive value raises
the pitch. Return None for out-of-range notes by default.

A shift of zero still applies the bounds and keeps the spelling of notes
already in range. Other shifts use Unicode sharps and keep the original
octave convention.

<!-- python -->
Pass an integer semitone count or a unit expression such as `'1 octave'`.

<!-- rust -->
Use transpose_with to select another overflow policy.

### distance

The signed distance in semitones from the other note to this one.
The result is positive when this note is higher.

### as_sharp

Spell black keys with sharps and white keys with natural letters.
Keep the octave convention and the choice of ASCII or Unicode.

### as_flat

Spell black keys with flats and white keys with natural letters.
Keep the octave convention and the choice of ASCII or Unicode.

### ascii

Use `#` and `b` for accidentals, keeping the letter and octave.
For example, F𝄪4 becomes F##4.

### unicode

Use ♯, ♭, 𝄪 and 𝄫 for accidentals, keeping the letter and octave.

### spell

Keep the pitch and use the requested letter from A to G.
Choose the octave that requires the fewest accidentals.
For example, spelling G4 with the letter F gives F𝄪4.

## NoteOverflow

Choose how transpose handles pitches outside the selected range.
Drop returns None (the default). Fail reports NoteRangeError. Clip uses
the nearest endpoint. Fold shifts by octaves until the note is in range
and requires at least 12 consecutive pitches. The default range is 0
through 127, including both endpoints.

<!-- python -->
Pass overflow='fold' or overflow=md.NoteOverflow.FOLD to transpose.

```python
import middy as md

note = md.Note("E6")
assert note.transpose(min="C4", max="B4", overflow="fold") == md.notes.E4
```

<!-- rust -->
Use transpose_with(semitones, NoteOverflow::Fold) to select a policy.
Use with_range to set inclusive bounds. To limit only the upper pitch,
use `NoteOverflow::Drop.with_range(0, "B3")?`. To limit only the lower pitch,
use `NoteOverflow::Drop.with_range("C4", 127)?`.

```rust
use middy::{notes, NoteOverflow};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let register = NoteOverflow::Fold.with_range("C4", notes::B4)?;
    assert_eq!(notes::E6.transpose_with(0, register)?, Some(notes::E4));
    Ok(())
}
```

## NoteNamer

Read and display note names using one octave convention.

The default namer uses Unicode sharps and calls middle C C4.
Choose flats or ASCII to match a score or display. Only the middle C
setting affects parsing.

```python
import middy as md

keyboard = md.NoteNamer(middle_c=3, flats=True, unicode=False)
note = keyboard.parse("C#3")
assert note.number == 61
assert keyboard(note) == "Db3"
assert md.notes.namer(note) == "C♯4"
```

```rust
use middy::{notes, NoteNamer};

fn main() -> Result<(), middy::messages::ValueError> {
    let keyboard = NoteNamer::new(3, true, false)?;
    let note = keyboard.parse("C#3")?;
    assert_eq!(note.number(), 61);
    assert_eq!(keyboard.name(&note), "Db3");
    assert_eq!(notes::NAMER.name(&note), "C♯4");
    Ok(())
}
```

### new

Choose the octave of middle C (3, 4 or 5), whether to use flats
and whether to use Unicode accidentals.

### middle_c

The octave number for MIDI note 60. The default is 4.

### flats

Use flats for black keys when enabled. The default is sharps.

### unicode

Use Unicode accidentals when enabled, or ASCII `#` and `b` otherwise.
The default is Unicode.

### name

Format the MIDI number using these preferences. The written name
on the note stays unchanged.

### parse

Read a letter, optional accidentals and an octave. The letter can be
upper or lower case. Use `#`, `s` or ♯ for sharps and `b` or ♭ for flats.
Repeated accidentals and the double signs 𝄪 and 𝄫 are accepted.
Mixing sharps and flats in one name is an error.

The written name keeps the accidentals, with `s` converted to ♯ and
an underscore before the octave converted to a minus sign. The final
pitch must be in the MIDI range from 0 to 127.

## namer

The default namer uses Unicode sharps and calls middle C C4.

## Tracker

Count attacks and matched releases and follow the pedals in an input stream.

Feed items one at a time in arrival order. Counts are separate for each
source, group, channel and MIDI version. It observes messages and cannot
tell how many voices a synthesizer is sounding.

```python
import middy as md

tracker = md.notes.Tracker()
tracker.feed(md.NoteOn('C4', channel=1).replace(stream='keys'))
assert tracker.snapshot().channels[0].notes[0].note == md.notes.C4
```


### new

Start with empty counts. The positive detail limit bounds the number
of sources and the number of channel records separately. The default
is 128. New entries never displace existing ones.

### feed

Observe one input item. A message must identify its stream.
A diagnostic or a change of clock clears the affected source's history.
A system reset clears history for its source and group, including
later observations on that group.

A MIDI 1 Note On with zero velocity counts as a release. In MIDI 2 it
counts as an attack.

### invalidate

Discard the history for one source after a gap. Mark its counts
uncertain without generating releases or sending MIDI.

### channel_states

Copy the observations for one source, group and channel, with a separate
entry for each MIDI version seen. An absent group selects ungrouped
traffic. An unobserved address gives an empty list.

### snapshot

Copy all retained channel observations and counters into a report.
Later input leaves this report unchanged.

## Report

A snapshot of the channels and counters in a tracker.

### channels

Retained observations in order of source, group, channel and MIDI version.

### omitted_events

Observations omitted when the source or channel limit was full.

### boundaries

Count of history breaks, including explicit invalidations, diagnostics,
clock changes and observed system resets.

## ChannelState

Note and pedal observations for one source, group, channel and MIDI version.

### source

The stream identifier carried by the input messages.

### group

The MIDI group from 1 to 16, or no group for ungrouped traffic.

### channel

The MIDI channel from 1 to 16.

### version

The MIDI version, 1 or 2. A channel can have both versions.

### notes

Notes with a nonzero held or released count, sorted by MIDI number.

### sustain

The last value of controller 64, or no value if sustain is unknown.

### sostenuto

The last value of controller 66, or no value if sostenuto is unknown.

### unmatched_releases

Releases observed without a corresponding held note. Each such release
marks this channel uncertain.

### uncertain

True after a break in history, an unmatched release or a counter overflow.
False gives no information about notes already held when observation began.

## NoteState

Observed counts for one MIDI note number on a channel.

### note

The observed pitch as a `Note`, using the default spelling.

### held

Outstanding attacks. Repeated attacks on the same key can raise this
count above one. A matched release reduces it even with sustain down.

### released

Matched releases since the last break in history. Pedal position does
not affect this count.

## IntoNote

Rust constructors accept a note, a note name or a MIDI number through
this trait.

### into_note

Convert the value to a note, reporting an invalid spelling or pitch.

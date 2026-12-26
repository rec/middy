// Generated from doc/api/notes.md by scripts/generate_docs.py.
macro_rules! notes_doc {
    (notes) => { r##"Use `Note` to name a MIDI pitch and `NoteNamer` to choose how to display it.
Use `Tracker` to count note attacks and releases and follow the pedals on
each channel.

The constants `C4` and `c4` both mean middle C. Use `s` for a sharp,
`b` for a flat and an underscore for a negative octave. For example,
`Cs4` and `Db4` both have MIDI number 61, and `C_1` has number 0.
Constants cover naturals, single and double accidentals."## };
    (Note) => { r##"An immutable MIDI pitch with a written spelling.

Notes compare, sort and hash by MIDI number. D♭4 and C♯4 are equal.
Compare their names when the spelling matters. MIDI carries only the
number, so a received note uses the default spelling.

```rust
use middy::{notes, Note};

let note = Note::new("Db4").unwrap();
assert_eq!(note, notes::Cs4);
assert_eq!(note.name(), "Db4");
assert_eq!(note.to_string(), "C♯4");
assert_eq!(note.transpose(12).unwrap(), notes::Db5);
assert_eq!(note.distance(&notes::C4), 1);
```"## };
    (python Note) => { r##"An immutable MIDI pitch with a written spelling.

Notes compare, sort and hash by MIDI number. D♭4 and C♯4 are equal.
Compare their names when the spelling matters. MIDI carries only the
number, so a received note uses the default spelling.

Create a note from a MIDI number, a name or another note.

Numbers run from 0 to 127. Names use the default convention, with
middle C at C4. Use a `NoteNamer` to read a different octave convention.

>>> import middy as md

>>> note = md.Note("Db4")
>>> assert note == md.notes.Cs4 == 61
>>> assert note.name == "Db4"
>>> assert str(note) == "C♯4"
>>> assert note + 12 == md.notes.Db5
>>> assert note - md.notes.C4 == 1"## };
    (Note.new) => { r##"Create a note from a MIDI number, a name or another note.

Numbers run from 0 to 127. Names use the default convention, with
middle C at C4. Use a `NoteNamer` to read a different octave convention."## };
    (Note.number) => { r##"The MIDI number from 0 to 127. Middle C is always 60."## };
    (Note.name) => { r##"The written name, including the octave. For example, a note entered
as `Db4` keeps that spelling even though it displays as C♯4 by default."## };
    (Note.letter) => { r##"The written letter from A to G, in uppercase."## };
    (Note.accidental) => { r##"The signed number of semitones from the natural letter.
A double flat gives −2 and a natural gives 0."## };
    (Note.octave) => { r##"The written octave. B♯3 has octave 3 even though it sounds like C4."## };
    (Note.middle_c) => { r##"The octave number assigned to middle C when interpreting this spelling."## };
    (Note.pitch_class) => { r##"The MIDI number modulo 12. C is 0, C♯ and D♭ are 1, and B is 11."## };
    (Note.transpose) => { r##"Shift the pitch by a signed number of semitones. A positive value raises
the pitch. The result must fit in the MIDI range from 0 to 127.

A shift of zero keeps the spelling. Other shifts use Unicode sharps and
keep the octave convention of the original note."## };
    (Note.distance) => { r##"The signed distance in semitones from the other note to this one.
The result is positive when this note is higher."## };
    (Note.as_sharp) => { r##"Spell black keys with sharps and white keys with natural letters.
Keep the octave convention and the choice of ASCII or Unicode."## };
    (Note.as_flat) => { r##"Spell black keys with flats and white keys with natural letters.
Keep the octave convention and the choice of ASCII or Unicode."## };
    (Note.ascii) => { r##"Use `#` and `b` for accidentals, keeping the letter and octave.
For example, F𝄪4 becomes F##4."## };
    (Note.unicode) => { r##"Use ♯, ♭, 𝄪 and 𝄫 for accidentals, keeping the letter and octave."## };
    (Note.spell) => { r##"Keep the pitch and use the requested letter from A to G.
Choose the octave that requires the fewest accidentals.
For example, spelling G4 with the letter F gives F𝄪4."## };
    (NoteNamer) => { r##"Read and display note names using one octave convention.

The default namer uses Unicode sharps and calls middle C C4.
Choose flats or ASCII to match a score or display. Only the middle C
setting affects parsing.

```rust
use middy::{notes, NoteNamer};

let keyboard = NoteNamer::new(3, true, false).unwrap();
let note = keyboard.parse("C#3").unwrap();
assert_eq!(note.number(), 61);
assert_eq!(keyboard.name(&note), "Db3");
assert_eq!(notes::NAMER.name(&note), "C♯4");
```"## };
    (NoteNamer.new) => { r##"Choose the octave of middle C (3, 4 or 5), whether to use flats
and whether to use Unicode accidentals."## };
    (NoteNamer.middle_c) => { r##"The octave number for MIDI note 60. The default is 4."## };
    (NoteNamer.flats) => { r##"Use flats for black keys when enabled. The default is sharps."## };
    (NoteNamer.unicode) => { r##"Use Unicode accidentals when enabled, or ASCII `#` and `b` otherwise.
The default is Unicode."## };
    (NoteNamer.name) => { r##"Format the MIDI number using these preferences. The written name
on the note stays unchanged."## };
    (NoteNamer.parse) => { r##"Read a letter, optional accidentals and an octave. The letter can be
upper or lower case. Use `#`, `s` or ♯ for sharps and `b` or ♭ for flats.
Repeated accidentals and the double signs 𝄪 and 𝄫 are accepted.
Mixing sharps and flats in one name is an error.

The written name keeps the accidentals, with `s` converted to ♯ and
an underscore before the octave converted to a minus sign. The final
pitch must be in the MIDI range from 0 to 127."## };
    (namer) => { r##"The default namer uses Unicode sharps and calls middle C C4."## };
    (Tracker) => { r##"Count attacks and matched releases and follow the pedals in an input stream.

Feed items one at a time in arrival order. Counts are separate for each
source, group, channel and MIDI version. It observes messages and cannot
tell how many voices a synthesizer is sounding."## };
    (python Tracker) => { r##"Count attacks and matched releases and follow the pedals in an input stream.

Feed items one at a time in arrival order. Counts are separate for each
source, group, channel and MIDI version. It observes messages and cannot
tell how many voices a synthesizer is sounding.

Start with empty counts. The positive detail limit bounds the number
of sources and the number of channel records separately. The default
is 128. New entries never displace existing ones."## };
    (Tracker.new) => { r##"Start with empty counts. The positive detail limit bounds the number
of sources and the number of channel records separately. The default
is 128. New entries never displace existing ones."## };
    (Tracker.feed) => { r##"Observe one input item. A message must identify its stream.
A diagnostic or a change of clock clears the affected source's history.

A MIDI 1 Note On with zero velocity counts as a release. In MIDI 2 it
counts as an attack."## };
    (Tracker.invalidate) => { r##"Discard the history for one source after a gap. Mark its counts
uncertain without generating releases or sending MIDI."## };
    (Tracker.channel_states) => { r##"Copy the observations for one source, group and channel, with a separate
entry for each MIDI version seen. An absent group selects ungrouped
traffic. An unobserved address gives an empty list."## };
    (Tracker.snapshot) => { r##"Copy all retained channel observations and counters into a report.
Later input leaves this report unchanged."## };
    (Report) => { r##"A snapshot of the channels and counters in a tracker."## };
    (Report.channels) => { r##"Retained observations in order of source, group, channel and MIDI version."## };
    (Report.omitted_events) => { r##"Observations omitted when the source or channel limit was full."## };
    (Report.boundaries) => { r##"Count of history breaks, including explicit invalidations, diagnostics,
clock changes and observed system resets."## };
    (ChannelState) => { r##"Note and pedal observations for one source, group, channel and MIDI version."## };
    (ChannelState.source) => { r##"The stream identifier carried by the input messages."## };
    (ChannelState.group) => { r##"The MIDI group from 1 to 16, or no group for ungrouped traffic."## };
    (ChannelState.channel) => { r##"The MIDI channel from 1 to 16."## };
    (ChannelState.version) => { r##"The MIDI version, 1 or 2. A channel can have both versions."## };
    (ChannelState.notes) => { r##"Notes with a nonzero held or released count, sorted by MIDI number."## };
    (ChannelState.sustain) => { r##"The last value of controller 64, or no value if sustain is unknown."## };
    (ChannelState.sostenuto) => { r##"The last value of controller 66, or no value if sostenuto is unknown."## };
    (ChannelState.unmatched_releases) => { r##"Releases observed without a corresponding held note. Each such release
marks this channel uncertain."## };
    (ChannelState.uncertain) => { r##"True after a break in history, an unmatched release or a counter overflow.
False gives no information about notes already held when observation began."## };
    (NoteState) => { r##"Observed counts for one MIDI note number on a channel."## };
    (NoteState.note) => { r##"The observed pitch as a `Note`, using the default spelling."## };
    (NoteState.held) => { r##"Outstanding attacks. Repeated attacks on the same key can raise this
count above one. A matched release reduces it even with sustain down."## };
    (NoteState.released) => { r##"Matched releases since the last break in history. Pedal position does
not affect this count."## };
    (IntoNote) => { r##"Rust constructors accept a note, a note name or a MIDI number through
this trait."## };
    (IntoNote.into_note) => { r##"Convert the value to a note, reporting an invalid spelling or pitch."## };
}

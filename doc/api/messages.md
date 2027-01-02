# messages

Build immutable MIDI messages and timed sequences. Channel numbers run
from 1 through 16. An output can supply a missing channel. A message's
timestamp, port, stream and packet span describe its origin and do not
affect its wire encoding, equality or hashing. Transposition and builders
preserve that information. Assign a channel before encoding directly.

```rust
use middy::messages::{Message, NoteOn, PrimitiveMessage, ValueError};

fn main() -> Result<(), ValueError> {
    let note = NoteOn::new(60)?
        .with_velocity(70)?
        .with_channel(2)?
        .with_stream("keyboard")?;
    if let Some(high) = note.transpose(12) {
        println!("{:?}", high.encode()?);
    }
    Ok(())
}
```


## TimedNote

Play one note for a duration. Numeric durations and start offsets in
Python are always seconds. Beat durations use the output tempo.
Live input delivers separate attacks and releases.

Equality and hashing use the note, velocity, channel, duration, start
offset and pitch bends in order. Durations compare by magnitude and
whether they use beats or seconds. Pitch bend amounts compare by their
encoded values.

```python
import middy as md

note = md.TimedNote(0.5, "Db4")
beat = md.TimedNote("1 beat", md.notes.Cs4)
assert note.note == beat.note
```

### replace

Change the specified fields and keep the pitch bends.

### transpose

Shift the pitch, keeping the duration, start offset, velocity, channel
and pitch bends. Return None by default if the new pitch is out of range.

<!-- rust -->
Use transpose_with to select another overflow policy.

## Chord

Play notes relative to a common start. Each note keeps its own offset
and duration.

Chords compare and hash by their ordered notes.

```python
import middy as md

chord = md.Chord(
    md.TimedNote(0.5, 'C4'),
    md.TimedNote(0.5, 'E4'),
    md.TimedNote(0.5, 'G4'),
)
assert len(chord.notes) == 3
```

### replace

Return a chord with the specified notes in the order supplied.

### transpose

Shift each note independently, preserving order and duplicates.
By default, omit out-of-range notes and return None if none remain.
Playback ends when the last remaining note finishes. In fail mode,
one out-of-range note rejects the whole chord.

```python
import middy as md

chord = md.Chord(md.TimedNote(1, 115), md.TimedNote(2, 120))
high = chord.transpose('1 octave')
assert [n.note for n in high.notes] == [127]
folded = chord.transpose(12, overflow='fold')
assert [n.note for n in folded.notes] == [127, 120]
middle = chord.transpose(min='C4', max='B4', overflow='fold')
assert [n.note for n in middle.notes] == [67, 60]
```

```rust
use middy::{Beats, Chord, TimedNote, NoteOverflow};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let chord = Chord::new([
        TimedNote::new(Beats::from(1), 115)?,
        TimedNote::new(Beats::from(2), 120)?,
    ]);
    assert_eq!(chord.clone().transpose(12).unwrap().notes().len(), 1);
    let folded = chord.transpose_with(12, NoteOverflow::Fold)?.unwrap();
    assert_eq!(folded.notes()[1].note(), 120);
    let register = NoteOverflow::Fold.with_range("C4", "B4")?;
    let middle = folded.transpose_with(0, register)?.unwrap();
    assert_eq!(middle.notes()[0].note(), 67);
    Ok(())
}
```

## Rest

Advance playback by a duration without sending a message.

Rests compare and hash by duration. Beat and second durations are distinct.

```python
import middy as md

with md.testing.Output(bpm=120) as output:
    output.send(md.Rest('1 beat'))
    assert output.clock.now_ns == 500_000_000
```

### replace

Return a rest with the specified duration.

## Message

Common interface for MIDI messages. Construct a concrete message such as
NoteOn. Messages compare by their musical content, ignoring provenance.

<!-- python -->
In Python, call replace on a concrete message to copy it with changed fields.

<!-- rust -->
In Rust, use the message's `with_*` methods to change individual fields.

## Channel messages

- `NoteOn` Start a note with an attack velocity. MIDI 1 receivers interpret velocity zero as a release.

Use a matching NoteOff to release the note. For a fixed duration,
use TimedNote instead.

```python
import middy as md

attack = md.NoteOn("Db4", velocity=80, channel=2)
release = md.NoteOff(attack.note, channel=attack.channel)
assert attack.note == md.notes.Cs4
```

- `NoteOff` Release a note on its original channel, optionally specifying release velocity.
- `PolyPressure` Change aftertouch for one note on a channel.
- `ControlChange` Set a numbered controller on one channel.

```python
import middy as md

sustain = md.ControlChange(64, 127, channel=1)
release = sustain.replace(value=0)
assert sustain.value == 127 and release.value == 0
```

- `ProgramChange` Select a program, optionally specifying the bank.

Programs run from 1 to 128. To select a bank, supply both bank
bytes. Send this message before the first note that needs the new sound.

- `ChannelPressure` Set aftertouch for the whole channel.
- `PitchBend` Move pitch relative to the channel's current tuning. The receiver sets the bend range.
- `ParameterSet` Select a registered or nonregistered parameter and set its value.
- `ParameterStep` Select a parameter and request an increment or decrement.
- `ControllerFamily` Choose the registered or assignable MIDI 2 controller namespace.
- `PerNoteController` Set a MIDI 2 controller for one note.
- `PerNoteManagement` Detach or reset MIDI 2 per-note controllers.
- `ParameterController` Set a MIDI 2 registered or assignable controller to an absolute value.
- `RelativeParameterController` Apply a signed change to a MIDI 2 controller.
- `PerNotePitchBend` Bend one MIDI 2 note independently of other notes on its channel.

## System messages

- `SysEx` Seven-bit System Exclusive data without the F0 and F7 framing bytes.

```python
import middy as md

request = md.SysEx(bytes.fromhex('7E 7F 06 01'))
assert md.midi1.encode(request).hex() == 'f07e7f0601f7'
```

- `QuarterFrame` Carry one of eight pieces of a MIDI Time Code position.
- `SongPosition` Set the playback position in units of six MIDI clocks.
- `SongSelect` Select a song by its seven-bit number.
- `TuneRequest` Ask the receiving instrument to tune its oscillators.
- `TimingClock` Advance the MIDI clock by one twenty-fourth of a quarter note.
- `Start` Start playback from the beginning.
- `Continue` Resume playback at the current song position.
- `Stop` Stop playback while retaining the current song position.
- `ActiveSensing` Signal that the MIDI connection is still active.
- `SystemReset` Ask the receiver to return to its initial state.

## Message fields

- `duration` Length in seconds or explicitly specified beats.
- `start` Delay from the sequence or chord origin to the attack.
- `bend` Return a note with a pitch change in semitones at an offset from its attack.
- `notes` Notes sharing this chord's time origin.
- `transpose` Shift note addresses by semitones. Leave other messages unchanged. Return None for out-of-range notes by default.

<!-- rust -->
Use transpose_with to select another overflow policy.

<!-- python -->

```python
import middy as md

low = md.NoteOn('C3', channel=2)
high = low.transpose('1 octave')
assert high.note == md.notes.C4 and high.channel == 2
assert md.NoteOn(127).transpose(2) is None
assert md.NoteOn(127).transpose(2, overflow='fold').note == 117
```

- `port` Description of the port that supplied this message, if known.
- `span` First and last packets contributing to the message.
- `attribute_type` MIDI 2 code specifying how to interpret the note attribute.
- `attribute_data` Sixteen bits of MIDI 2 note attribute data.
- `direction` Whether to increment or decrement the selected parameter.
- `family` Namespace in which to interpret the parameter or controller.
- `bank` Bank containing the addressed controller.
- `flags` Per-note controller reset and detach bits.
- `index` Controller index within its bank.
- `message_type` Quarter-frame piece number from 0 to 7.
- `position` Number of six-clock units since the start of the song.
- `program` Program number from 1 to 128. Encoding subtracts one to produce the wire value from 0 to 127.
- `song` Song number from 0 to 127.
- `value` Numeric payload in the message's native resolution.

## Rust API

- `PrimitiveMessage` A single message that can be encoded directly.
- `Command` A musical operation that can expand into several primitive messages.
- `AnyCommand` One of the supported compound or expandable channel commands.
- `AnyMessage` One primitive message with its concrete type retained.
- `ValueError` Invalid musical value or incompatible encoding request.
- `kind` Name of the concrete message type.
- `Registered` Controller assigned by the MIDI specification.
- `Assignable` Controller assigned by a device or application.
- `validate` Check the consistency of the optional message metadata.
- `metadata` Source and timing information, when present.
- `with_metadata` Attach validated metadata without changing the musical content.
- `without_metadata` Clear the message's provenance.
- `with_port` Attach a description of the source port.
- `with_timestamp` Attach a timestamp on the supplied clock.
- `with_stream` Assign a nonempty stream identity.
- `with_span` Attach the range of packets that produced this message.
- `without_channel` Leave the channel to be resolved by the output.
- `without_group` Remove the group when the protocol permits ungrouped transmission.
- `create` Construct a message with checked payload values and no source metadata.
- `new_midi2` Construct a MIDI 2 message in group 1.
- `new_with` Choose the controller namespace explicitly.
- `ControlChange.new_with` Set the value and its bit depth together.
- `with_parameter` Select the parameter number within its family.
- `with_value` Replace the value within the selected resolution.
- `with_resolution` Choose the number of bits for the controller or parameter.
- `with_family` Select the parameter or controller namespace.
- `with_direction` Select an increment or decrement.
- `with_program` Select a program from 1 to 128.
- `with_bank` Supply the bank to select before changing program.
- `without_bank` Send only the program selection.
- `with_controller` Change the addressed controller.
- `with_field` Replace this field after checking the range for the current MIDI version.
- `with_attribute` Set the MIDI 2 attribute after validating its range.
- `with_velocity` Set the attack velocity of the performed note.
- `ProgramChange.new` Construct a program change without an explicit bank.
- `ControlChange.new` Construct a MIDI 1 controller change.
- `ParameterSet.new` Select a parameter number and its absolute value.
- `ParameterStep.new` Select a registered parameter by number.
- `SysEx.new` Build a System Exclusive message from its data bytes.
- `SysEx.from_wire` Parse one complete MIDI 1 SysEx message. The first byte must be 0xF0, the last must be 0xF7 and every byte between them must be in 0..=127. The returned data excludes both framing bytes.

```rust
use middy::SysEx;

fn main() {
    let message = SysEx::from_wire(&[0xF0, 0x7D, 1, 0xF7]).unwrap();
    assert_eq!(message.data(), &[0x7D, 1]);
    assert!(SysEx::from_wire(&[0xF0, 0x7D, 1]).is_err());
}
```
- `Beats` Musical duration expressed as an exact nonnegative fraction of a quarter note.
- `Beats.new` Construct a beat count with a nonzero denominator.
- `Beats.value` Reduced fraction of quarter notes.
- `Time` Elapsed time independent of playback tempo.
- `TimedNote.new` Pair a pitch with an elapsed duration or explicit beat count.
- `Rest.new` Wait for the given elapsed duration or beat count.
- `Chord.new` Combine notes without changing their relative offsets.
- `with_duration` Set the duration in seconds or explicit beats.
- `TimedNote.with_note` Set the pitch, preserving the note's timing and expression.
- `Chord.with_notes` Set the notes in the order supplied.

## Python arguments

- `argument.NoteOn.velocity` Attack velocity from 0 to 127 for MIDI 1 or 0 to 65535 for MIDI 2. Defaults to 90 or its scaled equivalent.
- `argument.NoteOff.velocity` Release velocity from 0 to 127 for MIDI 1 or 0 to 65535 for MIDI 2. Defaults to zero.
- `argument.TimedNote.velocity` Attack velocity from 0 to 127. Defaults to 90.
- `argument.TimedNote.start` Delay before the note sounds, in seconds or explicit beats.
- `argument.PitchBend.value` Signed bend centered at zero. MIDI 1 spans −8192 to 8191. MIDI 2 uses a signed 32-bit value.
- `argument.ControlChange.resolution` Value width in bits. Use 7 or 14 for MIDI 1 and 32 for MIDI 2.
- `argument.attribute_type` MIDI 2 note attribute code from 0 to 3. Zero means no attribute.
- `argument.attribute_data` Sixteen-bit MIDI 2 value. Must be zero when attribute_type is zero.

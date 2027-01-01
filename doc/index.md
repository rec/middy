# middy

Send, receive and record MIDI in Python or Rust on macOS, Linux and Windows.
Connect a hardware or software synthesizer to hear the notes. You can also
[try the examples with an in-memory output](testing.md).

[Install for Python](../README.md#install-for-python) ·
[Install for Rust](../README.md#install-for-rust) ·
[Platform support](../README.md#platform-support) ·
[Migration guide](migration.md)

## Choose a task

- [Play notes in Python](examples.md)
- [Play notes in Rust](rust-examples.md)
- [Route a keyboard by channel and pitch](input.md)
- [Record and replay a performance](archive-format.md)
- [Play and transpose a MIDI file](files.md)
- [Back up and restore an instrument](sysex-dumps.md)
- [Tune individual keys](tuning.md)
- [Test a MIDI application without devices](testing.md)
- [Compare Python performance with Mido and python-rtmidi](performance.md)

## Messages, packets and recordings

A **message** describes a MIDI operation such as Note On. A **packet** carries
encoded MIDI 1 bytes or Universal MIDI Packet (UMP) words. Most applications
work with messages. Choose raw input to inspect the packets themselves.

An **input item** is a message or a diagnostic, such as a report of lost
packets. Ordinary iteration skips diagnostics. Use `items()` when they matter.
A **stream** identifies the source. A **clock** tells you how to interpret
its timestamps. Two ports may use different clocks.

A **recording** contains the captured records and a report. Records can
include stream and clock declarations, messages and gaps. Check the recording
report before saving a take. The **playback report** tells you how many
events the output sent and whether playback was cancelled.

## Note names

See the [notes reference](api/notes.md) for Python and Rust examples.

Use a MIDI number, a string or a `Note` wherever a message takes a note.
For example, `md.NoteOn(61)`, `md.NoteOn('Db4')` and `md.NoteOn(md.notes.Cs4)`
send the same pitch. In a constant, `s` means sharp and an underscore means
a negative octave. `md.notes.C_1` is MIDI note 0.

```python
import middy as md

note = md.NoteOn('Db4').note
assert note.number == 61
assert note.name == 'Db4'
assert str(note) == 'C♯4'

keyboard = md.NoteNamer(middle_c=3, flats=True, unicode=False)
assert keyboard(note) == 'Db3'
assert keyboard.parse('Db3') == note
```

`note.name` keeps the written spelling. MIDI carries only the number, so
received notes use the default spelling. `str(note)` and `md.notes.namer(note)`
use Unicode sharps and call middle C C4. A `NoteNamer` can use flats, ASCII
accidentals and C3, C4 or C5 for middle C.

Notes compare and hash by pitch. Subtract two notes to get their distance
in semitones. Add or subtract an integer to transpose a note. Going outside
the MIDI range with these operators raises `md.NoteRangeError`.
The `transpose()` method returns `None` by default for an out-of-range pitch.
To change spelling while keeping the
pitch, use `note.spell('B')`, `note.as_flat()` or `note.as_sharp()`.

## Choose a port

To see which MIDI outputs Python can use, run

```python
import middy as md

output = md.Output()
try:
    for port in output.ports():
        print(port.name)
finally:
    output.close()
```

Use the same client and the same list of ports to connect. Refreshing the
list invalidates earlier port handles. A name pattern follows all matching
ports, including new arrivals. Use `connect(port)` for a single endpoint.

## API reference

- [middy](api/middy.md), [notes](api/notes.md), [messages](api/messages.md)
  and [shared fields](api/fields.md)
- [Live MIDI](api/midi.md), [discovery](api/discovery.md),
  [topology](api/topology.md), [routing](api/routing.md) and [events](api/events.md)
- [Files](api/files.md), [SMF](api/smf.md), [clips](api/clip.md)
  and [archives](api/archive.md)
- [MIDI 1](api/midi1.md), [UMP](api/ump.md), [translation](api/translation.md),
  [SysEx](api/sysex.md), [universal messages](api/universal.md) and [MIDI-CI](api/ci.md)
- [Controls](api/controls.md), [state](api/state.md), [MPE](api/mpe.md),
  [General MIDI](api/gm.md), [tuning](api/tuning.md) and [timecode](api/timecode.md)
- [Testing](api/testing.md), [inspection](api/inspection.md),
  [metrics](api/metrics.md) and [command line](api/cli.md)
- [Drivers](api/drivers.md) and [transport](api/transport.md) in Rust

For exact signatures, see the [Python type stubs](../middy/) or generate
the Rust reference with `cargo doc -p middy --no-deps --open`.

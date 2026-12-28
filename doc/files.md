# Play and transpose a MIDI file

Use `timed()` to play tracks together at the tempo stored in the file.
The stream name identifies this performance. Pass the timeline's `origin`
when sending to preserve the silence before the first message.

```python
import middy as md

output = md.Output()
port, = output.ports()
with md.Reader('song.mid') as song, output.connect(port):
    timed = song.timed(stream='song')
    output.send(timed, origin=timed.origin)
```

In Rust, `timed` takes ownership of the reader. Both examples select one
discovered output and expect exactly one to be available.

```rust,no_run
use middy::{Output, PlaybackOptions, Reader};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let timed = Reader::open("song.mid")?.timed("song".into(), None, 128, 8_388_608, false)?;
    let options = PlaybackOptions {
        origin: Some(timed.origin()),
        ..Default::default()
    };
    let mut output = Output::new();
    let ports = output.ports()?;
    let [port] = ports.as_slice() else {
        return Err("expected one MIDI output".into());
    };
    let mut output = output.connect(port)?;
    output.send_with(timed, &options)?;
    output.close()?;
    Ok(())
}
```

Type 2 Standard MIDI Files contain independent sequences. Select one by its
zero-based index with `sequence=0` in Python or `Some(0)` as the second
argument to `timed` in Rust. `merged()` also requires an explicit sequence for
type 2. Omit the selection for types 0 and 1.

## File formats

`Reader` detects the format from the contents. `Writer` and `write` use the
filename extension for paths. In Python, `Writer` defaults to the middy
archive format for a binary stream. Set `format` to choose another format.

`payload_limit` bounds each variable-length payload in bytes. For a Standard
MIDI File, the entire header payload counts toward this limit, including its
six required bytes. Archive writers need at least 15 bytes for the trailer.
Fixed-size UMP packets in MIDI Clip files are exempt.

| Extension | Format | Ordinary reader yields |
| --- | --- | --- |
| `.mid`, `.midi` | Standard MIDI File | Header followed by track events |
| `.clip`, `.midi2` | MIDI Clip | Decoded packet entries with clip timing |
| `.syx` | SysEx dump | SysEx messages in wire order, without timestamps |
| `.middy` | Middy archive | Clock and stream declarations, timed messages and any recorded diagnostics |

Choose ordinary iteration, `merged()` or `timed()` before reading. In Python,
keep the reader context open while consuming its view. Closing the reader
closes a file it opened and invalidates the view. A file object supplied by
the caller stays open. Use `merged()` for SMF events in tick order or `timed()`
for timestamped SMF or Clip messages. Archives already carry timestamps.

Use `write` to publish a complete file after successful finalization. By
default it uses an exclusive rename to protect existing destinations. On Unix
filesystems that lack exclusive rename, it can publish through a hard link.
With overwrite enabled, `write` replaces the destination after finalization.
An incremental `Writer` opens its destination immediately. In Rust, call
`finish()` to validate completion. In Python, a `Writer` context calls it on
successful exit.

## Save a copy one octave higher

Read the original file directly to keep its tracks and tempo changes.
Skip channel 10 so General MIDI drums still play the same sounds.
If a shifted note falls outside the MIDI range of 0 through 127,
transposition raises `ValueError` and `write` leaves the destination unpublished.

```python
import middy as md

def up_an_octave(song):
    for m in song:
        # Some messages don't have a channel!
        if getattr(m, 'channel', 10) != 10:
            m = m.transpose(12)  # '1 octave' works too
        yield m


with md.Reader('song.mid') as song:
    md.write(up_an_octave(song), 'song-up.mid')
```

## Check data before writing

For a MIDI 2.0 packet, the first word tells you how many words to read.
For a Standard MIDI File, check a tempo event's data before inserting it.

```python
import middy as md

print(md.ump.word_count(0x40903C00))  # Two 32-bit words in this UMP packet.
md.smf.validate_meta(81, b'\x07\xa1\x20')  # Valid tempo: 500,000 microseconds/beat.
```

## Feed a MIDI Clip timeline directly

Ordinary Clip iteration yields an entry for each decoded UMP, including
clock stamps, configuration and clip markers. An entry carries a decoded
message, its absolute clip tick and whether it is in the performance
sequence. If you have raw UMP words, decode them with `ump.decode` in Python
or `ump::decode` in Rust. Construct entries with `clip.Entry` in Python or
`clip::Entry::new` in Rust. The start and end markers are in the sequence.
A delta clockstamp before the start marker is outside it.

Handle profile tags separately before feeding the timeline. They precede
the clip clock and have no tick. The timeline uses configuration tempo
for timing. To emit timestamped configuration packets as well, pass
`include_configuration=True` in Python or `true` to the Rust constructor.
Other pre-sequence configuration packets require this option or explicit
handling by the caller.

This clip starts at tick zero and holds a note from the second beat to the
third. With the default tempo, the attack is at half a second and the release
is at one second. Feed the entries in order and collect the results from
`finish()` as well, including diagnostics for incomplete packet assemblies.

```python
from middy import clip, messages, ump

timeline = clip.Timeline(stream='clip')
entries = [
    (0, False, ump.DeltaClockstamp(ticks=0)),
    (0, False, ump.DeltaClockstampTicksPerQuarter(ticks=480)),
    (0, False, ump.DeltaClockstamp(ticks=0)),
    (0, True, ump.start_of_clip()),
    (480, True, ump.DeltaClockstamp(ticks=480)),
    (480, True, messages.NoteOn(60, version=2, group=1, channel=1)),
    (960, True, ump.DeltaClockstamp(ticks=480)),
    (960, True, messages.NoteOff(60, version=2, group=1, channel=1)),
    (960, True, ump.DeltaClockstamp(ticks=0)),
    (960, True, ump.end_of_clip()),
]
items = []
for tick, in_sequence, message in entries:
    entry = clip.Entry(tick=tick, in_sequence=in_sequence, message=message)
    items.extend(timeline.feed(entry))
items.extend(timeline.finish())
```

Use an output configured for UMP on a UMP-capable backend to play the
resulting MIDI 2.0 messages. In Python, pass `encoding=md.Encoding.Ump` to
`Output`. In Rust, set `encoding: Encoding::Ump` in the
`transport::OutputOptions` passed to `Output::with_transport`.

Structured SysEx messages such as those returned by `gm.reverb_parameter` in
Python and `gm::reverb_parameter` in Rust can be sent in a timed sequence or
passed to the unified file writer. SYX files store their wire bytes and omit
timing. Middy archives preserve their timestamps and store the messages as SysEx.

SYX writers reject UMP SysEx7 and SysEx8 packets, including those stored as
opaque words or containing a whole message. To make a SYX backup, assemble
any fragments and convert compatible messages to MIDI 1 SysEx first. Use a
Middy archive to keep the original packets.

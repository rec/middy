# files

Detect input formats from file contents and select output formats from
filenames. SYX output keeps MIDI 1 SysEx messages and discards timing and
other traffic. It rejects UMP SysEx7 and SysEx8 packets, recorded gaps
and discontinuities.
Use .mid or .midi for Standard MIDI Files, .clip or .midi2 for clips,
.syx for SysEx and .middy for archives.

`payload_limit` bounds each variable-length payload in bytes. For a Standard
MIDI File, this includes the entire header payload, including its six required
bytes. Archive writers require at least 15 bytes for the trailer.
Fixed-size UMP packets in MIDI Clip files are exempt.

## Reader

Choose ordinary, merged or timed iteration before reading.

<!-- python -->
In Python, all views share one cursor. Closing the reader invalidates its
views and leaves borrowed streams open.

<!-- rust -->
In Rust, calling `merged` or `timed` consumes the reader and returns the
selected iterator.

```python
import middy as md

request = md.SysEx(bytes.fromhex('7E 7F 06 01'))
md.write([request], 'request.syx')
with md.Reader('request.syx') as reader:
    assert list(reader) == [request]
```


## Writer

Write records incrementally. Overwriting an existing path replaces it
immediately. Use the module's write function to defer replacement until
the whole file has been written successfully.
Call finish to validate completion and report final write errors.

```python
import middy as md

title = md.archive.Metadata(key='title', data=b'Sound check')
with md.Writer('check.middy') as writer:
    writer.write(title)
```


## File operations

- `write` Write records to a path. Overwrite replaces it after successful completion. A SYX backup needs at least one MIDI 1 SysEx message and rejects UMP SysEx packets.

Choose the format with the filename extension. Use .mid for a Standard
MIDI File, .clip for a MIDI Clip, .syx for System Exclusive messages or
.middy for an archive.

```python
import middy as md

request = md.SysEx(bytes.fromhex('7E 7F 06 01'))
md.write([request], 'request.syx')
with md.Reader('request.syx') as reader:
    md.write(reader, 'copy.syx')
```

An existing destination is protected unless you enable overwrite.
Use Writer to append records one at a time as they arrive.

- `Writer.write` Append one record in the selected output format.
- `Writer.finish` Finalize the file and record completion status where supported.
- `MergedEvents` A single chronological view of Standard MIDI File tracks.
- `TimedMessages` Messages and diagnostics with timing resolved against a common clock.
- `merged` Select stable tick and track order before reading. Merging needs a seekable source and buffers one event per track.

Use merged() to edit events at their original ticks. Use timed() for
playback. Both consume the reader, so choose the view before iteration.

- `timed` Resolve file timing without waiting in real time. SMF merging requires seeking. Clip configuration is included only on request.

```python
import middy as md

header = md.smf.Header(format=0, tracks=1, division=480)
events = [
    md.smf.Event(track=0, tick=0, record=md.NoteOn('C4', channel=1)),
    md.smf.Event(track=0, tick=480, record=md.NoteOff('C4', channel=1)),
    md.smf.Event(track=0, tick=480, record=md.smf.Meta(kind=47, data=b'')),
]
md.write([header, *events], 'song.mid')
with md.Reader('song.mid') as reader, md.testing.Output() as output:
    report = output.send(reader.timed(stream='song'))
    assert report.sent_events == 2
```

- `header` Standard MIDI File header when the source has one.

## Rust API

- `WriteItem` One item accepted by [write()]. You can supply any type that implements [WriteRecord], or an `io::Result` containing one. This lets you pass a [Reader] directly to the function. If reading fails, writing stops and the destination stays unchanged.
- `WriteItem.write_item` Write the record to the supplied writer or propagate the item's error.
- `DEFAULT_PAYLOAD_LIMIT` Default maximum payload size in bytes.
- `Archive` A middy archive record.
- `Header` A Standard MIDI File header.
- `Event` An event with a track and tick position.
- `Clip` One entry from a MIDI Clip file.
- `transpose` Shift note addresses in SMF and archive events. Return None for out-of-range notes by default. Use transpose_with to choose another overflow policy.
- `create` Open a destination for incremental writing.
- `validate_writer` Check the file extension and size limits without opening a file. Supply the extension without a leading dot. Accepted extensions are mid, midi, clip, midi2, syx and middy, in any ASCII case. Both limits must be positive. The payload must allow at least 6 bytes for a Standard MIDI File header or 15 bytes for an archive trailer. Returns the checked limits.
- `finish_with` Finalize a recovered prefix with a completion flag and the reader's terminal error.
- `write_to` Write a record to the supplied writer.

## Python arguments

- `argument.track_limit` Maximum number of tracks to merge.
- `argument.buffer_limit` Maximum memory for merging, in bytes or as a size expression.
- `argument.format` File extension without the dot. Defaults to middy for streams and is inferred from paths.

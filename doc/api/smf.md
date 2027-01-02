# smf

Read and write Standard MIDI Files. Preserve track numbers and absolute
ticks when editing events. Use Timeline to convert ticks to elapsed time.

- `Header` File format, number of tracks and exact 16-bit timing division.
- `Meta` A meta event with its type byte and payload.
- `SysExFragment` One file fragment of a System Exclusive or escape event.
- `UnknownChunk` Unrecognized chunk retained with its original identifier and payload.
- `Event` A record located at a tick on a particular track.

```python
import middy as md

event = md.smf.Event(track=0, tick=480, record=md.NoteOn('G3', channel=1))
higher = event.transpose(12)
assert higher.record.note == md.notes.G4 and higher.tick == 480
```

- `Reader` Iterate over file events in track order.
- `Writer` Write track events using a supplied header.
- `ExportReport` Conversion outcome, tick rounding error and resulting file events.
- `export_event` Convert a timestamped message to file events relative to an origin. Allow loss explicitly for inexact conversion.
- `Timeline` Resolve ticks against the division and tempo changes of a sequence.
- `validate_meta` Check a meta event's type and payload, reporting errors at the supplied offset.

```python
import middy as md

md.smf.validate_meta(81, bytes.fromhex('07 A1 20'))
```

An invalid payload raises an error. When validating a file, supply the
offset so the diagnostic identifies the offending bytes.

- `division` Raw timing field encoding ticks per quarter note or SMPTE timing.
- `events` File events produced by the conversion.
- `extra` Additional bytes preserved after the standard header fields.
- `feed` Process one event in timeline order and return any resulting input items.
- `format` Standard MIDI File format number, 0, 1 or 2.
- `header` Header read from the beginning of the file.
- `id` Four-byte chunk identifier.
- `kind` Meta event type byte.
- `record` Message or file-specific data stored at this position.
- `rounding_error_ticks` Exact error from rounding to a whole file tick.
- `status` Status byte identifying a SysEx start or escape fragment.
- `ExportReport.status` Translation outcome, including any precision loss.
- `tick` Absolute tick within the track.
- `track` Zero-based track number.
- `tracks` Track count declared by the header.
- `transpose` Shift note addresses while preserving the tick and track. Return None for out-of-range notes by default.
- `write` Append an event to its track in tick order.
- `Timeline.finish` Complete the timeline and return any remaining input items.

## Rust API

- `Header.new` Check the format, track count and division and retain additional header bytes.
- `Record` Message or file-specific content carried by an event.
- `SysEx` System Exclusive or escape fragment with its original status byte.
- `Chunk` Unrecognized chunk with its original identifier.
- `Timeline.new` Build a time converter for the supplied header and sequence.

## Python arguments

- `argument.bpm` Quarter notes per minute. Python also accepts a tempo expression such as '120 bpm'. The period must be an exact whole number of microseconds.
- `argument.mapping` Convert the event timestamp to the clock used by the origin.
- `argument.offset` Byte offset to include in a validation error.
- `argument.header` File header that defines track count and timing.

# smf

Read and write Standard MIDI Files. Preserve track numbers and absolute
ticks when editing events. Use Timeline to convert ticks to elapsed time.

- `Header` File format, number of tracks and exact 16-bit timing division.
- `Meta` A meta event with its type byte and payload.
- `SysExFragment` One file fragment of a System Exclusive or escape event.
- `UnknownChunk` Unrecognized chunk retained with its original identifier and payload.
- `Event` A record located at a tick on a particular track.
- `Reader` Iterate over file events in track order.
- `Writer` Write track events using a supplied header.
- `ExportReport` Conversion outcome, tick rounding error and resulting file events.
- `export_event` Convert a timestamped message to file events relative to an origin. Allow loss explicitly for inexact conversion.
- `Timeline` Resolve ticks against the division and tempo changes of a sequence.
- `validate_meta` Check a meta event's type and payload, reporting errors at the supplied offset.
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
- `transpose` Shift note addresses while preserving the tick and track. Reject pitches outside MIDI numbers 0 through 127.
- `write` Append an event to its track in tick order.
- `Timeline.finish` Complete the timeline and return any remaining input items.

## Rust API

- `Header.new` Check the format, track count and division and retain additional header bytes.
- `Record` Message or file-specific content carried by an event.
- `SysEx` System Exclusive or escape fragment with its original status byte.
- `Chunk` Unrecognized chunk with its original identifier.
- `Timeline.new` Build a time converter for the supplied header and sequence.
- `vlq` Encode a file value as a variable-length quantity.

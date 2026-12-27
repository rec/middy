# files

Detect input formats from file contents and select output formats from
filenames. SYX output keeps SysEx messages, discards timing and other
traffic and rejects recorded gaps and discontinuities.
Use .mid or .midi for Standard MIDI Files, .clip or .midi2 for clips,
.syx for SysEx and .middy for archives.

## Reader

Choose ordinary, merged or timed iteration before reading.

<!-- python -->
In Python, all views share one cursor. Closing the reader invalidates its
views and leaves borrowed streams open.

<!-- rust -->
In Rust, calling `merged` or `timed` consumes the reader and returns the
selected iterator.

## Writer

Write records incrementally. Overwriting an existing path replaces it
immediately. Use the module's write function to defer replacement until
the whole file has been written successfully.
Call finish to validate completion and report final write errors.

## File operations

- `write` Write records to a path. Overwrite replaces it after successful completion. A SYX backup needs at least one SysEx message.
- `Writer.write` Append one record in the selected output format.
- `Writer.finish` Finalize the file and record completion status where supported.
- `MergedEvents` A single chronological view of Standard MIDI File tracks.
- `TimedMessages` Messages and diagnostics with timing resolved against a common clock.
- `merged` Select stable tick and track order before reading. Merging needs a seekable source and buffers one event per track.
- `timed` Resolve file timing without waiting in real time. SMF merging requires seeking. Clip configuration is included only on request.
- `header` Standard MIDI File header when the source has one.

## Rust API

- `DEFAULT_PAYLOAD_LIMIT` Default maximum payload size in bytes.
- `Archive` A middy archive record.
- `Header` A Standard MIDI File header.
- `Event` An event with a track and tick position.
- `Clip` One entry from a MIDI Clip file.
- `transpose` Shift note addresses in SMF and archive events. Reject pitches outside MIDI numbers 0 through 127.
- `create` Open a destination for incremental writing.
- `finish_with_status` Finalize a recovered prefix with a completion flag and the reader's terminal error.
- `write_to` Write a record to the supplied writer.

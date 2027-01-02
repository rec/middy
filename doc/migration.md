# Update a project from v0.4.0 to v0.5.0

The v0.4.0 release contained the Python package at 0.4.0 and the Rust
toolkit at 0.2.0. Both are now at 0.5.0. These are the main changes for existing applications.

## Imports and configuration

Common messages, `Input`, `Output`, `Reader`, `Writer` and `write` remain at
the package or crate root. Import specialist types from their modules, for
example `md.routing.Router` and `middy::routing::Router`. Find playback plans
in `events`, recorders in `archive` and transport exceptions in Python's
`midi` module.

| Previous spelling | Current spelling |
| --- | --- |
| `codecs` | `midi1` |
| `universe` | `state` |
| `file_io` | `files` |
| `Encoding.Bytes` | `Encoding.Midi1Bytes` in Python, `Encoding::Midi1Bytes` in Rust |
| Python `run_in_subprocess` | `subprocess` |
| Python `last_message_time` | `last_packet_time` |
| Python `start()` and `stop()` on inputs | `start_recording()` and `stop_recording()` |

Install `middy[ufor]` for [uFor conversions](tuning.md) and import tuning
sources from `ufor.tuning`. Reading and writing MIDI tuning messages works
with the base package.

## Pitches and transposition

Use `TimedNote` for a performed note with a duration. `Note` now represents
a pitch. Messages and observations expose pitches as `Note` values. Use
`note.number` in Python or `note.number()` in Rust when you need an integer.
CLI JSON continues to use MIDI numbers.

Transposition preserves the pitch's middle C convention. Outside MIDI
numbers 0 through 127, `transpose` now returns `None` in both languages.
Pass the result directly to `send` to skip those notes.

To keep range errors, use `message.transpose(12, overflow='fail')` in Python
or `message.transpose_with(12, NoteOverflow::Fail)?` in Rust. Python's
`NoteRangeError` inherits from both `MidiError` and `ValueError`.
Use `fold` to shift by whole octaves until the note fits or `clip` to use
the nearest endpoint.

## Connections and playback

Use `open()` for the configured destination and `connect(port)` for one
discovered port. Ordinary input iteration yields messages and surfaces
terminal failures. Use `items()` to retain diagnostics too. Callbacks take
one item. Check the input's `failure` for terminal errors.

Test inputs now accept the same timeout arguments as live inputs. Replace
Rust `test_input.receive(None)?` with `test_input.receive(None, None)?`.
The first argument is the timeout and the second is the cancellation token.
Test inputs always poll immediately. Live inputs validate timeouts before
opening a port.

Numeric playback durations and offsets are always in seconds. Use explicit
beats for tempo-dependent values. A tempo change takes effect on the next send.

Wrap a standalone delay in `Rest`, for example `md.Rest("100 ms")`.
Handle `PlaybackError` on send failure and check `report.sent_events`
before deciding what to do. In Python the underlying exception is
`error.__cause__`. In Rust use `error.cause` and pass per-send options to
`send_with`. Cancellation returns a report with `cancelled` set.

## Files and recording

In Rust, pass `None` to `start_recording` for memory or
`Some(Path::new("take.middy"))` for a file. You can now implement
[`drivers::Receiver`, `StreamReceiver` and `Sender`](testing.md#rust) for
your own transports. A tuning query checks the receiver's stream before
sending. Use the same stream name or a slash-delimited parent or child.

Leave `best_effort`, `descriptor_limit` and `overwrite` at their defaults for memory
recordings. Nondefault values now raise an error.

`record()` returns an iterable `Recording`. Check its `report`.
Remove the `recover` argument from archive readers and replace
`reader.problem` with `reader.failure`. Iteration
over an incomplete capture or a damaged archive yields
the retained prefix and then reports the error. To salvage data, finish
the destination archive explicitly as incomplete. See the
[recording guide](archive-format.md) and [recovery example](archive-format.md#recover-a-damaged-recording).

Use `clip::Entry::new` and the `tick()`, `in_sequence()` and `message()`
accessors in Rust. Finishing a writer successfully closes it.

For UMP SysEx assembly, replace `message_limit`, `total_limit` and
`max_streams` with `payload_limit`, `byte_limit` and `stream_limit`.
Packetization and CI browsing also use `payload_limit` for a single
payload. Identity and dump operations still use `message_limit` for counts.
In Python, pass observer items positionally or with `item=`.

See [testing without devices](testing.md) for the in-memory transports and
[the input guide](input.md) for live input ownership.

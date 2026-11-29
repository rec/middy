# middy

A Rust MIDI toolkit with matching Python bindings for macOS, Windows and Linux,
using vendored [libremidi](https://github.com/celtera/libremidi) for native transport.
Use `import middy as md` for common classes such as `md.Input`, `md.Output`,
`md.Note` and `md.NoteOn`. All public submodules are also available, for example
`md.tuning`, `md.ump` and `md.archive`. The explicit `middy.__all__` contains
classes and submodules; functions remain module-qualified. The Python convenience
API uses reccy for unit parsing; the Rust crate needs no Python interpreter.

The common root names are the original class objects. `Reader` and `Writer` refer
to the archive format, `Decoder` to the MIDI 1 byte codec, `Route` to routing, and
`ParameterStep` to the compound MIDI command. Specialist names such as `Tracker`,
`Session` and `Report` stay in their submodules. Importing the package does not
load the optional CLI implementation. The root also exposes `Tuning`, `Computed`,
`RatioTable`, `IntervalPattern` and `FrequencyTable` from its uFor dependency.

The domain workflows are grouped under `md.tuning`, `md.ci` and `md.sysex`:
`tuning.query` runs a tuning query, `ci.browse` runs a management scan, and
`sysex.dump_sysex` captures instrument dumps. `events.with_gap` inserts explicit waits
into any item sequence. Use ordinary `Input.record()` and `Output.send()` to
record and replay SysEx with timing.

`sysex.dump_sysex(receiver, output)` detects a supported model with an identity request,
then requests and captures opaque dump replies. Set `model` explicitly to skip
detection. Omit `output` and supply `model` to capture a dump started on the instrument.
`result.messages` can be saved with `file_io.Writer("backup.syx")`; check `result.status` and
`result.complete` for completion evidence. See [model coverage and manual
instructions](doc/sysex-dumps.md). Connections remain open; no device settings
or payload contents are changed.

The toolkit is under development. Raw MIDI 1.0 bytes and native UMP transport
are implemented but native platform qualification remains incomplete. Immutable
MIDI 1.0 messages and a bounded incremental byte
codec, fine controls, RPN/NRPN commands and MIDI Tuning Standard values/codecs
are available, along with GM sound maps and selected profile codecs/helpers.
UMP/MIDI 2.0 values, codecs and explicit translation are available. Streaming
SMF/SYX/MIDI Clip files, exact event archives, typed I/O, bounded recording and
explicit clock-aware playback are implemented. Remaining qualification work is
tracked in [remaining qualification](plan/qualification.md).
`out.send(...)` accepts message objects, compound control/bank/MPE
commands and encoded bytes or UMP packets. Encoding and expansion are handled
internally; protocol conversion remains explicit.

```python
import middy as md

md.Output().send(md.Note("500 ms", 60))
```

`Note(duration, note, velocity=90, channel=None)` plays an attack and release;
`Rest(duration)` advances time without sending. With `bpm`, numeric durations
are quarter-note beats; without it they are seconds. Explicit time units such
as `Note("500 ms", 60)` retain their meaning at every tempo. Explicit beats need
`bpm`. Scheduling and clocks are automatic, without explicit clocks or sleeps.

Output() preserves message channels and supplies channel 1 when unassigned.
An explicit Output(channel=N) overrides MIDI 1 message and note channels.
`Output(port="FLOW 8")` sends to all matching outputs; `port` also accepts a
collection such as `["Synth *", "Pad[12]"]`. Rust accepts the same selectors via
`with_port`. Matching is the union of case-sensitive name substrings and shell
patterns, with overlapping matches opened once. Omitting `port` selects the first
output. Clients sharing a backend, direction and worker configuration share a polling
thread. Other catalogs poll independently. The default interval is 100 ms. `set_scan_interval` changes the process-wide interval for
existing and future clients: Python accepts seconds or a unit string such as
`md.set_scan_interval("250 ms")`; Rust uses
`middy::set_scan_interval(Duration::from_millis(250))?`. The interval must be
positive. Each active backend/direction/worker configuration is enumerated once
per cycle. `scan_status()` returns one snapshot per active catalog with its backend,
direction, worker configuration, age since last success (seconds in Python), and
latest error. A successful scan clears the error. Outputs use the cached topology when
sending; new devices receive subsequent messages without replay. `connect(snapshot)`
selects one discovered device. For example, the selector `Keys[1]` matches both
`Keys[1]` and `Keys1`. To record or send to just the endpoint you inspected,
pass its snapshot to `client.connect(ports[index])` in Python or
`client.connect(&ports[index])?` in Rust. If matching endpoints share both a name and a backend ID, the follower
reports an ambiguous port. Direct snapshot connections still select one endpoint.
Empty or currently unmatched selections can
open, but sending with no matching outputs raises an error.
Raw `NoteOn` values can still overlap, with
explicit delays and releases. Delays use the same tempo rule as notes and rests.
MIDI 1 output tracks up to 4,096 outstanding attacks per destination. At capacity,
further attacks fail before transmission. Releases free capacity.
Explicit close releases outstanding notes and resets changed pitch bend,
CC1/64/66/67, and channel/polyphonic pressure. It leaves volume, pan, expression,
programs and tuning alone. UMP retains explicit addressing and does not support
full-note values or automatic cleanup.

One-shot `write(records, path)` stages its output beside the destination.
The default exclusive publication requires filesystem hard-link support. A
competing creator keeps its file. With overwrite enabled, publication uses a rename.
For MIDI Clip round trips, pass ordinary reader entries, including delta clocks
and framing, to a `.clip` or `.midi2` writer. The timed reader view is for playback.

Memory recording counts clock and stream declarations toward its record and
encoded payload byte budgets. `start()` defaults to 128 records and 8 MiB.
The duration-based `record()` shortcut allows 65,536 records and 8 MiB.
On exhaustion a stopped recording retains its accepted prefix and reports
failure. An attached memory capture appends one terminal discontinuity so the
failure travels with the records. `take_records()` transfers the prefix once.

Broadcast cleanup tracks each destination separately. A send stops at its first
failure and reports `BroadcastSendError` with `completed_ports`, `failed_port`,
`total_ports` and the underlying exception in `__cause__`. Rust exposes the same
fields in `midi::BroadcastSendError`, through `midi::Error::BroadcastSend` (possibly
wrapped in `Error::Shared`). Compound failures retain their per-message progress
in the cause. Playback event counts count each fully delivered logical event
once. Close attempts cleanup and closure for every destination even after failure.

## Files, typed I/O and exact time

Rust users can start with the [practical Rust examples](doc/rust-examples.md).
The Rust crate also exposes common types at its root: `middy::{Input, Output,
Note, Rest, Beats, Reader}`. The canonical submodule paths remain available.
Use `Duration` for elapsed time and `Beats` with output tempo for music.
For a function body returning `Result<(), Box<dyn std::error::Error>>`:

```rust
use middy::{Note, Output};
use std::time::Duration;

Output::new().send(Note::new(Duration::from_millis(500), 60)?)?;
```

`Input::new()` iterates messages; `Output::send` accepts individual values,
heterogeneous sequences and timestamped recordings. `Input::record(Duration)` returns
a capture accepted directly by `Output::send`; `Reader::open(path)` reads the
same archive records. Connections close on drop, with checked explicit `close()`
available for cleanup errors. The `transport` module retains advanced native I/O.

```python
from middy import archive, events, messages, smf

clock = events.Clock(identity="score", tick_numerator=1, tick_denominator=480)
note = (messages.NoteOn(channel=1, note=60, velocity=100)).replace(stream="piano", timestamp=events.Timestamp(ticks=480, clock=clock))
writer = archive.Writer("take.middy")
writer.write(clock)
writer.write(archive.Stream(id="piano", label="Piano", clock_identity=clock.identity))
writer.write(note)
writer.finish()
reader = archive.Reader("take.middy")
records = list(reader)  # Completion and every record CRC are checked.
assert reader.complete
reader.close()

score = file_io.Reader("song.mid")
timed = score.timed(stream="score")
origin = timed.origin  # Explicit zero preserves any leading silence.
# With an opened Output:
# output.send(timed, origin=origin)
score.close()
```

SMF supports types 0/1/2, PPQN and SMPTE timing. `smf.Reader` retains metadata,
unknown chunks and F0/F7 file records. `Reader.merged()` merges tracks with a
bounded lookahead and deterministic tick/track order; Type 2 requires an explicit
`sequence`. `Reader.timed()` is an SMF/Clip performance view with exact tempo conversion,
not a metadata-preserving replacement for `Reader`. `smf.export_event` reports
unsupported content and quantization; loss and UMP group routing require explicit
decisions. `sysex` handles concatenated SysEx dumps; `clip` handles MIDI Clip 1.0.
File writers require `finish()`. Readers have `close()`; borrowed streams remain
open. No codec starts MIDI workers. See [Python examples](doc/examples.md).

Choose ordinary iteration, `merged()` or `timed()` before iteration starts.
Python views share the owning Reader; closing it invalidates its views. Rust
methods consume Reader and transfer the stream to the returned iterator. Merged
SMF input must be seekable. Ordinary Clip input yields `clip.Entry` values.

The [archive v2 layout](doc/archive-format.md) documents exact
clock/record encoding and verified-prefix recovery. Unknown content requires
explicit preservation; known Event headers are validated even for future message
representations. Format freeze and future compatibility guarantees remain owner
decisions.

`midi.Input()` decodes received packets into events; `midi.Input(raw=True)`
returns unchanged transport packets. `midi.Output` owns discovery and one connection, supporting `out.send(...)` for messages, compound operations and
encoded bytes/UMP packets and timestamped sources. All use the same
native transport. Discovered port names are decoded as UTF-8, replacing invalid
byte sequences with U+FFFD (`�`) in both APIs. Valid Unicode is preserved without
normalization. Names need not be unique, including after replacement; discovery
snapshots retain distinct native port handles independently of their names.
Inputs and outputs default to in-process
transport, with `run_in_subprocess=True` available. Inputs
provide either a callback or `receive(timeout=..., cancel=...)`, returning an
immutable `messages.Message` or `events.StreamDiagnostic`. Messages carry optional
`timestamp`, `stream`, `span` and `port` fields directly. `replace()` and `transpose()`
preserve this metadata; equality and hashing compare MIDI content only.
Clocks share their immutable source/timing descriptions. Optional message
metadata is stored out of line and shared by clones; replacing metadata changes
only the new message. Plain Python messages retain no metadata allocation.
Rust `Metadata.stream` uses `Option<Arc<str>>`; `Message::stream()` still returns
`Option<&str>`, and `with_stream` continues accepting strings.
By default, `Input()` listens to all visible inputs of the selected backend and
encoding, checking every 100 ms by default for newly connected or removed ports. It opens
even with no devices present. A port pattern follows all matching inputs;
an explicit discovery snapshot selects one device. Each connection has its own
decoder, stream and clock.
`Input(port=["Keyboard *", "Pad[12]"])` follows the union of matching names,
including future connections. Rust uses `.with_port(["Keyboard *", "Pad[12]"])?`.
Entries use the same case-sensitive substring/shell matching as a single selector;
overlaps open each port once. An empty collection selects none; omission selects all.
`Message.port` is an optional `PortInfo` description: name, backend, backend ID
and connection identity. Names and backend IDs need not be unique; the identity
distinguishes connections and changes on reconnection. Rust exposes the same
description through `Message::port()`. Port descriptions are shared between
messages and retained in `.middy` recordings.
Input channel selection is exact: `Input(channel=1)` excludes messages without a
channel. Use `Input(channel=(1, None))` to include them, `(None,)` for channel-less
messages only, or an empty collection for no messages. Omission or `channel=None`
means no filter. Selection applies to iteration, receive, callbacks and recordings;
diagnostics are not channel-filtered. Rust uses `with_channel(1)` or
`with_channels([Some(1), None])` for the corresponding selections.
Optional `ControlInterpreter`,
`VelocityInterpreter`, `Tracker`, tuning `Decoder` and the timecode/UMP `Assembler` classes
views live in their respective controls/MPE/tuning/timecode/UMP modules. Views
are source-scoped; UMP-to-MIDI-1 interpretation requires an explicit group.

`Input.dropped_packets` exposes the observed raw receive-drop
count, including updates during silence. Poll it alongside `failure` when loss
must stop a live session: typed queue overflow is reported through `failure`.
Isolated updates are asynchronous, so neither property proves loss-free delivery
or device health.

`input_connection.start(path)` attaches a bounded background recorder;
`stop()` returns a report whose `complete`, `gap_records` and `failure`
fields must be checked. By default any observed input loss or write/admission
failure makes recording incomplete. `best_effort=True` permits explicit gap
records, not silent loss. Capture defaults to 128 in-flight records and 8 MiB of
payload. General file records default to a configurable 1 MiB payload limit.
Rust exposes the same attachment through Input::start(Some(path), options)
and stop(timeout). Recording runs without receive calls and can accompany
callbacks. A stop timeout retains the stopping recorder for a later retry, including
after input close; recording_report retains the last finalized report.

Omit the destination (`start()` in Python,
`start(None::<&Path>, options)` in Rust) to retain records in memory.
`Recorder.stop()` still returns a report; `Recorder.records` (Rust: `records()`)
provides the captured records after stopping, or `None` for active/file recorders.
Memory retention grows without a size bound; file writer queue limits do not
apply. Memory recording retains gaps and discontinuities, continues capturing,
and reports these diagnostics as incomplete. File recording keeps the failure
policy described above. Memory recording includes buffered input events present
when it starts, without consuming them from the independent receive queue.

`Input.record(duration)` uses this same attached memory recorder, closes the input
and finalizes accepted events before returning the records. Save them separately
with `write(records, "rec.middy", overwrite=False)`. The filename selects the
format. With overwrite enabled, the completed file replaces the destination
after a successful write. A SYX backup must select at least one SysEx message.
Rust uses
`write(recording, "rec.middy", false)` for the same operation.

Review recordings and diagnostic artifacts before sharing them. A `.middy`
archive can contain device names, connection and backend identifiers, and
performance timings. SysEx payloads can contain instrument settings and other
manufacturer-specific data. Use a short synthetic capture when filing a public
bug report. Share a restorable hardware dump privately when its original bytes
are needed for diagnosis.

For explicit control without closing the input:

```python
with Input() as receiver:
    recorder = receiver.start()
    # Other application work can run while recording continues.
    report = receiver.stop()
    records = recorder.records
```

```rust,no_run
let mut receiver = middy::midi::Input::new();
let recorder = receiver.start(None::<&std::path::Path>, &Default::default())?;
// Other application work can run while recording continues.
let report = receiver.stop(std::time::Duration::from_secs(5))?;
let records = recorder.records();
```

Direct receive returns None only on timeout. Normal closure and cancellation
are distinct errors; cancellation leaves queued input and the connection usable.

`output.send(source, origin=..., mappings=..., cancel=...)` runs on the caller's
thread. Individual messages send immediately; notes/rests supply durations and
timestamped sources preserve relative timing. A source cannot mix timed and
untimed values. Unrelated clocks require explicit mappings. Every call returns
a report, with optional lateness metrics, and stops on failure without retry. Cancellation sends
no immediate NoteOff/reset. Closing the MIDI 1 connection releases tracked notes
and resets selected changed controls. Archive records are checked while
streaming: reading and verifying an entire capture before playback is necessary
if no output may precede discovering a damaged or incomplete trailer. CRCs detect
accidental corruption and do not authenticate a file.

Pass `metrics=True` to `start` or `archive.Recorder` for live/final
`.pressure` reports: admitted records, capacity rejections and peak reserved
records/payload bytes, including in-flight writes. Pass it to `output.send` for
`.lateness`, a bounded histogram with exact count/minimum/maximum/sum covering
successful handoffs. Defaults leave these fields `None`. These observations do
not establish device acceptance or physical latency.

`middy monitor --metrics` adds host delivery rate and interval statistics to its
final summary, before display filters. `middy.metrics` also exposes reusable
Rust-backed `Histogram` and caller-timed `Delivery` accumulators, with independent
frozen snapshots and no native client initialization. See
[metrics API](middy/metrics.pyi) for accumulator and snapshot fields.

## Passive SysEx capture

To receive a dump initiated on an instrument, use the optional CLI:

```bash
middy sysex-receive backup.syx --port "Synth MIDI Out" --duration 30.0
```

This records MIDI 1 for the requested duration, closes the input, then exports
its SysEx messages to a new file. It refuses overwrite and writes nothing after
recording loss, decoding failure, or an empty SysEx result. Finishing the duration
does not establish instrument-specific dump completeness. Final disk errors can
leave a partial file. Library users use `Input.record()` and `file_io.Writer()`.
See [capture examples](doc/examples.md#8-back-up-and-restore-sysex).

## Offline uFor tuning

Python 3.13 users with `middy[cli]` can run `middy ufor-export` on Tuning JSON or Scala `.scl`. Scala requires explicit
root note/frequency. Export creates an ordinary or banked bulk `.syx` file without
overwriting; sending remains a separate `transfer-send` action. See the
[tuning example](doc/examples.md#9-export-a-just-intonation-tuning).

## Request an MTS tuning dump

```bash
middy tuning-preview --device-id 1 --program 2 --timeout 3.0
middy tuning-query tuning.syx --input-port "Synth Out" --output-port "Synth In" --device-id 1 --program 2 --timeout 3.0
```

Add `--bank` for a banked request. Preview opens no ports; query sends one MIDI 1
dump request and saves only a matched reply, after closing both connections.
Existing files are preserved. Raw checksum bytes remain unchanged; a legacy
checksum mismatch is saved with a flag and exit status 1. Other failures do not
retry. Library users can drive `tuning.Query` with `tuning.query`. See
[tuning API](middy/tuning.pyi).

## File inspection and capture validation

```python
from middy import inspection

report = inspection.inspect_file("take.middy", format="archive")
print(report.complete, report.problem)
print(report.message_counts)
print(report.gap_records, report.lost_events, report.discontinuities)
for source in report.streams:
    print(source.id, source.label, source.clock_identity)
```

Choose `format="archive"`, `"smf"`, `"syx"` or `"clip"` explicitly. Paths and
binary streams are accepted; borrowed streams stay open and are read from their
current position. Inspection starts no MIDI workers and sends nothing. Rust
applications use `middy::inspection::inspect` with the corresponding `Format`.

The frozen report counts successfully decoded records and messages without
retaining the event payloads. It retains archive clock/stream descriptors and,
for SMF, the header and per-track record counts. Collection properties return
copies. Malformed input, CRC failure, missing completion and configured payload
limits stop inspection at the verified prefix, with `complete=False` and the
reader's location/reason in `problem`. File access and read failures raise
`OSError`. Unknown archive/UMP content is rejected unless
`preserve_unknown=True`; preserved unknown/rejected UMP layouts and unknown
archive records are counted as opaque. SMF unknown chunks are always counted as
opaque, following that reader's preservation policy.

`complete` means the entire file passed the selected reader's completion checks.
A structurally complete capture may still have gaps or discontinuities. Inspect
those counts separately. UMP counts include individual clock/configuration
packets, and SMF SysEx fragments remain fragments, without implicit assembly.
`untimed_events` counts archive events with no timestamp, all SYX messages and
Clip packets before a known file tick; SMF events always have file ticks.
File ticks are not host timestamps, and clock descriptors do not synchronize
independent sources. This report does not certify device capabilities or safe
playback. Existing readers remain the way to inspect individual raw records.

Working storage follows the existing readers' payload/descriptor limits plus
bounded timing detail (`detail_limit=128` by default). `source_counts` counts
archive events per stream, SMF records per `track:N`, Clip packets and SYX dumps.
`timing_segments` retain exact first/last/minimum/maximum ticks, missing times
and regressions. Archive clocks remain independent; SMF/Clip ticks are file
units. Gaps, discontinuities and clock changes start new source-local segments.
`timestamp_regressions` remains a diagnostic and does not change `complete`.
Omitted segment/diagnostic totals make exhausted detail limits visible.

Other working storage follows the existing readers' payload/descriptor limits plus
fixed message-family counts and one counter per declared SMF track. It does not
grow with event count. Inspection reads to EOF without a CPU/time deadline or
filesystem cancellation guarantee. No file conversion or rewriting is performed.

`inspection.compare_files(left, right, format=...)` compares decoded records in
the same format, preserving metadata, configuration, source order and opaque
content. It is not a byte-for-byte comparison of running-status encoding.
Archives use explicit left-to-right `source_map` and `clock_map` dictionaries;
unmapped identities must match exactly. Clock units and other descriptors still
must match. An identity mapping declares a comparison role, not synchronization.

Timestamps are exact by default. `tick_tolerance=N` permits a nonnegative
difference in the unchanged clock/file tick unit; alternatively
`ignore_timestamps=True` ignores timestamp values and presence. These choices
cannot be combined. Span packet indexes and all non-timing content remain
significant. Clip DCS values are compared through cumulative ticks under those
timing policies; DCTPQ/configuration remain exact. No automatic time alignment,
protocol conversion, stream merging or matching past insertions/deletions occurs.

The comparison report contains equality, both completion/problem states, record
counts, total differences and at most `detail_limit` indexed examples. None as
an example's record index identifies an SMF header difference. Both files are
read through completion checks; identical invalid prefixes are never equal.
Examples contain reasons/indexes rather than copies of potentially large payloads.
Equal files can both contain capture loss; use `validate` to check capture quality.
Missing/inaccessible files and read failures raise errors. Comparison does not
retain the full files or change either source.

### Optional command-line tools

Install `middy[cli]` (in this checkout: `uv sync --extra cli`). The extra adds
Tyro; Pydantic is also used by the ordinary library's resource configuration.

```sh
middy inspect take.middy --format archive
middy validate take.middy --format archive --output json
middy compare before.middy after.middy --format archive --tick-tolerance 1000
```

`inspect` prints full summaries and timing detail; `validate` prints a compact
completeness/quality verdict. `compare` preserves the library's record semantics.
Archive identity mappings use `--source-map LEFT RIGHT` and `--clock-map LEFT RIGHT`
with additional key/value pairs as needed. All commands accept `--output json`.
Exit statuses are 0 for a clean/equal result, 1 for differences or reported
capture-quality problems, and 2 for malformed/incomplete data, access errors or
invalid arguments. Missing times alone are informational, since untimed captures
and SYX files are legitimate. Opaque content, gaps, discontinuities and timestamp
regressions are quality findings. No offline command opens a MIDI client.

### Passive live monitoring

```sh
middy monitor "Exact input port name" --protocol midi1 --duration 30
middy monitor "Exact UMP input name" --protocol ump --group 16 --channel 1 --output json
```

The name must match exactly one input in the selected backend's current discovery
snapshot; no first-port fallback or automatic reconnect is performed. Protocol
selection is required; `--backend` can select a compiled backend by its API name
(for example `CoreMidi` or `CoreMidiUmp`). Isolation remains enabled by default.
This command opens only input and sends no MIDI. Stop with Ctrl-C or `--duration`
in seconds. Input closes before the final summary, including on terminal failure.

`--types NoteOn ControlChange`, `--channel` and UMP-only `--group` filter display,
not the underlying source interpretation. Existing Rust control and velocity
views receive the full source; MIDI 1 interpretation inside UMP requires a selected
group. Other MIDI 2 values remain typed packet observations, without translation.
Loss/failure diagnostics bypass filters. Known loss resets interpretation and
source timing, then monitoring continues. Terminal typed-queue or worker failures
stop with status 2. A completed session with diagnostics/loss/regressions returns
1; a clean session returns 0. A live summary is not file-completion evidence.

Retained display history defaults to 128 entries and SysEx previews to 64 bytes
(`--history-limit`, `--preview-bytes`). The typed input retains its existing count,
payload and SysEx bounds (`--event-limit`, `--receive-byte-limit`, `--sysex-limit`).
Source timing examples use `--detail-limit`. The final summary includes bounded
history and all observed counters, including filtered events. Output is emitted
on the controlling thread, never in a native callback. Slow output can still
overload input; it is reported rather than silently treated as complete capture.

`transport_drop_total` is an asynchronous observation and can overlap
sequence-derived `lost_events`; they are not additive. Counter changes reset views
without adding the same loss again, including updates during silence and close.
The ongoing pure Rust `inspection::Observer` / Python `inspection.Observer` uses
the same timing/message aggregation as files and exposes immutable snapshots.
It is tied to one source and initial connection clock; create another observer
for another connection. Its snapshots never claim file completion. Device health,
driver-loss detection, physical latency and hardware interoperability remain
outside these observations.

## MIDI-CI management

`middy.ci` provides immutable MIDI-CI 1.2.1 Discovery/Reply, Endpoint Inquiry/Reply,
InvalidateMuid and ACK/NAK values, encoded with `codecs.encode`. Interpretation
is explicit through `ci.decode(SysEx)`; raw input still supplies primitive SysEx.
`ci.Session` is a caller-driven management state machine with explicit random
local MUIDs, routes, send-result reporting, integer-time deadlines and restart.
It sends nothing and starts no threads. Read [the CI API](middy/ci.pyi) before
wiring actions to transport, including provisional replies and send-result reporting.

Profiles and Property Exchange are deferred pending full specification access.
Sessions advertise zero optional-category bits. These codecs are not proof of
native UMP availability, peer responsiveness or successful device configuration.

## Messages and byte codecs

```python
from middy.codecs import Decoder, encode
from middy.messages import NoteOn

note = NoteOn(channel=1, note=60, velocity=100)
wire = encode(note)  # b'\x90\x3c\x64'
decoder = Decoder()
assert decoder.feed(wire[:2]) == []
assert decoder.feed(wire[2:]) == [note]
assert decoder.finish() == []
```

The pure codec supports MIDI 1.0 note, pressure, CC, program, signed pitch bend,
system common, real-time and SysEx messages. Values are immutable, positional,
hashable and support checked `replace`. Channels are 1–16, programs are 1–128,
CC identifiers are 0–127, and PitchBend.value is -8192–8191 with center zero.
Channel-mode messages remain primitive ControlChange values; zero-velocity
NoteOn is preserved.

`Decoder.feed()` returns messages and frozen diagnostics in completion/detection
order, handles running status and interleaved real-time bytes, and retains
partial messages between calls. Its configurable `sysex_limit` defaults to
1 MiB of payload. Oversized SysEx is discarded with one diagnostic; real-time
delivery and parsing subsequent messages continue. `finish()` reports truncated
input and clears state. `reset()` silently clears state after known loss.
As a conservative policy, SysEx ended by a new status instead of F7 is also
discarded with a diagnostic, even though MIDI permits implicit termination.
Use one decoder per source; diagnostic offsets count bytes actually fed.

These are live byte-stream rules, not Standard MIDI File or UMP parsing.
Encoding adds full status/framing bytes. No timestamps are invented or attached
to decoded values by the codec. Decoded Input attaches event timing; raw mode
preserves transport packets. Input snapshots and returned
lists have memory costs beyond the retained SysEx limit. Details and remaining
protocol boundaries are in [Python examples](doc/examples.md).

## MIDI Tuning Standard

```python
from middy import codecs, messages, tuning

conversion = tuning.Pitch.from_frequency(frequency_hz=441.123456)
change = tuning.SingleNoteChange(
    device_id=1,
    program=0,
    changes=[tuning.NoteTuning(note=69, pitch=conversion.pitch)],
)
wire = codecs.encode(change)
decoded = tuning.decode(messages.SysEx(data=wire[1:-1]))
assert decoded is not None
assert decoded.message == change
# Inspect conversion.error_cents before explicitly sending wire to an instrument.
```

The pure tuning module supports original/banked dump requests, key-based tables,
single-note changes and both scale/octave resolutions. Values and messages are
frozen, with exact integer protocol storage, explicit NoChange, checked
replacement and quantization error reports. Hz/cents inputs are rounded only to
the chosen encoding's resolution. Channels are 1–16; tuning banks/programs are
0–127. Every message requires a device ID; 127 explicitly requests broadcast.

The byte decoder keeps returning raw SysEx; `tuning.decode` performs explicit
interpretation. Original-bulk checksum mismatches are reported and accepted for
legacy interoperability; later formats require a correct checksum. `ReplyTracker`
offers caller-driven unicast correlation, deadlines and cancellation without
opening ports or sending requests. MTS has no transaction ID, so identical late
or unsolicited dumps cannot be distinguished. A successful send does not prove
an instrument accepted or applied the tuning. See the [tuning API](middy/tuning.pyi)
for constructors and request-tracking operations.

## Tuning definitions

`middy.Tuning`, `Computed`, `RatioTable`, `IntervalPattern` and `FrequencyTable`
are available with an ordinary install. `middy.tuning.convert(source, note)`
converts one note from a `Tuning` to a native `NoteTuning`. Missing source notes raise `KeyError`; invalid
frequencies and evaluation failures raise errors. Python's
`bulk_dump(source, notes=[...], device_id=..., name=..., program=0, bank=None)`
converts selected keys internally, preserving omitted keys and missing source
mappings with `NoChange`. This is an explicit Python-only uFor integration;
Rust's builder accepts `NoteTuning` values. Python's `note_changes()` still accepts
`NoteTuning` values, and `BulkDump(table=..., ...)` supports direct construction
without constructing a source tuning. These operations open no ports and send nothing. See the
[tuning example](doc/examples.md#9-export-a-just-intonation-tuning).
Python bulk dumps, `controls.tuning_program()` and `ufor-export` default to tuning
program 0. Rust callers pass the program explicitly.

middy supports Python 3.13 and newer. Ordinary installs
use reccy for unit-aware Python inputs and uFor for tuning definitions.

`Input`, `Output` and `discovery.Poller` are frozen Pydantic configuration models.
Their existing keyword constructors, units and lazy connection behavior remain.
Invalid settings raise `pydantic.ValidationError` (a `ValueError`), including
strict type failures that previously raised `TypeError`. `model_dump()` returns
configuration fields, excluding locks, native handles and processing state.
Instances compare by identity. Copying, deep copying, `model_copy()` and pickling
are rejected; construct a fresh instance from settings instead. Runtime state in
subclasses belongs in private attributes. Input iteration still yields messages.

### Units in Python inputs

You can use ordinary numbers or reccy/Pint expressions. You do not need to import
Pint or construct quantities. For example, `timeout="250 ms"`,
`gap="2 ms"`, `frequency_hz="0.44 kHz"` and `byte_limit="8 MiB"` normalize
to the same values as their numeric equivalents. Bare numbers retain the units
specified by each parameter. Returned values remain numbers.

`smf.export_event(..., tempo="120 bpm")` and
`ump.tempo(group=1, bpm=120)` accept beat rates
or beat periods such as `"500 ms / beat"`. Here a beat means a quarter note.
Numeric tempo arguments are BPM in both APIs. Transfer gaps and timeouts use
seconds; for example, `gap=0.1` and `gap="100 ms"` are equivalent.

Integer fields require exact conversions. A nonintegral nanosecond or byte
count is rejected rather than rounded. Beats, ticks and seconds are distinct;
middy does not infer a tempo or clock mapping to convert between them. Raw MIDI
values such as velocity and controller values retain their protocol ranges.

CLI quantity options accept the same expressions, quoted as one shell argument:
`--duration "1 min"`, `--gap "250 ms"`, `--byte-limit "8 MiB"`.
For the Pydantic command models, use `reccy.configuration.units.authored_dump()`
to preserve authored expressions, `runtime_dump()` for normalized numbers, and
`revalidation_dump()` when rebuilding a model without losing unit provenance.
Native messages, clocks and archive records retain their existing representations.

## General MIDI and profile helpers

```python
from middy import codecs, controls, gm, mpe

matches = gm.find_programs("acoustic grand piano")  # All GM1/GM2 matches.
entry = gm.gm2_program(bank_lsb=4, program=6)
assert entry is not None and entry.name == "EP Phase"
selection = gm.BankProgramSelect(
    channel=1, bank_msb=entry.bank_msb, bank_lsb=entry.bank_lsb, program=entry.program,
)
packets = [codecs.encode(p) for p in codecs.expand(selection)]
volume = controls.Controller.ChannelVolume.message(channel=1, value=100)
zone = mpe.ZoneConfiguration(manager_channel=1, members=7)
# An open MIDI 1.0 output can explicitly send selection or zone with out.send(...).
```

Rust owns the GM1 instrument/family and percussion maps, all 256 GM2 melodic
entries and nine drum-kit note maps. Python returns frozen entries or list
copies. Program numbers are 1–128, notes and bank bytes retain their wire
numbers, and GM1 percussion uses channel 10. GM1 defines no banks: its entries
expose program/name/family only. GM2 entries provide their standardized banks.
Unknown map addresses return None; the library does not emulate a device's
fallback sounds. Name lookup ignores case and surrounding whitespace, preserves
the published names and returns all matches without nickname/fuzzy aliases.

BankProgramSelect sends both bank halves before ProgramChange, with the same
serialization and partial-progress rules as other commands. It never changes
mode automatically. Gm1On/Gm2On/GmOff are explicit SysEx values; GM2 On resets
musical state and requires settling time (the standard specifies up to 100 ms).
The library inserts no sleeps. GM1 initialization varies by device. GM2 bank
selection can change a channel's melodic/rhythm role, including channel 10.

`middy.universal` provides identity request/reply, master volume and signed
master fine/coarse tuning. `middy.timecode` provides full-frame MTC values with
an explicit rate code and broadcast device ID 127, plus explicit quarter-frame
assembly and SMPTE position arithmetic. Their `decode(SysEx)` functions interpret
complete messages explicitly; the byte decoder continues to return raw SysEx.
Explicit MPE helpers configure one zone at a time and offer allocation and
overlap-aware tracking. Authored notes with per-note bends configure a lower zone
and its member pitch-bend ranges automatically for playback.
Reserve the manager and member channels for that send. Matching outputs use the
same set of destinations from the first MPE setup write until the send returns.
If playback stops early, middy attempts note releases, bend centers, and zone
disable on destinations where setup was attempted. Cleanup does not add to the
playback event count. A failed cleanup is reported alongside any original
failure. Authored MPE sends on UMP use MIDI 1 messages in group 1. The member
bend ranges stay at their configured values.
Named RPN helpers keep pitch-bend
cents, fine-tuning units and GM2 modulation-depth units distinct. Channel-mode
helpers construct ordinary CC values. All Notes Off can leave sustained sound;
it has a different purpose from All Sound Off.

Feed a relevant typed GM mode message to the control interpreter, or reset it
explicitly, to invalidate cached context. Constructing/sending a value has no
automatic connection to that pure interpreter. Bounded GM2 controller-destination,
key-based instrument-control and global effect-parameter SysEx codecs are available.
These codecs and maps do not imply a synthesizer, complete GM2 message coverage,
device support or live qualification. See [Python examples](doc/examples.md).

Slice 6.5 adds bounded GM2 routing/key/global-parameter SysEx, a pure MPE allocator
and overlap-aware tracker, one-shot high-resolution velocity interpretation, and
caller-driven quarter-frame time-code assembly. These operate without ports or
background clocks. See [the interpretation examples](doc/examples.md#interpret-controller-gestures) for explicit source/reset,
allocation, sustain, entry limits and sequence-lock behavior.


## Fine controls and parameters

```python
from middy.codecs import expand
from middy.controls import ControlInterpreter
from middy.messages import ParameterSet

command = ParameterSet(1234, 10000, channel=1, family="nrpn")
primitives = expand(command)
interpreter = ControlInterpreter()  # One per independent input source.
observations = [o for m in primitives for o in interpreter.feed(m)]
# An open MIDI 1.0 output can send the whole command:
# connection.send(command)
```

`ControlChange(..., resolution=14)` emits a coarse/fine CC pair; the MIDI 1
default is 7 bits, and MIDI 2 uses 32 bits. `ParameterSet` selects RPN by default,
or NRPN with `family="nrpn"`; resolution defaults to 14 and can be 7.
Increment/decrement commands represent one
directional operation, with no guessed amount or physical unit. Each parameter
command selects afresh and finishes with RPN-null, without reserving an NRPN
identifier. Use `out.send(...)` for messages, compound commands or encoded packets.
Use primitive `encode()` for byte encoding and `expand()` to inspect commands.
UMP outputs reject these MIDI 1.0 commands rather than translating silently.

`send` prevents interleaving on its connection. `CompoundSendError`
reports the known completed-message prefix and total count. A failed message
may already have effects; worker loss or timeout reports unknown progress
(`completed_messages=None`). It never retries or sends more cleanup after an
error, so selection release is not guaranteed after failure. Other applications
can still interleave traffic on the device.

The optional interpreter returns frozen, indexed observations and diagnostics
alongside your retained raw stream. It never fabricates a missing fine value or
an absolute value from a relative step. A new coarse CC forgets old fine state;
repeated fine updates can use that known coarse value. RPN/NRPN selector edits
retain the other half within the same family. Cached Data Entry is retained
when the complete selection is unchanged and cleared otherwise.
Switching families requires both selector halves afresh. Bank Select and Data
Entry are not presented as generic knobs. Reset after known loss/reconnect; SystemReset and
Reset All Controllers invalidate the applicable local state automatically.
Observations preserve available source and timing metadata. Plain messages need
no metadata. Source identity changes require reset; clock changes and reported
loss clear interpretation state. There are no timers, guessed device defaults
or source registry.
Rust exposes the same values and state machine; its common Message marker has
PrimitiveMessage and Command subtraits for encoding and expansion.

## UMP and MIDI 2.0

```python
from middy import messages, ump

note = messages.NoteOn(60, 50_000, channel=1, version=2)
words = ump.encode(note)  # Immutable tuple of 32-bit words.
assert ump.decode(words) == note
report = ump.to_midi1(note)
assert report.status == ump.TranslationStatus.Quantized
assert not report.converted  # Explicit allow_loss=True is needed for output.
```

This pure module includes groupless utility/stream packets, grouped MIDI 1.0,
all MIDI 2.0 channel-voice families, SysEx7/8 packetization and bounded assembly,
Mixed Data Set packets, Flex Data and endpoint/function-block message codecs.
Groups/channels use 1–16 and programs 1–128; native-width values remain integers.
The incremental Decoder reports malformed packets and recovers at their declared
word boundaries. Optional OpaquePacket preservation retains complete rejected or
unknown layouts without claiming semantic validity or safe device transmission.
Byte conversion requires an explicit byte order. JR ticks are not host nanoseconds.

Assembler defaults to 1 MiB per message, 8 MiB total retained payload and 64
active streams. It reports interruption, abort, overflow and truncation without
returning partial SysEx/text as complete. Flex and endpoint text also obey their
smaller protocol limits. Retain raw packets, use one engine per independent
source and reset after known loss. Text assembly validates UTF-8 and padding;
it does not interpret lyrics, dates or language tags. MDS packets are preserved;
dataset transfer/assembly is not provided.

Translation is explicit and stateless. It reports exact, quantized, unsupported,
profile-dependent and context-required cases. Bank/RPN/velocity-prefix input
sequences require source context and are not guessed. Returned primitive lists
are not atomic live sends; output requires an explicit send operation.
Declared Capabilities can reject incompatible protocol/stream use; None means
those declarations do not establish support. No capability discovery or profile
negotiation runs automatically. `Output.send()` takes `midi.UmpPacket`;
construct it explicitly from the encoded words. CoreMIDI UMP SysEx7 discovery/reply
has passed between test-owned virtual peers. Other native backends and physical
MIDI 2.0 device compatibility remain unqualified.

## Python transport

```python
from middy.midi import Output

output = Output()
ports = output.ports()
# Select an endpoint deliberately from this snapshot, for example ports[index].
# with output.connect(ports[index]) as connection:
#     connection.send(bytes([0x90, 60, 100]))
#     connection.send(bytes([0x80, 60, 0]))
```

`Input` and `Output` constructors validate settings without creating native clients
or isolated workers. Discovery, explicit connection or actual I/O initializes the
resource on first use. Empty or declaration-only playback opens no MIDI ports.
Initialization errors therefore occur at first use. Constructors accept
keyword-only settings. Defaults are
`protocol=Protocol.Midi1`, `backend=None`, and `timeout=5.0`. Inputs default to
`run_in_subprocess=False` and `raw=False`; outputs default to
`run_in_subprocess=False`, `channel=None`, `port=None`, and `bpm=None`.
Input additionally accepts `timestamps=TimestampMode.Absolute` and
`receive_byte_limit=8_388_608`. Choose `Protocol.Ump` explicitly for UMP, and
send an immutable `UmpPacket(words=[...])`. There is no automatic protocol
selection, conversion or backend fallback. `compiled_backends()` reports build
support, not service, driver or device health. An unavailable backend raises
`CapabilityError`.

`ports()` returns immutable `Port` snapshots with `name`, `backend`, and
`backend_id`. IDs can duplicate, be zero, or change. A snapshot belongs to one
client and discovery generation; refreshing discovery invalidates older
snapshots. `connect(port, callback)` on input or `connect(port)` on output uses
that selection without looking it up again by ID. Virtual endpoints use
`create_virtual(name, callback)` or `create_virtual(name)`. Native client and
real-connection names are not configurable through the pinned C API. CoreMIDI
virtual names still use the fork's existing ASCII input conversion.

Each input calls its handler serially across all selected sources. A slow handler
delays subsequent deliveries and close waits for it to return. Move lengthy work
out of the callback when timely delivery or shutdown matters.

Decoded callbacks accept a `Message` or `StreamDiagnostic`. With `raw=True`,
callbacks accept one immutable `ReceivedPacket` from `middy.events`.
Its `packet` is owned `bytes` or an immutable `UmpPacket` whose `words` are a
tuple of unsigned 32-bit integers. Its `timestamp_ns` is an exact signed integer
or `None` when capture is disabled. Zero is a valid captured timestamp. `clock`
records backend, mode, unique connection identity and the exact tick unit
1/1,000,000,000 seconds; resolution is unknown. Reopening and distinct isolated
children use distinct clock identities. Backend Absolute timestamps may have a
host-clock fallback, are not UTC and are not assumed comparable across clocks.
Nanosecond storage does not promise nanosecond accuracy.

In raw mode, received packets are transport chunks, including partial SysEx or
multiple UMPs. Raw mode does not assemble messages or apply `Ignore` filters.
Use `Input()` for decoded events or `Input(raw=True)` for unchanged transport
packets. Both modes support callbacks or bounded `receive()` queues.
`Output.send()` accepts unsigned-byte buffers,
including bytearray and memoryview, or `UmpPacket`; mutable and strided buffers
are snapshotted. Send
validation checks protocol, size and UMP framing, not full MIDI semantics.
Success means backend acceptance, not physical delivery. UMP batch failures
report an accepted prefix; the failed packet may also have had effects. There
is no automatic resend, reconnection, tuning reset or all-notes-off on close.

## Ownership, isolation and failures

Input and Output each own discovery and one connection. `connect()` and
`create_virtual()` return the same object. Discovery and a second connection are
rejected while connected. `close()` is terminal and returns `None`; create a new
object to reconnect. Context managers close too. Body and close failures are preserved together in a
`BaseExceptionGroup`. `closed` is a momentary ownership snapshot, not device
health or a reservation against another thread closing it.
Python output close waits for an in-progress open to finish and retires the
resulting connection. A second `send()` on the same Python output raises
`StateError` while a send is active. Rust requires exclusive mutable access to
the output for the whole send.

Every failed open that enters the Rust transport invalidates the client,
including stale/foreign snapshots. Ordinary Python argument validation happens
first. Native discovery/send/close errors can also require a fresh client.
An interrupted isolated request invalidates its worker because native ownership
or send effects may be uncertain. Failure to allocate the returned connection's
clock after opening also discards that worker.
Input silence does not identify unplugging, rebooting, unresponsiveness or an
idle device. A failed send can already have changed physical state.

With `run_in_subprocess=True`, each client has a separate child process
owning its native transport. The worker protocol, deadlines, loss accounting
and process cleanup are implemented in Rust and shared by both APIs. Inputs and outputs default to
`run_in_subprocess=False`. Input callbacks run in the parent. Native operation deadlines
terminate a failed child; native errors, crashes and timeouts invalidate that
client without automatically reopening it. `worker_failure` reports a known
worker failure, not endpoint health. `run_in_subprocess=False` uses the same Rust
transport in-process with fewer resources and no native-operation deadline.
An in-process driver can hold startup, discovery, send, source health checks,
or explicit close indefinitely. A stuck scan also delays the first snapshot
for every client sharing that catalog. Use subprocess isolation when the native
driver must be subject to a deadline. The timeout applies to an individual
worker operation. A call that visits several workers can take longer, and a
Python callback or iterator running in the parent can still block its caller.
Python defaults to `subprocess_worker="python"`, which launches a fresh Python
interpreter whose worker module enters the Rust service. Set
`subprocess_worker="rust"` to launch `middy-worker` directly. The optional
`subprocess_executable` selects the interpreter or worker executable; otherwise
Python uses its current interpreter or searches PATH for `middy-worker`.
No application main guard is needed, and neither launcher maintains a second
transport implementation.

Rust clients enable the same transport with `with_run_in_subprocess(true)?`.
`with_subprocess_options(SubprocessOptions { ... })?` configures the worker
program, arguments and operation timeout (five seconds by default). These settings
must be selected before discovery or connection. In-process remains the default;
empty sends never start a worker. Rust applications do not require Python.

Untimed playback validates each batch before its first send. The default limit
is 65,536 source items, 65,536 scheduled events, and 64 MiB of encoded packet
data per batch. Set `sequence_limit` and `sequence_byte_limit` on Python
`Output`. Rust provides `with_sequence_limit` and `with_sequence_byte_limit`.
Cancellation stops between iterator calls. The iterator itself must return for
playback to observe cancellation.
From this checkout, install the standalone worker with
`cargo install --path crates/middy --bin middy-worker`, or provide its executable
path explicitly.

Live CLI commands expose `--run-in-subprocess` and `--no-run-in-subprocess`, plus
`--subprocess-worker python|rust` and `--subprocess-executable PATH`.
Their existing subprocess defaults are unchanged.
Both modes use a dedicated native owner thread per client for creation,
operations and teardown; Windows COM initialization stays on that thread.

A parent process admits at most 32 live subprocess workers in either API. Each Input or
Output resource uses one slot once initialized, including discovery-only use;
an input/output pair uses two. Starts in progress and retiring children count until process exit
is confirmed. At the limit first use reports a resource error before starting
another child. Startup failures release their reservation. These counts are
separate from native-client/connection limits and are not a machine-wide memory
budget or a guarantee that 32 workers fit on any particular host.
Closing Input or Output releases its native client and retires its isolated
worker. Asynchronous worker cleanup may keep a slot occupied briefly afterward.

Callbacks must be synchronous and return promptly. Deferred results are reported
through `sys.unraisablehook`, without executing them. A callback exception or
deferred result stops further delivery, retains the original failure and closes
the input safely outside the callback. An attached recording becomes incomplete. Blocking MIDI operations are
forbidden from callbacks and error hooks, including operations on other clients.
No internal Rust lock is held while calling user code. A callback must not wait
for its closer or a lock/queue held by its closer. Arbitrary Python or extension
code cannot be forcibly cancelled; callback draining can wait indefinitely.
`last_message_time` records local host monotonic time at raw packet ingress,
before channel filtering, independently of receiving or callbacks. Python uses
monotonic seconds and Rust uses Instant. It survives close and remains separate
from optional native MIDI timestamps.

Native receive admission bounds owned in-flight payloads to 8 MiB per input by
default. Each isolated receive queue additionally holds at most 128 packets and
8 MiB of payload. The same input byte-limit setting applies at each stage.
`dropped_packets` combines known native-admission and forwarding/dispatch queue
drops. While input is idle, the existing forwarding thread checks for changed
worker drop counts on its 100 ms queue wake-up and reports them without another
MIDI packet or command. This is a reporting cadence, not a latency deadline under
CPU/GIL contention or pipe backpressure. A worker crash can still lose the final
count, and driver loss is not measured.
Application-retained data, Python/queue overhead and OS buffers are outside these
budgets. Floods and allocation/process aborts remain possible.

Finalization attempts close and releases the public resource. Native retirement
can complete asynchronously; explicit close or a context gives checked cleanup.
Finalization is not guaranteed and in-process close can wait for a driver. If
checked native teardown fails, middy reports the error and retains the native
state and its owner thread until process exit. This keeps callback state alive
while the driver may still refer to it. Each retained client continues to use
one of the 32 native client slots in that process. The Python cleanup registry permits 32 connections
and has four workers. Stalled callbacks or teardown can occupy all cleanup
workers. There is no global quota across isolated processes.

middy supports one CPython interpreter lifetime per process. Embedding applications
that finalize CPython must start a new process to use middy again.

Importing middy eagerly loads public submodules and validates interpreter
compatibility, without starting cleanup workers or opening a MIDI device.
Constructing Input/Output also starts no workers. Native cleanup workers start
when the first native client is created; isolated-process cleanup is registered
when the first child is started. Interpreter shutdown retires
callbacks and drains cleanup; isolated children that exceed their deadline are
terminated and reaped. In-process driver calls and parent callbacks can still
block shutdown. Forced termination bypasses graceful cleanup. Free-threaded
Python, subinterpreters and forking with imported/live MIDI state are unsupported.

## Build and qualification

`crates/middy` is the Rust toolkit; the root crate binds it using PyO3 in one
private `middy._core` extension. Rust use requires no Python. Both languages
use the same libremidi implementation; midir has been removed.

Source builds require Rust 1.87+, CMake 3.22+, a C++20 toolchain and CPython 3.13+.
Package metadata requires Python >=3.13; .python-version selects Python 3.13
for local development. To recreate the development environment
with all optional dependencies, run `uv sync --locked --all-extras`.
Native libremidi sources are pinned and statically linked with no production
build-time download. macOS requires Command Line Tools and macOS 11+; Windows
requires the MSVC C++ tools. Linux requires ALSA development headers and
pkg-config for builds, and system `libasound.so.2` at runtime. Wheels do not
bundle ALSA. ALSA sequencer I/O also requires an accessible `/dev/snd/seq`.

Native OS backends are selected; optional JACK, PipeWire, network and keyboard
backends are disabled. CoreMIDI/UMP, available ALSA variants and WinMM are built.
Windows MIDI Services remains disabled pending pinned SDK/tooling integration
and native qualification. WinMM discovery checks capability-query failures;
its new regression targets still require Windows validation. Mac MIDI 1 virtual
loopbacks pass in Rust and both Python modes, along with typed capture/replay/
cancellation and a CoreMIDI UMP SysEx7 discovery/reply exchange. These passed in
the owner's Terminal; a direct Apple API probe isolates the agent's first-call
failure to its execution context. Physical hardware, fault recovery, Windows
and Linux qualification remain open. See [remaining qualification](plan/qualification.md).

CoreMIDI retains one additional native client and notification-loop thread per
MIDI-using process until exit, avoiding Apple's last-client disposal/reopen hazard
and continuously servicing topology notifications. Existing per-client operation
threads remain separate. Virtual creation/disposal waits up to two seconds for
its matching local notification; SDK calls themselves can still block. A failed
CoreMIDI metadata read fails explicit discovery without returning partial results
or preventing a later attempt. A following catalog with a successful snapshot
keeps that snapshot across native enumeration errors and tries again at the
next scan interval. Failed startup and terminal worker errors are reported.
A followed input drains its sources before reporting its terminal failure.
Ports and ordinary clients still close normally. Pure message/file imports do
not initialize this runtime. This is not recovery from a crashed/restarted MIDI service;
explicit isolation permits replacing the affected child, while in-process use
may require restarting the application. Observer disposal failures remain open.

CI can run on a pull request to main or on demand before a release. The
published-release trigger runs the same matrix. It tests Python 3.13 on Linux,
macOS arm64/Intel and Windows, and Python 3.14 on Linux. It includes native
regressions, Rust and Python checks, wheel builds and installed-package tests.
Candidate wheel tests use the locked dependencies. Before publishing, run the
workflow with `check_index` enabled to test wheel installation against public
dependency releases in a separate environment. Published-release runs also
perform that check.
Configured jobs are not evidence of a passing release run.

Local Rust development and tests use the current installed toolchain. Do not
install or test older Rust versions locally for compatibility; release CI owns
the minimum-version check. While the project is in stealth, compatibility
failures found there can be addressed in a follow-up release, including updating
the declared minimum when necessary. Existing version declarations and the
release-only CI configuration remain in effect. No persistent compiler
installation under the disposable target/ directory is required.

The opt-in [qualification procedure](plan/qualification.md) provides bounded
synthetic workloads and supervised test-owned virtual-port measurements in Rust
and Python. Mac software baselines do not establish Windows/Linux performance,
physical device behavior or live MIDI 2.0 support on other backends. See the
[remaining platform gates](plan/qualification.md#open-gates).
middy targets macOS, Windows and Linux. Raspberry Pi systems are ordinary Linux
hosts, with no separate project milestone or required model. The
[Linux qualification procedure](plan/linux-qualification.md) separates host
inventory, device-free builds, authorized software loopback and physical tests.

```sh
uv run --frozen pytest --ignore=test/test_public_symbols.py
uv run --frozen python -m pytest -n 0 test/test_public_symbols.py
uv run --frozen ruff check --select B,E,F,I middy test
uv run --frozen ruff format --check middy test
uv run --frozen ty check middy test
cargo fmt --all --check
cargo test --locked --workspace --exclude middy-python
PYO3_PYTHON="$PWD/.venv/bin/python" PYTHONPATH="$PWD/.venv/lib/python3.13/site-packages" \
  cargo test --locked -p middy-python -- --test-threads=1
uv run maturin build --release --locked --sdist --out dist
```

Pytest runs with up to four workers. Use `-n 0` for direct output or serial
diagnostics. The embedded Python tests share interpreter state and run serially.

Use the site-packages directory matching the installed Python version. On
Windows set `PYO3_PYTHON` to `.venv/Scripts/python.exe` and `PYTHONPATH` to
`.venv/Lib/site-packages`. Native software-port
checks in `test/manual/loopback.py` and `test/manual/windows.py` are explicit
opt-ins and require target-host authorization. No unit test selects hardware.

middy is MIT licensed. See [third-party notices](crates/middy/THIRD_PARTY_NOTICES.md) and
[vendored provenance](crates/middy/third_party/libremidi/SOURCE.md). Publication is a separate
decision after the remaining qualification gates.
### Observed note activity

`middy.notes` observes MIDI 1 bytes, MIDI 1 in UMP and native MIDI 2 without
opening a device. For example:

```python
from middy import events, messages, notes

tracker = notes.Tracker(stream="keyboard")
tracker.feed((messages.NoteOn(channel=1, note=60, velocity=100)).replace(stream="keyboard"))
channel = tracker.snapshot().channels[0]
assert channel.notes[0].held == 1
```

Counts remain separate by source, UMP group, channel and protocol. `held` records
unreleased observed activity; `released` records matched releases since the last
boundary. Neither is a sounding-voice count. Repeated keys use counts without
arbitrary instance pairing. Raw sustain/sostenuto values retain native resolution.
An unmatched release marks uncertainty; capture may also begin mid-performance.
Loss diagnostics, clock-identity changes and explicit `invalidate()` discard
affected history. Nothing generates cleanup traffic or claims device ownership.

`detail_limit` bounds admitted sources/channels (128 by default), with at most
128 keys per channel and explicit `omitted_events`. File inspection exposes the
same state as `report.note_state`, keeping SMF tracks separate. CLI inspection,
monitor event rows and final summaries include it. Monitor filters affect display
only. Outstanding notes and unmatched releases do not change file completeness
or validation exit codes. See [the note-state API](middy/notes.pyi)
for reset, channel-mode and uncertainty policies.

### Static routing and patch bay

`middy.routing` provides caller-driven Rust/Python routes, bounded arrival-order
merging and fan-out. Routes select exact sources and optionally filter/remap
channels and UMP groups. Channel voice is forwarded by default; other traffic
requires opt-in. Source/timestamp/span provenance stays attached to each delivery,
and native MIDI 2 values are preserved. There is no automatic protocol conversion,
timestamp scheduling, reconnect or cleanup send.

```python
from middy import events, messages, routing

router = routing.Router(routes=[routing.Route(
    name="keys-to-synth", source="keys", destination="synth",
    protocol="midi1", remap_channel=2,
)])
router.feed((messages.NoteOn(channel=1, note=60, velocity=100)).replace(stream="keys"))
delivery = router.peek()
# The host sends delivery.message to the selected destination.
# After success: router.confirm(delivery.id)
# After a failed/uncertain send: router.fail(delivery.id, reason)
```

Install the optional CLI extra for offline archive preview or live forwarding:

```bash
middy route-preview capture.middy --stream keys --protocol midi1 --destinations synth --remap-channel 2
middy patch "Keyboard" --protocol midi1 --destinations "Synthesizer" --remap-channel 2
```

Preview opens no ports and labels simulated deliveries `planned`. Patch uses exact
unique port names and isolation by default. It sends only when explicitly invoked;
changing routes requires a new session. `--include-nonchannel` permits supported
system/SysEx/UMP traffic; file-only/opaque UMP and compound commands are not
implicitly sent. Byte MIDI has no group options.

The queue defaults to 128 deliveries and 8 MiB of encoded payload. Capacity
admission is all-or-none for each fan-out; sending can stop after a partial fan-out.
Reports retain per-route capacity rejections, confirmed progress, pending copies
and uncertain destinations. Input loss, overload or output failure stops the whole
session without cleanup or retry. Already-sent notes can remain active. Object and
provenance overhead is outside the payload-byte budget; returned snapshots/examples
are caller-owned copies. External feedback loops and physical device responses
remain unqualified. See [the routing API](middy/routing.pyi).

### Port discovery and topology changes

The optional CLI can list ports or watch discovery without opening endpoints:

```bash
middy ports --protocol midi1 --output json
middy watch-ports --protocol ump --interval 1 --duration 60
```

Watch prints an initial baseline, changes and a final bounded summary. Unchanged
scans stay quiet. Discovery failure or port-limit overflow stops the session with
status 2 and retains the last complete snapshot; ordinary topology changes and
clean completion/Ctrl-C return 0. Failed initial discovery is explicitly marked
uninitialized rather than presented as an empty port list.

`middy.topology` provides the same pure Rust/Python snapshot/change model.
Descriptors compare backend, protocol, direction, backend ID and name, preserving
duplicate counts. A rename is removal/addition, not proof of device continuity.
`Tracker.observe(...)` accepts complete descriptor lists; the first accepted scan
establishes a baseline without inventing arrivals.

`middy.discovery.Poller` creates its existing isolated discovery clients only on
the first explicit poll, reuses them, and releases its references on close:

```python
from middy.discovery import Poller

with Poller(protocol="midi1") as poller:
    report = poller.poll()
    if report.stopped:
        print(report.reason)
```

Defaults retain at most 256 port instances, 128 change samples per scan and 128
changed-scan history entries. These bound retained cardinality, not native
enumeration allocation or metadata byte sizes. Input and output enumeration is
serial; polling can miss transient changes and does not establish physical
identity or device health. No reconnect, route change or MIDI-state restoration
is performed. See [the discovery API](middy/discovery.py).

### Explicit MIDI 1 SysEx transfers

Validate and preview a complete `.syx` file without opening MIDI ports:

```sh
middy transfer-preview backup.syx --gap 0.1 --output json
```

To send, choose a gap from the instrument's documented transfer requirements and
an exact, unique output name. Sending may change instrument state:

```sh
middy transfer-send backup.syx --gap 0.1 --port 'Exact output name'
```

The 100 ms value is an example, not a device recommendation. `--gap` is
required; zero sends consecutive complete messages. No message splitting,
automatic retries or device acknowledgements are inferred. The file is fully
validated before output discovery. Defaults bound CLI input to 256 messages, 8 MiB
of framed bytes and 1 MiB per payload; CLI options can change these limits.
Preview samples are bounded by `--detail-limit` and `--preview-bytes`.

Use `output.send(events.with_gap(Reader("backup.syx"), 0.1))` to insert a
100 ms wait after every message, including the last. `events.with_gap(items, gap)`
is a lazy generic iterator: Python yields each item followed by gap seconds;
Rust yields `GapItem::Item` and `GapItem::Gap` with a typed `Duration`.
The helper does not send, sleep or validate its values. `Output.send()` applies
ordinary sequence timing and returns the playback report. These waits use the
sequence timeline, not a measured pause after wire completion or each handoff.
Use untimestamped items with gaps; send timestamped recordings directly to
preserve their timing. `file_io.Reader` and `file_io.Writer` include strict SysEx
file parsing and export. A `.syx` writer accepts opaque or structured SysEx
messages directly; use `Writer(stream, format="syx")` for file-like destinations.
Standalone `universal.identify(receiver, output)` collects all raw identity
replies in a bounded window without model selection or deduplication. Dump
capture reuses that inquiry and requires exactly one supported reply. See the
[SysEx transfer guide](doc/sysex-dumps.md).

### One MIDI-CI management scan

The optional CLI can discover CI participants on one explicitly selected route,
then ask format-2 peers for Product Instance IDs. Supply your local participant's
manufacturer, family, model and revision fields. For example, an explicitly
experimental local identity can be used during development:

```sh
middy ci-browse --input-port 'Exact input name' --output-port 'Exact output name' \
  --protocol midi1 --manufacturer 7d0000 --family 1 --model 1 --revision 00000000
```

Those identity fields describe the local browser, not the device being sought.
For UMP, use `--protocol ump --group N` with the intended group (1..16). A fresh
random MUID is generated for each scan. Both ports must be uniquely named;
process isolation is enabled by default. `--output json` produces a final report.
The default discovery window is 3 seconds, endpoint timeout 1 second and overall
scan deadline 30 seconds, adjustable with `--discovery-timeout`, `--endpoint-timeout` and
`--timeout`. The overall deadline does not interrupt blocked native calls.

This sends management traffic, including protocol replies and required collision
invalidations. It stops on loss/failure and never restarts or retries automatically.
It performs no Profiles, Property Exchange or instrument configuration writes.
An empty scan or timeout does not prove a device is offline. Peer identities and
capability bits are declarations; successful output handoff is not device
acknowledgement. Rust `ci::Browser`, Python `ci.Browser` and `ci.browse`
provide the same reusable workflow. See the [browser API](middy/ci.pyi)
for bounds, cancellation, reporting, local identity and qualification limits.

### Deterministic transport tests

`middy.testing` supplies in-memory inputs, recording outputs and an explicit
manual clock. It opens no devices and starts no threads or MIDI lifecycle:

```python
from middy import events, messages, testing

clock = events.Clock(identity="test-clock", origin="manual")
receiver = testing.Input(stream="keys", protocol="midi1")
receiver.inject(b"\x90\x3c\x64", clock=clock, timestamp_ns=10)
event = receiver.receive()  # Decoded by the production packet decoder.

sink = testing.Output(protocol="midi1")
if isinstance(event, messages.Message):
    sink(event)
assert sink.take_packet() == b"\x90\x3c\x64"
```

Use `protocol="ump"` with UmpPacket/native UMP message values for MIDI 2 tests.
Queue limits drop newest input while preserving counters and loss diagnostics;
recorded-output capacity rejects sends without erasing evidence. Explicit
`lose`, `fail`, `close` and `fail_next_send(accepted=True)` exercise loss,
disconnection and uncertain delivery. The latter records a simulated sink effect
while raising SendError, so callers must retain uncertainty rather than retry.

`ManualClock.advance` changes time only when called. Empty receive returns None
immediately, even with a timeout; it never advances a clock. Hosts must arrange
explicit time progression. Rust has the same `testing` core. See the
[testing API](middy/testing.pyi) for the
supported connection subset, bounds and queue semantics. These tools do not
establish native driver or physical-device behavior.

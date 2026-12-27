# Using and building middy

Start with [installation and a first send](README.md), then follow the
[Python](doc/examples.md) or [Rust](doc/rust-examples.md) examples. For current
signatures use the [Python type stubs](middy/) or run
`cargo doc -p middy --no-deps --open`. For command-line options use
`middy --help` with the CLI extra installed.

## Choosing an input

Use `connect(port)` with a discovery snapshot for one endpoint. A name pattern
follows every match, including future connections. Use `open(callback=handler)`
in Python or `with_callback(handler)?.open()?` in Rust to start following with
a callback. Python stores pattern and channel collections as tuples.
Channel 1 accepts only messages on channel 1.
Use `channel=(1, None)` to include messages without a channel. Choose
`md.Encoding.Ump` for UMP transport on a compatible backend. For MIDI 1 byte
routes use `encoding=md.Encoding.Midi1Bytes`.

A `Port` belongs to the client and discovery snapshot that produced it. Use
`md.topology.Endpoint.from_port(port)` to compare observations across scans.
The Rust equivalent is `middy::topology::Endpoint::from_port(&port)?`.
Both take the direction from the port. Use
`events.PortInfo.from_port(port)` to describe a new source in a recording.
Each call assigns a fresh identity. Neither description can open a connection.

A callback runs serially. Close waits for it to return. Move lengthy work
to another thread and avoid waiting for close from inside a callback.

## Recording and copying

In memory, `start_recording()` retains up to 128 records including declarations and
8 MiB by default. File recording uses those limits for pending writes. The
duration shortcut raises the record count to 65,536. See the [recording
examples](doc/archive-format.md) for sizing and reporting incomplete takes. For
instrument backups, [check the dump result](doc/sysex-dumps.md) before saving.

For a timed SysEx capture, run
`middy sysex-receive backup.syx --port synth --duration "30 s"`.
Set `--payload-limit` for one message without framing, `--byte-limit` for
all selected messages including F0 and F7, and `--receive-byte-limit` for
in-flight input. Existing backups are never replaced. Timed capture cannot
verify that an instrument sent every part.

Use strict readers for ordinary copies. The destination appears only after
the input has been consumed and the writer has finished.

```python
import middy as md

with md.Reader("original.middy") as reader:
    md.write(reader, "copy.middy")
```

In Rust use `middy::write(middy::Reader::open("original.middy")?, "copy.middy", false)?`.
A collection of records can also be passed directly to `write`.
Readers and timed recordings yield retained records before reporting a terminal
error. `write` propagates that error and abandons the copy. To salvage the
verified prefix, write the records as you read them and mark the new archive
incomplete if reading fails.

```python
with md.Reader("damaged.middy") as reader, md.Writer("salvage.middy") as writer:
    while True:
        try:
            record = next(reader)
        except StopIteration:
            break
        except OSError:
            if reader.failure is None:
                raise
            writer.finish(complete=False, reason=reader.failure)
            break
        writer.write(record)
```

In Rust, match on each result from the reader. Write each `Ok(record)` and
call `writer.finish_with_status(false, &error.to_string())?` on the first
`Err(error)`. The [archive format](crates/middy/tests/fixtures/archive-format.md) distinguishes
structural completion from recorded gaps.

Python readers let you correct invalid merge or timing options before reading.
Once a view takes the cursor, reopen the file if seeking or decoding fails.
The caller closes the reader, including after playback fails or is cancelled.
Check the view's completion status after iteration, the same way as for ordinary
records.

A Python `Writer` over a binary stream uses the middy archive format by default.
Set `format` to choose another format. An incremental writer refuses to open
an existing path by default. Opening it
with `overwrite=True` in Python or `Writer::create_with(path, true)` in Rust
replaces the old contents immediately. Use `write` to replace a file only after
the new file has finished successfully. With overwrite disabled, `write`
uses an exclusive rename or falls back to a hard link on Unix filesystems
that lack exclusive rename.

## Playback failures

Use `Rest` for a delay in a sequence. Bare numbers and strings are rejected.
Use `with_gap` to wait after each item in an untimestamped iterable. A gap
in beats uses the output's tempo, for example `with_gap(values, "1 beat")`
in Python or `with_gap(values, Beats::from(1))` in Rust.
Both languages report the number of successfully sent events even when a
later send fails. A device may have received the event that caused the error.

```python
with md.Output() as out:
    try:
        out.send(md.NoteOnOff("500 ms", 60), md.Rest("100 ms"))
    except md.PlaybackError as error:
        print(error.report.sent_events, error.__cause__)
        raise
```

In Rust inspect `error.report.sent_events` and `error.cause`. In Python
`md.MidiError` catches Middy's operational errors, including playback and
worker failures. Cancellation returns a report with `cancelled` set.

To silence a synth explicitly, call `out.silence()`. This sends All Sound Off
on all 16 channels, including notes played by other sources. On UMP the
default is group 1. Repeat the call for each additional group you want to silence. Select channels
with `out.silence([1, 2])` or `out.silence_with([1, 2], 1)?` in Rust.

## Replaying several clocks

Each followed port can have its own clock. Choose a common playback origin
and map each other clock to that origin's clock using known rates and offsets.
Pass [ClockMapping](middy/events.pyi) values in `output.send(records, origin=origin,
mappings=mappings)` or pass Rust's `PlaybackOptions` with
`output.send_with(records, &options)`. Without a known relationship, replay each source separately.
Playback checks records as it goes. Verify the whole capture first if a late
clock mismatch or damaged trailer must prevent any output.
Archive gaps, discontinuities, unknown records and live stream diagnostics stop
playback and report the reason. Pass each source as a separate argument in
Python or group up to twelve sources in a Rust tuple to preserve its timing.

## Ownership, isolation and failures

Input and Output each own discovery and one connection. `connect()` and
`create_virtual()` return the same object. Discovery and a second connection are
rejected while connected. `close()` is terminal and returns `None`; create a new
object to reconnect. Context managers close too. Body and close failures are preserved together in a
`BaseExceptionGroup`. `closed` is a momentary ownership snapshot, not device
health or a reservation against another thread closing it.
Python output close waits for an in-progress open to finish and retires the
resulting connection. A second `send()` on the same Python output raises
`PlaybackError` caused by `StateError` while a send is active. Rust requires exclusive mutable access to
the output for the whole send.

Every failed open that enters the Rust transport invalidates the client,
including stale/foreign snapshots. Ordinary Python argument validation happens
first. Native discovery/send/close errors can also require a fresh client.
An interrupted isolated request invalidates its worker because native ownership
or send effects may be uncertain. Failure to allocate the returned connection's
clock after opening also discards that worker.
Input silence does not identify unplugging, rebooting, unresponsiveness or an
idle device. A failed send can already have changed physical state.

With `subprocess=True`, each client has a separate child process
owning its native transport. The worker protocol, deadlines, loss accounting
and process cleanup are implemented in Rust and shared by both APIs. Inputs and outputs default to
`subprocess=False`. Input callbacks run in the parent. Native operation deadlines
terminate a failed child; native errors, crashes and timeouts invalidate that
client without automatically reopening it. `worker_failure` reports a known
worker failure, not endpoint health. `subprocess=False` uses the same Rust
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
Use a worker from the same release as the client. The private worker
protocol now carries the packet limit as well as the byte limit.
No application main guard is needed, and neither launcher maintains a second
transport implementation.

Rust clients enable the same transport with `with_subprocess(true)?`.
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
Live CLI commands and `discovery.Poller` (`discovery::Poller` in Rust)
use subprocesses by default. Rust pollers need `middy-worker` on PATH
or an explicit worker path. For in-process polling use `subprocess=False`
or `with_subprocess(false)?`.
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
`last_packet_time` records local host monotonic time at raw packet ingress,
before channel filtering, independently of receiving or callbacks. Python uses
monotonic seconds and Rust uses Instant. It survives close and remains separate
from optional native MIDI timestamps.

Native admission and each isolated receive queue default to 128 packets.
The receive queue holds up to 128 selected events by default. Each stage has
its own 8 MiB payload budget. Set `packet_limit`, `event_limit` and
`receive_byte_limit` to change these bounds. Reception continues after packet loss.
Event overflow ends reception after the accepted events have been read.
`dropped_packets` combines known native-admission and forwarding/dispatch queue
drops. While input is idle, the existing forwarding thread checks for changed
worker drop counts on its 100 ms queue wake-up and reports them without another
MIDI packet or command. This is a reporting cadence, not a latency deadline under
CPU/GIL contention or pipe backpressure. A worker crash can still lose the final
count. A reported driver error stops input and marks the capture incomplete.
The exact number of events lost inside the driver may be unknown.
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

Source builds require Rust 1.87+, CMake 3.22+ and a C++20 toolchain.
Building the Python extension also requires GIL-enabled CPython 3.13+.
Package metadata requires Python >=3.13; .python-version selects Python 3.13
for local development. To recreate the development environment
with all optional dependencies, run `uv sync --locked --no-editable --all-extras`.
Native libremidi sources are pinned and statically linked with no production
build-time download. macOS requires Command Line Tools and macOS 11+; Windows
requires the MSVC C++ tools. Linux requires ALSA development headers and
pkg-config for builds, and system `libasound.so.2` at runtime. Wheels do not
bundle ALSA. ALSA sequencer I/O also requires an accessible `/dev/snd/seq`.

Native OS backends are selected; optional JACK, PipeWire, network and keyboard
backends are disabled. CoreMIDI/UMP, available ALSA variants and WinMM are built.
Windows MIDI Services remains disabled pending pinned SDK/tooling integration
and native qualification. See [remaining qualification](plan/plans.md).

CI can run on a pull request to main or on demand before a release. The
published-release trigger runs the same matrix. It tests Python 3.13 on Linux,
macOS arm64/Intel and Windows, and Python 3.14 on Linux. It includes native
regressions, Rust and Python checks, wheel builds and installed-package tests.
Candidate wheel tests use the locked dependencies. Before publishing, run the
workflow with `check_index` enabled to test wheel installation against public
dependency releases in a separate environment. Published-release runs also
perform that check.
Configured jobs are not evidence of a passing release run.

The opt-in [qualification procedure](plan/plans.md) provides bounded
synthetic workloads and supervised test-owned virtual-port measurements in Rust
and Python. Mac software baselines do not establish Windows/Linux performance,
physical device behavior or live MIDI 2.0 support on other backends. See the
[remaining platform gates](plan/plans.md#platform-qualification).
middy targets macOS, Windows and Linux. Raspberry Pi systems are ordinary Linux
hosts, with no separate project milestone or required model. The
[Linux qualification procedure](plan/plans.md#linux-procedure) separates host
inventory, device-free builds, authorized software loopback and physical tests.

Edit the [API reference](doc/index.md#api-reference) to change the text in
rustdoc, Python help and the stubs. Each module has a file in `doc/api`.
Use a second-level heading for a type and a third-level heading for a
member, as in [notes](doc/api/notes.md). Short entries can use a list
item such as ``- `Type.member` Description.`` A bare member name applies to
all types in the module unless a qualified entry overrides it.
[Shared fields](doc/api/fields.md) supply defaults across modules.

Attach Rust documentation with e.g. `#[doc = midi_doc!(PlaybackOutput.send)]`.
Mark example blocks with `python` or `rust`. For language-specific prose
use `<!-- python -->` or `<!-- rust -->` before the relevant paragraphs.
Use `<!-- shared -->` to resume common text and `<!-- reference -->` for
details that belong only in the Markdown reference.
The generator lists keyword-only and optional parameters in signature
order. It reuses field descriptions unless you add an entry such as
``- `argument.timeout` Maximum wait in seconds.`` Use
`argument.Input.receive.timeout` to describe a specific use. The module
reference takes precedence over shared fields. Put a Python example in
a fenced block to test it in a temporary directory. Examples that need
device access use an in-memory test fixture and prompts in the reference.

Run `just docs` to regenerate the text, then `just check-docs` to
check the examples and the installed docstrings. Commit the generated
files with the reference.

```sh
just test
uv run --no-sync ruff check --select B,E,F,I middy test
uv run --no-sync ruff format --check middy test
uv run --no-sync ty check middy test
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
uv run --no-sync maturin build --release --locked --sdist --out dist
```

Pytest runs with up to four workers. Use `-n 0` for direct output or serial
diagnostics. The embedded Python tests share interpreter state and run serially.

The Python suite checks the guide examples. The Rust binding tests compile
the Rust guide examples and run the ones that need no devices or files.
Native software-port
checks in `test/manual/loopback.py` and `test/manual/windows.py` are explicit
opt-ins and require target-host authorization. No unit test selects hardware.

middy is MIT licensed. See [third-party notices](crates/middy/THIRD_PARTY_NOTICES.md) and
[vendored provenance](crates/middy/third_party/libremidi/SOURCE.md). Publication is a separate
decision after the remaining qualification gates.

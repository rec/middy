# Middy benchmarks

These tests compare the Python APIs of Middy, Mido with its RtMidi backend and
python-rtmidi. Direct Rust calls provide a reference for CPU work. A separate
Rust program uses CoreMIDI directly to time live delivery. Neither reference
is a Python competitor.

## Sustained forwarding

Add `--follow-output` to `just benchmark-native` to measure Middy's
named output with automatic recovery. The default uses a fixed connection
to the benchmark's virtual port.

Run `uv run --project benchmark --locked --no-editable benchmark/reconnect.py`
on macOS to time ten virtual port replacements. The test checks that the
returning synth receives a Note Off before the buffered controller change.
Times include closing and creating CoreMIDI endpoints.

On an Apple M1 Max with macOS 14.5 and CPython 3.13.12, we sent 200,000
different controller messages through virtual CoreMIDI ports in two seconds.
The consumer either forwarded each message immediately or sent up to 128
messages already waiting in its queue together. It never waited to fill a batch.

| Python consumer | Delivered events/s | Median latency | p99 latency | Time to drain |
|---|---:|---:|---:|---:|
| Middy, one at a time | 52,704 | 929 ms | 1,785 ms | 1,800 ms |
| Middy, drain the queue | 100,240 | 132 µs | 391 µs | 0.12 ms |
| Mido, one at a time | 98,718 | 1.67 ms | 7.30 ms | 27.19 ms |
| Mido, drain the queue | 99,213 | 385 µs | 5.07 ms | 17.56 ms |

Each column shows the median of three trials. All twelve delivered the
complete sequence in order. The source clock can run slightly ahead of
the requested rate. Drain time runs from the last source event to the
last destination callback.

There was substantial run-to-run variation. In a separate quick run,
Middy's queue-draining consumer delivered 88,690 events/s and needed
259 ms to drain. The source also missed more deadlines in that trial.
Measure on the machine and under the load you intend to use.

The shorter trials below compare the same harness on revision `314dbae`
and after the output optimizations. Both runs forwarded typed messages
without copying them to clear their timestamps. Each value is the median
of three trials. The unpaced forwarding burst used 16,384 messages.

| Middy typed operation | Before | After |
|---|---:|---:|
| Output only, unpaced | 43,519/s | 57,826/s |
| Individual forwarding, 100,000/s requested | 30,263/s | 47,986/s |
| Drain the queue, 100,000/s requested | 43,271/s | 100,609/s |
| Drain the queue, unpaced | 42,244/s | 281,366/s |
| Output latency at 500/s | 70 µs | 68 µs |
| Forwarding latency at 500/s | 167 µs | 135 µs |

For live forwarding, use `output.send(message)` for a single incoming
message. If several are ready, `output.send(*ready)` sends them immediately
in order. Passing the same timestamped messages as `output.send(ready)`
requests playback with the original spacing. Mido takes one message per
call in both tests.

## Earlier results on the same machine

The two runs used the same quick preset, with an additional three longer
trials for the competing Python thread. Both runs delivered every expected
message after draining. The live test uses macOS virtual endpoints.

| Middy Python operation | Before | After |
|---|---:|---:|
| Forward at 500 events/s with a busy Python thread | 479 ms | 5.2 ms |
| Forward at 500 events/s while idle | 157 µs | 118 µs |
| Send one prepared typed message | 96 µs | 66 µs |
| Forward a burst offered at 100,000 events/s | 19,210 events/s | 32,643 events/s |
| Spread of 64 attacks in one Chord | 1,081 µs | 3.5 µs |
| Read note, velocity and channel | 911 ns | 93 ns |
| Transpose a Note On | 4,370 ns | 110 ns |
| Change its channel | 2,293 ns | 235 ns |
| Decode a 1 MiB SysEx payload | 572 µs | 232 µs |
| Write a loaded MIDI file by path | 85.3 ms | 9.9 ms |
| Read, transpose and write | 104.4 ms | 28.3 ms |

Forwarding under contention is the median of the three trial medians.
The instrument timestamps callbacks, so several events delivered together
can have identical arrival times. For comparison, Mido's median idle
forwarding latency in the second run was 101 µs, and its delivery rate
at the highest paced setting was 100,322 events/s. Middy still accumulated
a backlog there. Cold import remained around 75 ms.

## Baseline before optimization

These are medians from the quick preset on an Apple M1 Max running macOS
14.5 and CPython 3.13.12, using Middy 0.5.0 (library revision `c3fe874`),
Mido 1.3.3 and python-rtmidi 1.5.8. Several pyperf trials had too few samples
to resolve small differences reliably. Use these numbers to choose what to
measure on your own machine.

| Operation | Middy Python | Mido | Middy Rust |
|---|---:|---:|---:|
| Construct a fully specified Note On | 227 ns | 1,954 ns | 14 ns |
| Read note, velocity and channel | 911 ns | 43 ns | 2 ns |
| Transpose one note by an octave | 4,370 ns | 3,691 ns | 8 ns |
| Encode one message | 93 ns | 211 ns | 22 ns |
| Decode one message | 304 ns | 1,410 ns | 41 ns |
| Decode 1,024 messages, per message | 56 ns | 2,646 ns | 15 ns |
| Decode one 1 MiB SysEx payload | 0.57 ms | 604 ms | 0.45 ms |
| Read 49,157 file records | 14.7 ms | 127.6 ms | 6.7 ms |
| Write the loaded file | 85.3 ms | 49.6 ms | 76.7 ms |
| Read, transpose and write | 104.4 ms | 198.9 ms | 85.3 ms |

Middy imported in 75 ms, Mido in 28 ms and python-rtmidi in 6 ms. Keeping a
million Note On objects alive took peak process memory to 124 MiB for Middy
and 201 MiB for Mido. With the smaller file workload, Mido used less memory
(34 MiB versus 40 MiB for the combined operation).

At 500 events/s, the quick live run gave these median latencies in
microseconds. The two typed APIs reached the input callback in about the
same time. More of the difference appeared on output.

| API | Input | Output | Forwarding |
|---|---:|---:|---:|
| Middy typed | 56 | 96 | 157 |
| Mido typed | 56 | 40 | 99 |
| Middy raw | 50 | 90 | 146 |
| python-rtmidi raw | 41 | 35 | 104 |

The quick run found no missing messages after draining. At a requested
100,000 events/s, Middy typed received 7,015 of 16,384 forwarded events
by the first drain check. The rest arrived during the extended wait.
Including drain time, the delivery rate was about 19,200 events/s for
Middy typed, 95,400 for Mido and 101,300 for python-rtmidi.

The largest delay appeared when a second thread ran a tight Python loop.
To repeat that case, run `just benchmark-native --only '*/load/*/python_cpu'`.
Across three trials of 256 events at 500 events/s, median forwarding latency
ranged from 429 to 533 ms for Middy, 6.1 to 7.2 ms for Mido and 6.6 to 8.1 ms
for python-rtmidi. All events eventually arrived. This test measures contention
across the entire forwarding path. It doesn't isolate the cause.

## Run locally

From the repository root, with the [build requirements](../README.md#build-requirements),
uv and just installed, run the following commands one at a time.

```sh
just test-benchmarks
just benchmark --quick
just benchmark-native --quick
just benchmark-report
```

Only `benchmark-native` requires macOS and opens MIDI ports. It creates fresh
virtual sources and destinations, connects by exact name and disposes of them
after each trial. Other programs that automatically subscribe to every MIDI
source can hear the test traffic. Close those programs first.

Open `target/benchmark/index.html`. The report reads the latest available
`cpu.json`, `rust.json` and `live.json` in the same directory. Each complete run
replaces its own results. To compare two builds, copy the first run's JSON
to `target/benchmark-before/` before rerunning with the same preset. The
report compares the medians of matching Middy trials. For latency and
memory a smaller value is better. For throughput a larger value is better.
Run on an idle machine with a consistent power setting and
repeat any surprising result. Omit `--quick` for longer Python measurements
and three randomized trials per live case. Rust uses the same release build
and repetition count in both presets.

To investigate one operation, use e.g. `just benchmark --case transpose` or
`just benchmark-native --only 'Middy/load/*'`. The live filter matches
`library/workload/mode/condition`. A missing condition is written as `-`.
Filtered Python runs write `cpu-selected.json` or `live-selected.json` and
leave the complete Python results alone. The report lists filtered trials in
separate tables and excludes them from the charts. The Rust suite always runs in full.
Both suites use a separate locked environment with a non-editable build of
the local Middy package. The benchmarks are independent of release checks.

On macOS, after building the instrument with `just benchmark-native`, run
`uv run --project benchmark --locked --no-editable benchmark/diagnose.py`
to time the native binding, connection and public send calls separately.
It uses a virtual destination and compares idle sends with a competing
Python thread at two interpreter switching intervals. These elapsed times
include waiting for the call to return. The live output chart instead
measures time to the receiving callback.

To profile the worker on macOS, build the same instrument first and run
`cargo test --locked -p middy --release --lib profile_short_send_roundtrip -- --ignored --nocapture`.
The test compares the general command queue, inline short sends and a direct
loop on the thread that owns the libremidi output. Each path sends 500 warmup
messages and 5,000 individually timed messages to the same virtual destination.
The inline and direct runs repeat at 500 messages per second. The calls are
timed after each scheduled wait, so the latency excludes that wait.
The test checks the received count separately for each path. Throughput measures
the send loop and excludes the final wait for delivery. Submission overlaps
worker entry, so the reported intervals cannot all be added together.

The direct loop uses one worker command for the entire run. It estimates the
cost of sending without a handoff per message. It excludes Python dispatch,
tracking and the time until a receiver processes the message. It does not
exercise calls from a different thread or change how applications send.

## Compare direct sends with the worker

The worker remains the default. Set `MIDDY_EXPERIMENTAL_DIRECT_SEND=1`
before opening an output to try synchronous caller-thread sends in Rust or
Python. This experiment uses the existing libremidi output on CoreMIDI,
ALSA sequencer, ALSA raw MIDI and WinMM. It applies to individual local
MIDI 1 byte packets of length 1–3, except packets starting with `0xf0`.
For a single local destination, automatic routing can also send a whole
batch of eligible packets under one lock. If any packet is ineligible,
the entire batch goes to the worker. After submission, a failure reports
the confirmed prefix without resending the batch.
Longer packets, compound command batches, UMP and subprocess outputs use
the worker. The setting is experimental and may change.

The worker still opens and closes the port. A lock serializes direct calls
with worker operations, including entire command batches. A busy output
routes the send through the bounded queue before entering the driver.
Middy never retries a driver failure. A driver can block the caller.
Python releases the GIL before the direct call, so another Python thread
can delay its return.

On macOS, build the instrument and run the paired Python benchmark from the
repository root. It alternates the order of the two paths across three trials
per workload, using the same installed wheel and disposable destinations.

```sh
cargo build --manifest-path benchmark/native/Cargo.toml --target-dir target/benchmark-native --release --locked
uv run --project benchmark --locked --no-editable benchmark/compare_send.py
```

Inspect `target/benchmark/send-worker.json` and `send-direct.json`. Check
`sequence_valid` for every trial. For sustained forwarding, compare
`delivered_by_source_end` as well as the final throughput. A fast drain can
hide a backlog that grew while the source was active.

To time Rust's public `Output::send`, run the following command first with
the experiment unset and then with it enabled.

```sh
cargo test --manifest-path benchmark/native/Cargo.toml --target-dir target/benchmark-native --release --locked --test public_output benchmark_public_output -- --ignored --nocapture
```

Each phase checks all 500 warmup and 5,000 measured controller messages in
order. Rust reports elapsed time inside the call. Python's live latency
includes delivery to the receiving callback. Compare each language against
its own worker baseline.

## Compare public forwarding paths

The forwarding comparison sends the same sequence of Note On, Control
Change, Pitch Bend and Note Off messages through a fresh virtual CoreMIDI
source and destination on each trial. The low-rate workload sends 256 events
at 500 events/s. The sustained workload sends 200,000 at 100,000 events/s.
Each event has distinct wire bytes, so both suites detect lost, duplicate or
reordered messages. The receive queues are large enough to retain a backlog
up to the workload size.

Run from the repository root on macOS.

```sh
cargo build --manifest-path benchmark/native/Cargo.toml --target-dir target/benchmark-native --release --locked
uv run --project benchmark --locked --no-editable benchmark/forwarding.py
cargo test --manifest-path benchmark/native/Cargo.toml --target-dir target/benchmark-native --release --locked --test public_forwarding benchmark_public_forwarding -- --ignored --nocapture
```

Both suites compare ordinary input iteration, `Input.batches` with limits of
8, 16, 32, 64 and 128, and a single pass-through route using `Input.forward_to`.
The `direct` trial repeats ordinary iteration with
`MIDDY_EXPERIMENTAL_DIRECT_SEND=1` in its trial process. Batch output is
immediate. Python sends `output.send(*group)` and Rust removes metadata
before passing the group to `output.send`.

The source and sink timestamps measure time from each native send to the
destination callback. Compare p50, p95, p99 and maximum latency, offered and
delivered events per second, the number delivered when the source finishes,
and how long the queue takes to drain. The instrument waits up to eight
seconds after sending the last event. The harness limits each trial to
twenty seconds and rejects trials with a sequence mismatch.

The Python suite writes `target/benchmark/forwarding-python.json`, including
the batch count and largest batch observed for each cap. The Rust suite
prints those fields alongside the timing results. Pass `--trials 3` in
Python or set `MIDDY_BENCH_FORWARD_TRIALS=3` for Rust to repeat the suite.
The trial order reverses on successive repetitions.

### Compare automatic routing in Rust and Python

After building the native instrument, run the following commands separately
so the trials don't compete for CPU time.

```sh
uv run --project benchmark --locked --no-editable benchmark/forwarding.py --workload routing --trials 3
cargo test --manifest-path benchmark/native/Cargo.toml --target-dir target/benchmark-native --release --locked --test public_forwarding benchmark_routing -- --ignored --nocapture
```

Both use `forward_to` with the same four workloads. The low and sustained
trials use the mixed sequence above. The packed trial follows one named
source and sends 8,000 messages in packets of 16. The clock trial sends
72 identical MIDI Clock ticks at 120 BPM. It checks the count and contents,
but a duplicate could mask a missing tick.

Python writes `target/benchmark/routing.json`. Compare `latency_p50_us`
and `latency_p99_us` with Rust's printed latencies. For clock, Python's
separate `p99` field measures interval error. The router counts submissions
to the output, including single messages (`batch_count`), the largest
submission (`max_batch`) and the most deliveries queued immediately before
a submission (`peak_pending`). These counts exclude the input and driver
queues. Use the drain time to check how far delivery fell behind the source.

### MIDI Clock jitter

Build the native instrument, then run

```sh
uv run --project benchmark --locked --no-editable benchmark/forwarding.py --workload clock
```

Each trial compares the minimal CoreMIDI relay and Middy's `forward_to` on
separate streams of 1,440 ticks (60 beats). Allow about five minutes. The
120 BPM control uses the ordinary system wait. At 60, 120 and 240 BPM the
precise source wakes up 6 ms early and spins until the deadline. This costs
CPU in the source process and can affect scheduling. Check the measured
source jitter in each trial.

In `target/benchmark/clock.json`, `source_jitter_p99_us` and `p99` measure
absolute interval error against the ideal spacing at the sender and
destination respectively. `added_jitter_p99_us` compares the two intervals
for each successive pair of ticks before taking the percentile. A constant
delay adds no jitter. `latency_p99_us` measures delay from actual transmission
to arrival. All four values are in microseconds. The clock rows also count
changes in spacing over 1 ms. Identical ticks allow count and content
checks only.

### Where a clock tick spends its time

On macOS, the optional `routing-trace` feature records seven timestamps in
preallocated storage. Ordinary builds omit the probes. After the clock
comparison above, build a separate wheel for the benchmark interpreter.
Use the wheel path printed by maturin if the directory contains several
builds.

```sh
.venv/bin/maturin build --locked --release --features routing-trace --interpreter benchmark/.venv/bin/python --out target/clock-wheel
uv run --project benchmark --frozen --no-sync --with target/clock-wheel/middy-*.whl python -B benchmark/forwarding.py --workload clock-stages
```

This runs the same clock streams through `forward_to` with the default
worker and with experimental direct sending enabled. Each process captures
one input and one output. The benchmark rejects incomplete traces and
timestamps that run backwards. The instrument supplies the send and
arrival timestamps. The intermediate measurements in
`target/benchmark/clock-stages.json` divide that time as follows.

| Stage | Starts at | Ends at |
|---|---|---|
| input | Instrument send | Rust MIDI byte callback entry |
| decode | Callback entry | Decoder returns messages |
| enqueue | Decoder returns | Messages queued, before notification |
| inbox | Messages queued | Router removes the tick from the queue |
| route | Removal | Router dispatches the delivery |
| prepare | Dispatch | Submission to the transport |
| output | Submission | Call into the native send bridge |
| delivery | Bridge entry | Instrument destination callback |

The inbox interval includes queueing and lock acquisition. The output
interval includes the worker handoff when used. The first and last stages
include backend processing. Batched messages can share timestamps.
`slowest_stage_counts` credits each tick taking over 1 ms to its longest
stage, breaking ties in travel order. Stage percentiles cannot be added
to obtain the end-to-end percentile.

To check the Rust API separately at 120 BPM, run

```sh
cargo test --manifest-path benchmark/native/Cargo.toml --target-dir target/benchmark-native --release --locked --features routing-trace --test public_forwarding benchmark_clock_stages -- --ignored --nocapture
```

### Where packed messages wait

Build the native instrument and a fresh `routing-trace` wheel as above.
Run the following command on macOS with other builds and tests stopped.

```sh
uv run --project benchmark --frozen --no-sync --with target/clock-wheel/middy-*.whl python -B benchmark/forwarding.py --workload packed-stages --trials 4
```

Each trial follows a named input and forwards 500 packets of 16 messages
at 2 ms intervals, except for the fixed input comparison (`ordinary`).
Tracing disables inline forwarding so both input types use the router.
The control uses a busy Python thread with a 5 ms switch interval and
the ordinary output worker. Each comparison changes one thing. Remove
the load, use a 1 ms interval, run native CPU work that releases the GIL,
connect a fixed input, disable batching, or raise the scheduling priority
of the router, the output worker or both. Even trials reverse the order.

Compare `routing` with `routing-direct-batch` for automatic batching.
The benchmark pairs these paths for each CPU load and switch interval.
Compare `routing-single` with `routing-direct` for individual sends.
Both set `sequence_event_limit=1`. The harness checks that `direct_count`
is 8,000 for the direct paths and zero for the worker. It also checks
that the direct batch case actually sent multiple messages together.

The instrument runs the same comparisons with ordinary sleeps and with
the precise clock wait. Its 6 ms spin window exceeds the packet interval,
so the precise source can keep a CPU core busy for the whole stream.
Compare `send_deadline_p99_us` with `latency_p99_us` in
`target/benchmark/packed-stages.json`. Latency starts at actual send time.

The stage names are the same as for Clock above. `tail_stage_counts`
attributes the slowest 80 messages in each trial to their longest stage.
`slowest_stage_counts` and `over_5ms_stage_counts` do the same for all
messages taking over 1 ms and 5 ms respectively. Messages in a packet
share a send timestamp, so a single stall can affect many messages.
`input_fallbacks` and `output_fallbacks` count calls back into Python
on the routing path. The calling thread's signal checks are separate.

For each message, `inbox_components` splits the queue wait into time
overlapping earlier synchronous sends (`send_overlap`) and time outside
those calls (`remainder`). The overlap includes preparation, driver work
and waiting for a worker reply. The remainder can include scheduling
delays, bookkeeping and time spent routing other messages.

`tail_inbox_totals_us` sums those times for the slowest 1% of messages.
`over_5ms_inbox_totals_us` covers messages taking over 5 ms end to end.
Divide `send_overlap` by `inbox` within each group to get the share of
queue time spent inside previous sends. These totals count each waiting
message separately, even when several wait through the same send.

For a separate throughput check without tracing, run

```sh
uv run --project benchmark --locked --no-editable benchmark/forwarding.py --workload batch-rate --trials 4
```

Both paths use a fixed input with inline forwarding disabled and automatic
batching enabled. Each forwards 200,000 messages at 100,000 per second.
Compare `ordinary` (worker) with `routing-direct-batch` (direct requested)
in `batch-rate.json`. Only the traced comparison counts actual direct sends.

### Was the routing thread running?

Build the same macOS `routing-trace` wheel and run

```sh
uv run --project benchmark --frozen --no-sync --with target/clock-wheel/middy-*.whl python -B benchmark/forwarding.py --workload packed-cpu --trials 4
```

Each case runs twice, once with wall timestamps alone and once with
thread CPU time too. Compare their latency to see how much the probes
cost. The pairs use the followed input and normal thread priorities
from `packed-stages`, with both source clocks. Even trials reverse the order.

In `packed-cpu.json`, `thread_cpu.phases` measures each dispatch once,
regardless of batch size. The router gathers messages from first dequeue
to dispatch (`route`), prepares the output until submission (`prepare`)
and waits for the send to return (`send`). Only time spent executing on
the routing thread counts toward its CPU time. The output worker has
its own thread. A long wall interval with little CPU time can mean either
blocking or a scheduling delay. Separate clock reads can also disagree
slightly on very short intervals.

`thread_cpu.outliers` keeps paired measurements when a dispatch takes
at least 1 ms or its first message waits that long in the inbox outside
prior sends. For the gap from the previous send's return to first dequeue,
the CPU time covers the whole gap, including any work before the message
arrived. Use it as an upper bound only for the part of the wait in that gap.

### Routing thread priority on macOS

Build a fresh `routing-trace` wheel as above. Run the scheduling comparison
twice to reverse the trial order on the second run.

```sh
uv run --project benchmark --frozen --no-sync --with target/clock-wheel/middy-*.whl python -B benchmark/forwarding.py --workload clock-qos --trials 2
```

Each child forwards 720 ticks at 120 BPM with the precise source and the
ordinary output worker. The control leaves scheduling alone. The three
other trials request macOS user-interactive quality of service for the
router, the output worker or both. Each runs with and without a busy Python
thread at a 5 ms interpreter switch interval. Allow about four minutes.

Compare `added_jitter_p99_us`, `slow_ticks` and the `inbox` and `output`
stages in `target/benchmark/clock-qos.json`. Check the source jitter too.
`cpu_ns` covers the child process including setup, teardown and any busy
thread, excluding the separate instrument. Compare
`python_cpu_iterations` across loaded runs to see how much work the
competing thread completed.

Only macOS trace builds read `MIDDY_EXPERIMENTAL_QOS`. The harness clears
it for the control and sets it to `router`, `output` or `both` for the
other cases. The override lasts for the routing call or the local output
connection respectively. The operating system still chooses when each
thread runs.

### MIDI Clock during simulated audio rendering

Build the native instrument and the `routing-trace` wheel as above. Allow
about five minutes for two runs in opposite orders.

```sh
uv run --project benchmark --frozen --no-sync --with target/clock-wheel/middy-*.whl python -B benchmark/forwarding.py --workload clock-audio --trials 2
```

Each trial forwards 720 ticks at 120 BPM with the precise source and
ordinary Middy workers. The first two controls run with no extra work
and with a Python thread that does 4,096 arithmetic iterations then
waits 20 ms. The last control runs a stereo filter continuously.

The six periodic trials simulate 48 kHz stereo rendering in a separate
process without opening an audio device. For each buffer size (64, 128
and 256 frames), the simulator runs once with ordinary scheduling and
once with a Mach real-time constraint on the rendering thread. A rejected
request fails the trial. Each trial calibrates the number of filter passes
to target 15% of a buffer period, then holds that count fixed.

In `target/benchmark/clock-audio.json`, compare `added_jitter_p99_us` and
`slow_ticks` alongside `source_jitter_p99_us`. Check the actual workload
under `audio`. The ratio of `work_ns` to `elapsed_ns` includes time spent
preempted during filtering. `missed_deadlines` counts skipped buffers and
buffers finished late. The continuous control has no deadlines. `cpu_ns`
excludes both the instrument and the simulator. A DAW may also share an
audio device's render deadline across threads, which this test doesn't model.

### Forwarding directly from the input callback

On macOS, build the native instrument and a fresh `routing-trace` wheel
as above. Allow about nine minutes for two runs in opposite orders.

```sh
uv run --project benchmark --frozen --no-sync --with target/clock-wheel/middy-*.whl python -B benchmark/forwarding.py --workload callback --trials 2
```

In `target/benchmark/callback.json`, compare four paths.

| Path | How the message reaches the destination |
|---|---|
| `coremidi` | The instrument relays the original packet list with `MIDISend`. |
| `ordinary` | Middy's `forward_to` uses the router and output worker. |
| `routing-direct` | The router can send short messages itself. |
| `callback` | Middy's native input callback decodes each message, encodes it again and sends it directly. |

The callback prototype runs only in the benchmark build with a matching
pair of instrument endpoints. It handles short MIDI 1 messages without
filtering, remapping or reconnecting. If the direct sender is busy or
fails, the trial fails. The callback never waits for the output worker.

The mixed and packed streams check content and order. Each clock trial
sends 288 ticks at 120 BPM under one of the nine loads above. All four
paths use the precise source with stage tracing disabled. Compare
`added_jitter_p99_us` and `added_jitter_over_1ms` alongside source jitter
and maximum latency. The minimal relay runs inside the instrument, so
its CPU time is excluded from the trial process's `cpu_ns`.

### Comparing inline routing with one worker

Use the same native instrument and a fresh `routing-trace` wheel on macOS.
Allow about five minutes for two runs.

```sh
uv run --project benchmark --frozen --no-sync --with target/clock-wheel/middy-*.whl python -B benchmark/forwarding.py --workload relay --trials 2
```

In `target/benchmark/relay.json`, `callback` runs the route on the input
thread. `relay-worker` hands each decoded message to one worker through a
bounded queue. Both use the same channel selection, remapping and direct
sender. The experimental Rust code uses the worker for WinMM and allows
inline execution for CoreMIDI and ALSA Sequencer. Forcing the worker on
macOS measures one handoff on CoreMIDI. Windows and Linux timing requires
separate measurements on those systems.

The mixed and packed streams contain only channel 1 messages. Compare
unchanged forwarding, selecting channel 1, and selecting channel 1 then
remapping it to 16. The receiver checks the resulting bytes and order.
The clock trials repeat the idle, light Python, real-time 128-frame and
continuous workloads, with the minimal relay and ordinary `forward_to` as
controls. Each sends 288 ticks at 120 BPM.

Stopping the relay seals input at the same boundary used for recording
and drains accepted work before closing the output. The benchmark rejects
nested input during a send on the same thread and limits the number of
messages per trial. A driver failure ends forwarding without retrying
the uncertain message. These experiments use dedicated endpoints and
do not establish callback safety for arbitrary drivers or feedback loops.

### Comparing the two implementations of `forward_to`

CoreMIDI uses inline forwarding by default for eligible MIDI 1 connections.
With the native instrument built, run these comparisons on macOS from the
repository root.

```sh
.venv/bin/maturin build --locked --release --interpreter benchmark/.venv/bin/python --out target/inline-wheel
uv run --project benchmark --frozen --no-sync --with target/inline-wheel/middy-*.whl python -B benchmark/forwarding.py --workload inline --trials 2
cargo test --release --locked --manifest-path benchmark/native/Cargo.toml --target-dir target/benchmark-native --test public_forwarding benchmark_inline_forwarding_clock_pair -- --ignored --nocapture
```

Both comparisons call the public API with connected MIDI 1 ports. The
ordinary child process sets `MIDDY_DISABLE_INLINE_FORWARD=1`. Each trial
checks how many messages actually took the inline path. Python writes the
same streams and clock workloads described above to
`target/benchmark/inline.json`. Rust prints two pairs of idle clock trials
in opposite orders.

On Linux and Windows the optimization requires the `inline-forward` Cargo
feature. ALSA Sequencer can send short messages from the input callback.
WinMM keeps the handoff to the routing thread. A SysEx message or a busy
sender returns the rest of the session to ordinary routing. An attempted
send that fails is never retried. Use isolated virtual ports without
feedback loops for these experiments.

### Competing Python threads

After building the native instrument, run either comparison on macOS.

```sh
uv run --project benchmark --locked --no-editable benchmark/forwarding.py --workload contention --trials 3
uv run --project benchmark --locked --no-editable benchmark/forwarding.py --workload packed --trials 3
```

`contention` compares iteration, batches of up to 128 and automatic routing
on a single connected port. Each path forwards 512 mixed messages at 500/s,
then in a separate trial 72 MIDI Clock ticks at 120 BPM. `packed` follows
the virtual source by name and routes 500 packets of 16 messages each,
one packet every 2 ms. All messages in a packet share a send timestamp.

Each comparison runs idle at a 5 ms interpreter switch interval and with
one busy Python thread at 5 ms and 1 ms. Only the trial process changes
the interval. The table shows latency from native send to destination.
In `contention.json` and `packed.json`, use `latency_p99_us` for that
measurement and `send_deadline_p99_us` for source scheduling error.
For clock trials `p99` measures absolute deviation from the ideal tick
interval, including source jitter. Since ticks are identical, the harness
checks their count and contents but cannot detect a missing tick replaced
by a duplicate. With 72 ticks, p99 is the worst sample in a trial.

The routing trials use local, decoded MIDI 1 inputs and outputs. Python's
`Input.forward_to` can send short messages directly from the CoreMIDI
input callback. The calling thread checks Python signals and waits for the
router to finish. Short messages, including MIDI Clock, can travel from
input to output without waiting for the interpreter. This also applies
to channel selection and remapping.

Individual and batched forwarding still run Python code. Custom endpoints,
subprocesses and inputs with a recorder attached use the Python adapters.
Starting a recording or reading the input from another thread during a
route returns queued items to the Python input in order. Opening an output
on its first send and handling larger messages such as SysEx can also
require Python. Open both endpoints before measuring steady-state latency.

## Python transforms

On macOS, build the native benchmark instrument and run the transform trials
using the current Middy wheel in the benchmark environment.

```sh
cargo build --manifest-path benchmark/native/Cargo.toml --target-dir target/benchmark-native --release --locked
uv run --project benchmark --no-sync benchmark/forwarding.py --workload transform --trials 3
```

Each trial sends 256 alternating Note On and Note Off messages at 500 events/s
through virtual CoreMIDI ports. The same source drives plain forwarding and
four transforms with note pairing enabled. The transforms return the original
message, transpose it up an octave, filter one of three pitches, or build a
major triad. Each runs both idle and with a competing Python thread at the
5 ms switch interval.

The harness checks the exact output sequence, including the release of each
forwarded attack. Latency runs from the original source send to each matching
destination arrival, including each note of a triad. Offered rate counts
source events and delivered rate counts destination events. The results are
written to `target/benchmark/transform.json`. Use `--workload transform-baseline`
to run the two plain forwarding trials with a wheel predating transform support.

## How to read the measurements

### CPU, files and memory

The CPU suite checks message contents before measuring. It reports medians of
pyperf samples in nanoseconds per message, including the cost of the Python
call. For streams it divides by the number of decoded messages. A single
decode uses a new Middy decoder or Mido's `Message.from_bytes`. Batch
decoding reuses a parser across calls.
Construction with defaults exercises each API's own defaults. The fully
specified case uses the same channel, note and velocity on the wire.

Each import sample uses a fresh interpreter. It measures the import itself,
excluding interpreter startup. File and memory trials also use fresh processes.
Peak RSS includes the interpreter, modules and any live fixtures. The JSON
includes the high-water mark before the operation. Don't infer the size of
one object from whole-process memory.

The format 1 MIDI file has a tempo track and three note tracks with 8,192
pairs of note-on and note-off events each. Reading materializes all records.
Writing starts with a loaded file. The combined workload transposes up an
octave while reading and rewriting the file. Middy can stream this operation.
Mido loads the tracks first. Verification checks track, absolute tick and
event contents outside the timer. A missing result has a reason in the JSON.
For instance, python-rtmidi exposes MIDI ports without a typed message model.
The Rust reference keeps `smf_write` and `smf_read_transpose_write` on an
unbuffered `File` for comparison with the baseline. `smf_write_path` measures
the buffered `files::Writer::create` API. When passing your own Rust file to
`smf::Writer::new`, wrap it in `std::io::BufWriter` for buffered writes.

### Live delivery and load

The instrument timestamps sends and destination callbacks on the same host
clock as Python. Input latency ends at entry to the Python callback. Output
latency starts immediately before sending a prebuilt message. Forwarding
includes both directions and a queue between the Python callback and the
sending thread. The CoreMIDI baseline forwards directly in native code.
Raw MIDI bytes and typed messages are reported separately.
CoreMIDI can deliver multiple messages in one input packet. For Middy's raw
path the consumer sends each three-byte channel message or one-byte clock
separately. The JSON counts packets that required splitting.

Compare the median with p95, p99 and the maximum. All four are in microseconds.
Check lost, duplicate, reordered and unexpected messages alongside the timing
of delivered messages. A low latency with substantial loss can be misleading.
Each trial runs in a new process. CPU time covers the Python process and its
threads, including setup and verification, and excludes child processes.

- `input_rate` measures callback delivery at 100,000 events/s. `output_rate`
  sends 16,384 prebuilt messages as quickly as possible.
- The rate sweep requests 10 through 100,000 events/s and an unpaced burst.
  Compare the observed source rate with the requested rate. A short burst
  cannot establish sustained throughput. After collecting the source trace,
  the harness waits up to 250 ms for the forwarded messages and records
  the number received. It allows another two seconds for any backlog before
  counting missing messages. Delivery rate includes the time to drain.
- `batch_forward` repeats the 100,000 events/s and unpaced cases with queue
  draining. `sustained` compares both consumers over two seconds at 100,000
  events/s. It uses the MIDI channel and both data bytes to identify each
  message and allows eight extra seconds for the queue to drain.
  `delivered_by_source_end` counts messages received by the timestamp of
  the last source send. The 250 ms check starts later, after reading the
  source trace. To repeat the twelve trials above, run
  `just benchmark-native --only '*/sustained/*'`. Copy `live-selected.json`
  to `live-sustained.json` in the same results directory to keep its table
  in the report while running other filters.
- Interval jitter is the absolute error between successive arrivals relative
  to the requested spacing. MIDI clock uses 24 ticks per quarter note. Equal
  clock bytes can be checked by count only.
- Chord spread measures the time between first and last attack for a chord.
- Timed playback measures absolute error relative to the first arrival for
  a three-track file whose tempo doubles halfway through. A sequence mismatch
  invalidates the score.
- Load cases exercise competing Python computation, allocations, native CPU
  work, multiple inputs or outputs and deliberate stalls. Middy also runs with
  subprocess isolation and with file recording verified by rereading the archive.

These figures describe software delivery through local virtual ports. Physical
MIDI transport, synthesizer latency and audio buffering would add their own
delays.

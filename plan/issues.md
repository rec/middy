# Middy audit

Reviewed main at `e441ea8`. These are static findings. The checks below describe
how to reproduce or rule out each failure. No driver failures were induced.
Rust paths below are relative to [the core](../crates/middy/src/) unless they
start with `src/` (Python bindings). Native paths start in the
[vendored backends](../crates/middy/third_party/libremidi/include/libremidi/backends/).

## Fix first

### 1. A successful stop can omit the last accepted record

[recording.rs](../crates/middy/src/recording.rs#L180) waits for a record with
a 20 ms timeout. After that wait expires, but before the worker takes the
admission lock, a producer can enqueue a record and return true. If stop then
sets `stopping`, the worker sees it and breaks without reading the queue.
It can write a valid CRC and a complete trailer for the shortened file.
The same interleaving loses accepted data on a failure boundary.

End admission under the lock and drain all reservations before finalizing.
A timeout alone cannot establish that the queue is empty. Force the worker to
pause just after timeout, admit one event, start stop, then resume. Compare the
decoded file and report against every successful admission.

### 2. WinMM SysEx can hang and lose ownership of a prepared buffer

[winmm/midi_out.hpp](../crates/middy/third_party/libremidi/include/libremidi/backends/winmm/midi_out.hpp#L72)
prepares a stack MIDIHDR pointing into a reusable vector. A failed
midiOutLongMsg returns without unpreparing. After a successful submission,
STILLPLAYING can loop forever and every other unprepare error falls through
to success. Close also discards the midiOutClose result and clears the handle.
The C wrapper checks output disposal only for CoreMIDI.

Keep the header and data alive together until release is confirmed. Bound
the wait, propagate cleanup errors, and retain unresolved native ownership
under the existing failed-teardown policy. Simply adding a timeout would
let the stack header expire while the driver could still use it.
Exercise submission failure, permanent busy, unprepare failure and close
failure separately. See [Microsoft's buffer lifetime requirements](https://learn.microsoft.com/en-us/windows/win32/api/mmeapi/nf-mmeapi-midioutunprepareheader).

### 3. Native input can lose data without marking a capture incomplete

- [alsa_raw/midi_in.hpp](../crates/middy/third_party/libremidi/include/libremidi/backends/alsa_raw/midi_in.hpp#L224)
  silently exits its read thread on poll or read errors. It compares poll's
  return value to negative EAGAIN instead of checking errno on -1. An
  interrupted poll can leave an apparently open, permanently silent input.
- [alsa_seq/midi_in.hpp](../crates/middy/third_party/libremidi/include/libremidi/backends/alsa_seq/midi_in.hpp#L443)
  logs negative processing results without reporting loss to Middy.
  [ALSA documents ENOSPC as lost input](https://www.alsa-project.org/alsa-doc/alsa-lib/group___seq_event.html).
- [winmm/midi_in.hpp](../crates/middy/third_party/libremidi/include/libremidi/backends/winmm/midi_in.hpp#L332)
  ignores MIM_ERROR, resets only the native parser on MIM_LONGERROR and
  merely logs a failed buffer requeue. Repeated failures can exhaust the pool.

These paths precede Rust sequence numbering. A later sequence check cannot
recover the missing evidence. Retry interrupted waits, signal loss to reset
the downstream decoder, and wake receivers on terminal failure. Inject each
error between two valid packets and check both receive and the archive trailer.

### 4. A stale WinMM selection can open a different device

[WinMM input](../crates/middy/third_party/libremidi/include/libremidi/backends/winmm/midi_in.hpp#L143)
and [output](../crates/middy/third_party/libremidi/include/libremidi/backends/winmm/midi_out.hpp#L51)
enumerate again after selection. When the numbered display name disappears,
both fall back to the first device with the same raw name. Select Synth 2,
remove it before open and leave Synth 1 attached. A dump request or restore
can now reach Synth 1 even though Rust selected a specific endpoint.

Reject the stale snapshot. Compare the selected ID and name against the new
inventory and fail closed on ambiguity. Ordinals alone cannot establish
physical identity after a reorder. Test the change between selection and open.

### 5. A failed recording setup can destroy an existing file

[input_api.rs](../crates/middy/src/input_api.rs#L225) and
[src/recording.rs](../src/recording.rs#L84) create or truncate the file
before Recorder validates the queue limits and writes the descriptors.
For example, zero record capacity in Rust or a positive payload limit too
small for the clock can destroy the previous take before start returns an error.

Validate options and initial descriptors before opening the destination.
Test with a sentinel file and require identical contents after invalid setup.
Keep the documented streaming behavior once recording has actually begun.

## Concurrency, liveness and memory

### 6. Python can finish opening an input after close has returned

[middy/_clients.py](../middy/_clients.py#L201) protects client initialization
but publishes the connection outside that lock. While native open releases
the GIL, close can mark the input closed, see no connection and clear the client.
The opener then installs a live connection. Subsequent close calls return
immediately. A different interleaving can clear the client before its use.

Reserve the opening state, then publish or retire the result under a consistent
lifecycle protocol. Avoid holding a lock across user callbacks. Block a fake
connect, close on another thread, release connect and check for exactly one
native close and no further delivery.

### 7. Concurrent native callbacks can invent a packet gap

[transport/native.rs](../crates/middy/src/transport/native.rs#L754) assigns
sequence numbers before admission and copying. The handler slot serializes
calls but gives no ordering guarantee. If callback 0 stalls and 1 enters
first, [live.rs](../crates/middy/src/live.rs#L102) observes a gap, then an
older packet. This can reset a partially assembled message without a real drop.

For backends permitting overlap, order numbering and delivery together while
preserving loss accounting for rejected packets. Force reversed copy completion
and verify order, no false diagnostic and clean retirement of a waiting call.

### 8. Sustained ALSA traffic can prevent shutdown

[alsa_seq/midi_in.hpp](../crates/middy/third_party/libremidi/include/libremidi/backends/alsa_seq/midi_in.hpp#L421)
checks the stop descriptor only when no events are pending. A continuously
nonempty queue or persistent negative pending result can bypass that check
forever while close joins the thread. The UMP drain and both
[raw read loops](../crates/middy/third_party/libremidi/include/libremidi/backends/alsa_raw/midi_in.hpp#L131)
can also run indefinitely while reads keep succeeding. Check retirement
between bounded batches and handle negative pending results explicitly.
Test shutdown with a producer that never pauses.

### 9. Worker decoding can exhaust parent memory before queue admission

[transport/subprocess/wire.rs](../crates/middy/src/transport/subprocess/wire.rs#L69)
limits nesting depth but accepts platform-sized lengths. A faulty worker
can announce a huge byte string and stall. The parent reserves and zeroes
that entire vector before reading any payload. A list can also multiply
allocations across many smaller children. The delivery queue budget applies
too late.

Charge bytes and element counts across each complete value before allocating,
with separate bounds for control replies and packet data. Test a length-only
frame and nested lists that exceed the aggregate budget.

### 10. WinMM trusts returned SysEx sizes before crossing into Rust

[winmm/midi_in.hpp](../crates/middy/third_party/libremidi/include/libremidi/backends/winmm/midi_in.hpp#L373)
reads dwUser before confirming the header belongs to the pool. It forms a
span using dwBytesRecorded without checking the allocated capacity. A malformed
driver callback could cause an invalid dereference or out-of-bounds read.
The Rust receive budget cannot establish the native allocation size.

Check pool membership before dereferencing and validate the data pointer and
length against the original allocation. Exercise a foreign header and a count
one byte above capacity in a native fixture. This is a defensive boundary risk,
not an observed memory fault.

### 11. Reader views can panic on overlapping access

[src/file_io.rs](../src/file_io.rs#L92) uses PyO3 borrow_mut and borrow
on the owning reader. next_item detaches Python during I/O while retaining
the mutable borrow. Another thread reading the header or a reentrant Python
stream calling next on the same view can hit a Rust borrow panic. Use
try_borrow and try_borrow_mut and return a normal busy error. Check both
merged and timed views with a blocked read.

### 12. Recording capacity can trigger an oversized allocation

[recording.rs](../crates/middy/src/recording.rs#L160) constructs a synchronous
channel with the caller's full record limit even for a tiny byte budget.
An extreme positive count can panic during capacity arithmetic or exhaust
memory before the first event. Validate a feasible capacity before touching
the file. Test an unrepresentable capacity through validation without actually
attempting the allocation.

## File integrity and user-visible behavior

### 13. SysEx receive can leave a partial backup at its final name

[middy/_transfer_cli.py](../middy/_transfer_cli.py#L154) opens a streaming
Writer directly. An interruption or disk error after the first message can
leave a valid-looking prefix and prevent a retry because the file now exists.
Reuse [write_file](../crates/middy/src/file_io.rs#L58) with the configured
payload limit and exclusive publication. The sibling reccy helper
`runtime.files.atomic_output` replaces existing files, so it cannot preserve
this no-overwrite contract. Test a second-message failure and a competing creator.

### 14. SysEx receive exposes limits it cannot honor

[SysexReceive](../middy/_cli.py#L248) passes payload_limit to the decoder,
but [Input.record](../middy/_clients.py#L246) uses a separate 1 MiB per-record
and 8 MiB total memory budget. Export checks wire bytes only after capture.
A larger CLI limit cannot raise those ceilings. Even a payload exactly at
1 MiB costs more once archive metadata is counted. Pass the intended capture
limits through, distinguish wire size from retained size and test the boundary
with realistic stream and timestamp metadata.

### 15. Recovery can turn a damaged capture into an apparently complete archive

[archive.rs](../crates/middy/src/archive.rs#L1160) intentionally ends recovery
iteration at the first fault. [md.write](../src/file_io.rs#L411) treats that
end like clean EOF. Passing a recovering Reader directly can publish just the
verified prefix with a new complete trailer, losing the original failure.
The same risk applies to Rust iterator consumers.

Document the salvage decision at the copy example. Check reader.problem before
publication where the reader is available. For intentional salvage, show how
to preserve the incomplete status. Test with a valid prefix and a bad final CRC.

### 16. An invalid view selection consumes the Python reader

[src/file_io.rs](../src/file_io.rs#L69) takes the reader before checking
format-specific options. Trying merged on a Clip or omitting the sequence for
a type-2 MIDI file leaves the owner closed, with no opportunity to correct
the arguments. Validate recoverable options before taking the cursor. Document
which failures after seeking require reopening and test retry after bad options.

### 17. Frozen Python settings can disagree with active filtering

[middy/_clients.py](../middy/_clients.py#L98) exposes mutable channel and port
lists. Appending 2 to an input's channel list changes its displayed settings
while the cached frozenset still accepts only channel 1. Port patterns can
likewise change after native selection. Normalize collections once to immutable
values and test that inspected settings always describe active behavior.

## Cost, duplication and naming

### 18. Python path reads can perform one system call per SysEx byte

[src/files.rs](../src/files.rs#L31) uses a bare File for paths.
[The SYX parser](../crates/middy/src/file_io/syx.rs#L17) reads one byte at a
time. Rust Reader::open already buffers files. Use the same buffering for
Python-owned path reads and preserve seek positions for embedded MIDI files.
Measure read calls for a 1 MiB dump. Avoid reading ahead on borrowed streams
unless the cursor contract permits it.

### 19. Routing reclassifies the same event for every destination

[routing.rs](../crates/middy/src/routing.rs#L342) calls classify inside the
route loop, then remap calls it again per delivery. UMP classification encodes
the packet, and wire_bytes encodes it again. Compute classification lazily on
the first source match and reuse group, channel and encoded length. Preserve
the current handling of unmatched commands. Compare allocations with one and
many routes.

### 20. Archive checksums and SysEx preflight repeat avoidable work

[archive.rs](../crates/middy/src/archive.rs#L318) performs eight polynomial
steps per byte. Benchmark a table-based CRC against the existing archive
fixtures. [OutputState](../crates/middy/src/output.rs#L1000) clones its decoder
and maps for large writes, decodes the bytes in preflight, then decodes them
again on success. Measure large dumps and reuse the simulated state after
confirmed delivery. Keep prefix accounting on partial sends.

### 21. Client lifecycle and recording policy are scattered

[middy/_clients.py](../middy/_clients.py) spans 1,479 lines of configuration,
native startup, Python queues, callbacks, MPE, recording and teardown.
Input and Output duplicate worker command construction at lines 148 and 484.
_OutputState stores unused copies of channel and beat period at lines 761–762.
Remove those slots and centralize worker settings first.

Python record_item and [Rust Core::record_item](../crates/middy/src/input_recording.rs#L117)
independently emit stream, port and clock declarations and translate diagnostics.
Python stops on rejected port metadata while Rust caches the port anyway.
Share the record expansion policy or at least run identical rejection and
hot-plug cases through both APIs.

### 22. File names obscure ownership and error behavior

[src/files.rs](../src/files.rs) contains stream adapters, error conversion and
individual SMF/Clip bindings. [src/file_io.rs](../src/file_io.rs) owns the
unified API. The difference matters because their path writers respectively
truncate and create exclusively. Separate stream conversion from format
bindings and name the path-opening operations by overwrite policy.
Expand the dense one-line methods in the frozen macro invocations around
src/files.rs lines 187–237 so validation and field conversions are reviewable.

## Documentation that can lead users astray

### 23. The memory recording guide promises unlimited retention

[Python examples](../doc/examples.md#L839) and [README.ai.md](../README.ai.md#L239)
contradict [RecordingOptions](../crates/middy/src/input_api.rs#L122).
Memory start defaults to 128 total records including declarations and 8 MiB.
The duration shortcut raises the count to 65,536. Show how to size a capture,
inspect failure and retain the accepted prefix. Explain that the same names
on a file recorder bound queued work. A terminal discontinuity can add one
record beyond the admission limit.

### 24. The replay example assumes one clock while following all inputs

[Example 6](../doc/examples.md#L133) records every matching port. Each
[followed source](../crates/middy/src/transport/all.rs#L278) gets its own
clock. [The planner](../crates/middy/src/playback.rs#L131) rejects the second
unmapped clock, potentially after playing the first source's notes. Use one
snapshot for the basic example. Link to clock mapping for multi-input replay.

### 25. Dump examples save failed and unverified responses indiscriminately

[Example 8](../doc/examples.md#L188) creates a backup before discovery.
[The dump guide](../doc/sysex-dumps.md#L6) and
[Rust example](../doc/rust-examples.md#L526) also need a clear success policy.
[Capture::feed](../crates/middy/src/sysex/dumps.rs#L449) retains a message
even when validation fails. A timeout can leave an empty file or a plausible
prefix. Gate normal backup publication on verified completion. Show a separate
explicit decision for manual or unverified captures. Use one exact input
snapshot because matching child streams can otherwise contribute replies
from different devices.

### 26. The long guide teaches outdated names

[README.ai.md](../README.ai.md#L798) still uses Protocol.Ump and Ignore.
Its [routing example](../README.ai.md#L1103) passes protocol="midi1".
The current names are Encoding.Ump and encoding="bytes" in the corresponding
APIs. Remove obsolete filter advice and link to the maintained examples and
generated signatures instead of repeating parameter inventories.
[README.md](../README.md) spends its opening on authorship and relative release
dates. Lead with installation, supported platforms and the first working send.
Keep build and qualification detail in the contributor material.

## Verification scope

The safety and scheduling findings need deterministic fault injection or
controlled interleavings. No use-after-free was reproduced. Existing acceptance
of process-lifetime retention after failed teardown does not cover a backend
that incorrectly reports success. Physical checks remain in the
[qualification plan](qualification.md#open-gates).

## Additional work beyond the prompt

None.

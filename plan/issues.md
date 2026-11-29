# Middy code audit

Reviewed `0125b96` on 2026-11-29. The findings below come from tracing source
and checking the published package inventory. The scenarios describe proposed
regression tests. No new runtime or hardware tests were run.

## High priority

1. **A failed first write can leave a backup that reads as complete.** With
   the default `overwrite=False`, the shared Python and Rust path opens the
   final filename before consuming the source. A generator that yields one
   SysEx message and then raises leaves a valid-looking prefix. An empty
   capture leaves an empty file even though the call raises, and the reader
   recognizes an empty stream as SYX. Either file also prevents a normal
   retry at the same path. Stage new writes and publish them only on success
   using a no-replace operation. Test an empty capture, an exception after a
   complete message, and a competing creator of the destination. Existing
   tests cover preservation of an old backup with overwrite enabled.
   [Path writer](../crates/middy/src/file_io.rs#L58)
   · [Format detection](../crates/middy/src/file_io.rs#L304)
   · [Overwrite regression](../test/test_file_io.py#L73)

2. **The public 0.3.0 install cannot resolve its tuning dependency.** PyPI lists
   a CPython 3.13 macOS arm64 wheel and an sdist for middy. The wheel requires
   `ufor>=0.2.0`, and the public index only offers 0.1.0. The Git pin used by
   checkout tests does not satisfy a public install. After a compatible uFor
   wheel is available, verify installation on all release matrix targets and
   check that their wheels actually reach the package index. The release
   workflow uploads CI artifacts. Public wheel inventory needs its own check.
   [Middy index](https://pypi.org/simple/middy/)
   · [uFor index](https://pypi.org/simple/ufor/)
   · [Wheel-only workflow check](../.github/workflows/ci.yml#L171)

3. **Input hot-plug can exhaust capacity before releasing obsolete clients.**
   The follower opens additions before extracting removals. At the native
   client limit, replacing one visible endpoint with another can reject the
   new open while the removed connection still holds its slot. The error
   propagates out of reconciliation and closes the healthy sources too.
   Test replacement at capacity with a counted transport fixture. Retire
   removed sources before opening additions and decide how a single failed
   open should affect healthy inputs.
   [Reconciliation order](../crates/middy/src/transport/all.rs#L16)
   · [Follower error handling](../crates/middy/src/transport/all.rs#L375)
   · [Client capacity](../crates/middy/src/transport/worker.rs#L28)

4. **Ordinary output cleanup abandons later releases after the first failure.**
   Python single output, Rust single output, and grouped destinations each
   stop sending cleanup messages after the first error. A recoverable send
   failure can leave later notes held or sustain engaged even though transport
   disposal succeeds. The pinned MPE cleanup path already attempts all
   packets. Inject a failure on the first cleanup packet and check whether
   later releases and controller resets still reach an operational endpoint.
   Separately test a terminal connection failure so cleanup stays bounded.
   [Python close](../middy/_clients.py#L993)
   · [Rust close](../crates/middy/src/output.rs#L524)
   · [Grouped close](../crates/middy/src/output_group.rs#L13)
   · [Pinned cleanup](../crates/middy/src/output_group.rs#L121)

## Error handling, liveness, and resource limits

5. **A recorder writer panic looks like an indefinitely slow writer.** The
   Rust recorder detaches its writer thread. If a caller-provided writer
   panics in write or flush, the thread exits before publishing a terminal
   report or notifying waiters. Repeated stop calls can time out with a message
   saying the thread still owns resources. Exercise a Rust writer that panics
   after its header and one that panics at flush. Publish terminal failure on
   thread exit and keep an actually blocked writer distinguishable from a
   terminated one.
   [Writer thread](../crates/middy/src/recording.rs#L126)
   · [Stop and timeout](../crates/middy/src/recording.rs#L299)

6. **A grouped output can silently omit a selected destination.** An endpoint
   in the scanner snapshot can disappear before enumeration on its new
   client. The resulting `Ok(None)` leaves it out of both the destination
   list and the unavailable report. If another destination is open, a
   broadcast can return success despite selecting more endpoints than it
   reached. MPE pinning also accepts this reduced set. Pick a consistent
   policy for vanished endpoints and test a two-endpoint broadcast and MPE
   setup against a snapshot that changes between enumerations.
   [Open and refresh](../crates/middy/src/output_group.rs#L165)
   · [Pinning](../crates/middy/src/output_group.rs#L87)
   · [Broadcast result](../crates/middy/src/output_group.rs#L214)

7. **A stale device catalog has no inspectable age or failure status.** Once
   initialized, the scanner retains its last snapshot across retryable errors
   and logs the first failure in a run to stderr. A permanently failing
   enumeration can leave followers using unchanged data indefinitely.
   Applications cannot distinguish a fresh stable topology from stale data.
   Preserve retry behavior and expose last-success time and scan status.
   Test repeated failure after startup, a new subscriber during the outage,
   and a successful rescan after recovery.
   [Snapshot and retry loop](../crates/middy/src/transport/scanner.rs#L186)

8. **Memory recording admits records past the file recorder's limits.**
   The memory branch appends records without applying the payload, byte, or
   record admission limits used for file recording. Copying the result
   duplicates the retained record vector. This is documented as unbounded
   for Rust `Input.start(None)`, but it is easy to hit through a long
   duration capture, especially while multiple ports produce SysEx. Clarify
   where limits apply for both languages and assess an explicit total budget
   for memory capture. Test long traffic with limits small enough to exercise
   the boundary without allocating a large fixture.
   [Record admission](../crates/middy/src/recording.rs#L184)
   · [Record retrieval](../crates/middy/src/recording.rs#L79)
   · [Rust start contract](../crates/middy/src/input_api.rs#L191)

9. **A long session can accumulate unbounded work for output close.** Each
   unmatched Note On increments a per-note counter. Close emits one Note Off
   for every count, with no aggregate deadline. A sender that repeats Note On
   indefinitely across batches can build a large cleanup backlog despite the
   per-batch limits. Measure close duration with repeated same-key attacks.
   Any bound or coalescing rule needs to account for receivers that stack
   voices on the same key.
   [Held-note accounting](../crates/middy/src/output.rs#L1002)
   · [Cleanup expansion](../crates/middy/src/output.rs#L1073)

## API and maintenance

10. **File format support is asymmetric at the unified API.** The unified
    reader detects MIDI Clip and offers timed messages, but the unified writer
    has no Clip output. The low-level Clip writer expects the caller to
    construct framing and timing packets. That makes a unified read/edit/write
    workflow incomplete even when a caller preserves the original Clip
    entries. Define the simplest supported round trip and document the
    supported read and write modes together.
    [Reader dispatch](../crates/middy/src/file_io.rs#L304)
    · [Writer dispatch](../crates/middy/src/file_io.rs#L606)
    · [Clip writer](../crates/middy/src/clip.rs#L167)

11. **Playback orchestration duplicates decisions in Python and Rust.**
    The authored-note planner is shared, but Python's `Output._timeline`
    and Rust's `Output::send` still independently classify sources, skip
    metadata, check cancellation and schedule deadlines. `_clients.py` also
    owns port selection, transport lifetime, callback draining, and recording
    attachment. Before a structural split, add paired cases for empty
    sources, mixed timed/untimed inputs, and invalid later batches to pin
    down the observable behavior. Give shared playback policy a clear owner.
    [Python playback](../middy/_clients.py#L545)
    · [Rust playback](../crates/middy/src/output.rs#L340)
    · [Shared note planner](../crates/middy/src/sequence.rs#L230)

12. **Port selection names conceal three different operations.** `port`
    and `with_port` accept both substrings and glob patterns and follow matches
    over time. `select_port_index` instead requires a unique match, and
    `connect(snapshot)` selects a specific endpoint. Plain names can also
    contain pattern characters. Document the distinction in both API entry
    points, including omitted, empty, unmatched, and multiple selectors.
    Avoid adding another selector type until the actual user-facing
    ambiguity is identified.
    [Selection helper](../crates/middy/src/transport/selection.rs#L1)
    · [Port semantics](../README.ai.md#L63)

## Deferred platform checks

Qualify real-driver callback retirement, thread and handle pressure, service
failure, hot-plug recovery, and physical MIDI 1 and UMP on the target backends.
Retaining native state until process exit after a failed teardown is the
accepted contract. Simulated tests establish behavior within the fixture.
Track pending host and route checks in the [qualification plan](qualification.md#open-gates).

## Additional work beyond the prompt

None.

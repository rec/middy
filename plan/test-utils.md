# Testing applications that use middy

The first delivery for each language is documented in the
[testing guide](../doc/testing.md). The trace helper and high-level Rust output
injection are follow-up proposals.

## Python

Use ordinary pytest fixtures and assertions to test MIDI handling without a
device. Middy should supply the pieces that know about MIDI framing, timestamps
and transport failures. Application tests can supply their own callables and
use `unittest.mock` when they only need to check a call or raise an exception.
The proposals in this section are specific to Python.

### Inject dependencies where the application uses them

For code that consumes decoded messages, call the application's message handler
with a `messages.NoteOn` or a diagnostic. When testing the receive loop or wire
framing, give the application a `testing.Input` or its bound `receive` method.
Inject raw packets with an `events.Clock` and optional nanosecond timestamps.
`receive()` returns a message, a diagnostic or `None` immediately. An empty queue
doesn't establish that a MIDI device has disconnected. Keep a test of the idle
branch separate from a test of `fail()` and the resulting `midi.WorkerError`.
See the [Python test doubles](../middy/testing.pyi) for current signatures.

For output, accept a send callable or a small duck-typed object at the point
where the application emits a message. The application's composition code
supplies the real `Output.send`. A fixture can supply `testing.Output.send`
when it accepts the same single-message call. Use a function-scoped fixture
with `yield` inside the test output's context manager so every case starts with
empty queues and closes its own output. A `Protocol` is useful when the
application needs several methods and wants to type-check the common subset.

This example uses the current API. The assertion checks the bytes produced by
the application and the absence of a second packet.

```python
from middy import messages, testing


def play_middle_c(send):
    send(messages.NoteOn(note=60, velocity=100, channel=1))


def test_play_middle_c():
    with testing.Output() as output:
        play_middle_c(output.send)
    assert output.take_packet() == b"\x90\x3c\x64"
    assert output.take_packet() is None
```

If the code under test constructs a client, inject the factory. For existing
code with a hard-coded constructor, show `monkeypatch` on the name in the
application module and `create_autospec` for signature checks where useful.
For calls that use duration-bearing `Note` values, variadic batches, playback
options or `PlaybackReport`, use an application-owned fake or mock that honors
that call contract. `testing.Output.send` handles individual messages and
packets. Keep fixture setup local to each test, with no global port registry or
automatic patch of `middy` imports.

### Make packet assertions easier

Add `testing.Output.drain_packets()` returning a list of the currently retained
`bytes` or `midi.UmpPacket` values in send order. It consumes the same queue as
`take_packet()`, works after close or a send failure, and returns an empty list
when the queue is empty. It releases queue capacity and preserves the cumulative
attempt and acceptance counts. Tests can use plain list equality to catch
missing, extra and reordered packets, or use `snapshot()` for counters. Keep
the raw packets available for tests of SysEx fragments, compound commands and
UMP word width. For semantic tests use typed messages and assert timestamp,
stream or span explicitly when relevant. Message equality ignores provenance.

Document the two effects of `fail_next_send(accepted=...)` in a parametrized
test. The application sees `midi.SendError` in both cases. In one case the failed
packet is retained, and in the other the sink accepted nothing for that send.
Assert the application's observable response, such as stopping a sequence,
reporting uncertainty or asking for a reconnect. Simulated acceptance is
evidence about the test sink only. After an injected terminal failure use a
fresh output for the next connection.

### Feed recorded input one step at a time

Start with a fixture recipe that feeds packets from a short checked-in trace.
If several applications need the recipe, add a helper in `middy.testing` that
accepts a caller-owned iterable of `events.ReceivedPacket` values and a
`testing.Input`. Consume and inject one packet per step, returning the injection
outcome so the test can drain, hold back consumption or assert overflow. Use
the input's existing sequence and loss accounting. Keep clock descriptors and
signed timestamps from the trace, and use `lose()` separately for an explicit
gap. A decoded archive can drive a message handler directly. Raw traces are
needed to reproduce byte and UMP packet boundaries or malformed input.

For application timers, inject a time-reading callable backed by
`testing.ManualClock` and advance it explicitly in the test. Packet timestamps,
the test's current time and a live receive timeout serve different purposes.
Where an application needs real discovery, callback scheduling or driver
behavior, keep a separate software or hardware loopback test.

### First delivery

Publish the fixture and failure examples with `drain_packets()` as the first
Python addition. Verify bytes and UMP ordering, mixed take and drain calls,
repeat drains, regained capacity, and the two send failure outcomes. Include
one input example that checks a decoded message and a loss diagnostic. Run the
examples with an ordinary wheel and pytest, with no MIDI ports available.
Decide whether the trace feeder merits an API after the recipe has been used.

## Rust

Use ordinary `#[test]` functions with owned input values and explicit mutable
borrows. Start with the APIs that already let a caller provide an iterator,
clock or closure. Add a reusable clock where every downstream scheduler test
would otherwise have to implement the same trait. The Rust API can evolve
independently of the Python fixtures.

### Put the test seam at the operation

For a pure MIDI transformation, take a typed message and return the resulting
value. For a stateful consumer, call the handler with an `events::InputItem` or
pass an iterator of results for a finite input stream. To test a polling loop,
inject a receive closure returning `Result<Option<InputItem>, E>` so a test can
distinguish an empty poll, a loss diagnostic and an error. For a producer, accept an
`FnMut(MessageType) -> Result<(), E>` with the message type the application
actually emits. A closure can borrow a `Vec`, return an error on a chosen send,
or delegate to a packet sink. If several operations must share connection state,
an application-owned trait can express that contract. Implement it for a live
adapter and for the application's test double.

This example checks MIDI 1 encoding and packet handoff with the existing
[Rust test output](../crates/middy/src/testing.rs).

```rust
use middy::messages::PrimitiveMessage;
use middy::{testing, Encoding, NoteOn, Packet};

#[test]
fn captures_middle_c_on_channel_two() -> Result<(), Box<dyn std::error::Error>> {
    let mut output = testing::Output::new(Encoding::Bytes, 8, 1024)?;
    let note = NoteOn::new(60)?.with_velocity(100)?.with_channel(2)?;
    output.send(Packet::Bytes(note.encode()?))?;
    assert_eq!(output.take_packet(), Some(Packet::Bytes(vec![0x91, 60, 100])));
    assert_eq!(output.take_packet(), None);
    Ok(())
}
```

Use `testing::Input` for raw MIDI 1 fragments, UMP input and queue overflow.
Match on `InputItem::Message` and `InputItem::Diagnostic` so a test fails if the
fixture produces an unexpected diagnostic. Use `snapshot()` to distinguish
packet loss from decoded-event loss. The test output takes packets and returns
transport errors. The live `Output::send` accepts sequences and returns a
playback report. Choose the seam that covers the path the application uses.

### Supply a clock for playback tests

Add `testing::PlaybackTestClock`, implementing the existing
[`events::PlaybackClock`](../crates/middy/src/events.rs). Each test owns its
clock and chooses its initial time. A successful wait records the requested
deadline and moves the clock to the later of current time and that deadline.
Repeated deadlines stay visible in the history. Give the clock a read-only
view of completed waits and an explicit, checked `advance(Duration)` for
modeling work that takes time. If cancellation is already set, a wait returns
`Ok(false)` without advancing or recording a completed wait. The clock uses
nanosecond deadlines as required by the trait and never sleeps.

Document a test that calls `events::play` with an iterator of timestamped
payloads, a `PlaybackPlan`, the test clock and a transmit closure borrowing a
vector. For events due at 0, 0 and 20 ns with the clock starting at 7 ns,
assert the three requested deadlines, send order, and 7 ns maximum lateness.
Inject a send error on the second event and match `PlaybackCause::Send`.
Assert that the report counts only the first successful send and that no third
event was transmitted. For cancellation during a sequence, cancel from the
first send closure and check the report on return. An application can implement
`PlaybackClock` locally for special cases such as a failure inside a wait.

The published clock would work at the `events::play` seam. Covering the full
`Output::send_with` path would also require a packet sink seam. If downstream
tests need the high-level note scheduler, MPE cleanup or partial broadcast
errors, consider an explicitly constructed output with an owned clock and an
injected packet sink per destination. Exercise the normal high-level playback
code through it and preserve the original error and partial progress report.
Choose the public signature after a concrete use case establishes what must
be injectable. Keep port discovery and native workers outside this first
delivery.

### Test persisted captures with standard I/O traits

Document writing a capture with `archive::Writer` over a borrowed `Vec<u8>`.
After finishing and dropping the writer, read those bytes with `archive::Reader`
over `std::io::Cursor`. A checked-in fixture is useful for a regression that
depends on a particular on-disk input.
For a write failure, implement a small test-local `std::io::Write` that fails at
a chosen byte count. Check that the application propagates the error or marks
the result incomplete. Keep file or port simulation out of the crate when the
standard traits already expose what the test needs.

### First delivery

Ship the clock and a compiling Rust example for `events::play` with a send
closure. Move the relevant scheduler tests onto the published clock and verify
equal deadlines, late starts, checked time advancement, cancellation and send
failure. Run these tests with Cargo on the normal crate build, without native
port discovery. Document the existing packet and archive seams alongside them.

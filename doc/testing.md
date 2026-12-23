# Test a MIDI application without devices

## Python

Pass your application a send callable. Use the live output's `send` in the
application and `testing.Output.send` to run the same playback and cleanup code
against an in-memory destination. Both `testing.Input` and `testing.Output` default to MIDI 1 wire
bytes. Pass `encoding=midi.Encoding.Ump` to work with Universal MIDI Packets instead.

```python
from collections.abc import Callable, Iterator

import pytest

from middy import messages, testing


def play_middle_c(send: Callable[[messages.NoteOn], object]) -> None:
    send(messages.NoteOn(note=60, velocity=100, channel=1))


@pytest.fixture
def output() -> Iterator[testing.Output]:
    with testing.Output() as sink:
        yield sink


def test_play_middle_c(output: testing.Output) -> None:
    play_middle_c(output.send)
    assert output.drain_packets() == [b"\x90\x3c\x64"]
```

`drain_packets()` takes every retained packet in order. With UMP output the
list contains `midi.UmpPacket` values. You can drain after closing the output
or after a send failure, and `snapshot()` still reports cumulative attempts
and acceptances.

Add this test to the same module to check what the application does when a send
raises. The parameter selects whether the simulated sink accepted the packet
before reporting the failure.

```python
from middy import events, midi


@pytest.mark.parametrize("accepted", [False, True])
def test_send_failure(output: testing.Output, accepted: bool) -> None:
    output.fail_next_send(accepted=accepted)
    with pytest.raises(events.PlaybackError) as failure:
        play_middle_c(output.send)
    assert isinstance(failure.value.__cause__, midi.SendError)
    assert failure.value.report.sent_events == 0
    assert output.drain_packets() == ([b"\x90\x3c\x64"] if accepted else [])
```

To test a receive loop, pass in `testing.Input.receive`. Feed the input one
packet at a time and call the application's receive step between packets. A
trace fixture can hold `events.ReceivedPacket` values. Pass each value's
`packet`, `clock` and `timestamp_ns` to `inject()`.

```python
from middy import events


def test_input_reports_loss_after_a_message() -> None:
    clock = events.Clock(identity="keyboard", origin="test")
    with testing.Input(stream="keyboard") as source:
        assert source.inject(b"\x90\x3c\x64", clock=clock, timestamp_ns=20)
        assert source.receive() == messages.NoteOn(note=60, velocity=100, channel=1)
        source.lose(1)
        loss = source.receive()
        assert isinstance(loss, events.StreamDiagnostic)
        assert loss.lost == 1
        assert source.receive() is None
```

An empty `receive()` returns `None` immediately. Pass `cancel=token` to poll
with cancellation. In Rust, use `receive(None)?` or `receive(Some(&token))?`.
Cancellation leaves queued data in place.

The packet and event queues each hold up to 128 items and 8 MiB by default.
When the packet queue fills, `inject` returns false and the input reports
loss. If decoded events overflow their queue, you can read the accepted
prefix before the next poll reports a terminal resource error.

To test timers in application
code, pass a time-reading callable backed by `testing.ManualClock` and advance
it from the test. Playback advances the output's manual clock to each deadline
without sleeping.

```python
def test_timed_note(output: testing.Output) -> None:
    report = output.send(messages.Note("10 ms", 60, velocity=100))
    assert report.sent_events == 2
    assert output.clock.now_ns == 10_000_000
    assert output.drain_packets() == [b"\x90\x3c\x64", b"\x80\x3c\x00"]
```

Calling `close()` captures cleanup packets for held notes and tracked
controls, including in their original UMP groups.
`silence()` sends All Sound Off on channels 1 through 16. To select channels
on UMP output, use `silence([2, 4], group=3)`.

In both languages, pass test inputs and outputs directly to
`routing.run`, `inspection.run`, `tuning.query`, `ci.browse`,
`universal.identify` and `sysex.dump_sysex`. Inject replies before running
a query. The test input polls its queue immediately. Workflow deadlines
use elapsed time, independently of the test output's playback clock.
For an open-ended monitor or router, supply a duration or cancel it
when the test has received enough data.

## Rust

Use `testing::Input::new("keyboard")?` for the same defaults as
`testing.Input(stream="keyboard")`. Use `Input::with_limits` to choose
the encoding and queue sizes.

Pass a closure to the function that emits messages so a test can collect them
in a `Vec` or return an error on a chosen send. Use `testing::Input` and
`testing::Output` when the test also needs raw MIDI 1 or UMP packet handling,
bounded queues or simulated transport failures. The test output's `send`
and `send_with` run normal playback. The clock is available through `clock()`
and the captured packets through `drain_packets()`, including after `close()`.

```rust
use middy::messages::Note;
use middy::testing::Output;
use middy::transport::Packet;
use std::time::Duration;

let mut output = Output::new();
let report = output.send(Note::new(Duration::from_millis(10), 60)?.with_velocity(100)?)?;
assert_eq!(report.sent_events, 2);
assert_eq!(output.clock().now_ns(), 10_000_000);
assert_eq!(output.drain_packets(), [
    Packet::Bytes(vec![0x90, 60, 100]),
    Packet::Bytes(vec![0x80, 60, 0]),
]);
```

For low-level timestamped playback, pass a `testing::ManualClock` and a send
closure to `events::play`. The clock starts at zero by default, records each
successful wait in `deadlines_ns()`, and advances without sleeping. Assert the
deadlines and observed output order separately from the playback report. See the
[compiling playback example](../crates/middy/src/testing.rs) on `ManualClock`.
Use `silence()` for all channels, or `silence_with([2, 4], 3)` for selected
channels in UMP group 3.

For applications that store captures, use `archive::Writer` over a borrowed
`Vec<u8>` and `archive::Reader` over a `std::io::Cursor` of the resulting bytes.
A small test-local `std::io::Write` implementation can return an error at a
chosen byte count to test how your application reports a failed write.

# Test a MIDI application without devices

## Python

Pass your application a send callable. Use the live output's `send` in the
application and `testing.Output.send` in tests that emit individual MIDI messages
or raw packets. Both `testing.Input` and `testing.Output` default to MIDI 1 wire
bytes. Pass `encoding="ump"` to work with Universal MIDI Packets instead.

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
from middy import midi


@pytest.mark.parametrize("accepted", [False, True])
def test_send_failure(output: testing.Output, accepted: bool) -> None:
    output.fail_next_send(accepted=accepted)
    with pytest.raises(midi.SendError):
        play_middle_c(output.send)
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

An empty `receive()` returns `None` immediately. To test timers in application
code, pass a time-reading callable backed by `testing.ManualClock` and advance
it from the test. For a test that only checks calls to the high-level live
output, use `unittest.mock`. The in-memory test output accepts individual
messages and packets. Timed notes and sequence playback use the live output's
broader call contract.

## Rust

Pass a closure to the function that emits messages so a test can collect them
in a `Vec` or return an error on a chosen send. Use `testing::Input` and
`testing::Output` when the test also needs raw MIDI 1 or UMP packet handling,
bounded queues or simulated transport failures.

For timestamped playback, pass a `testing::PlaybackTestClock` and a send
closure to `events::play`. The clock starts at zero by default, records each
successful wait in `deadlines_ns()`, and advances without sleeping. Assert the
deadlines and observed output order separately from the playback report. See the
[compiling playback example](../crates/middy/src/testing.rs) on `PlaybackTestClock`.

For applications that store captures, use `archive::Writer` over a borrowed
`Vec<u8>` and `archive::Reader` over a `std::io::Cursor` of the resulting bytes.
A small test-local `std::io::Write` implementation can return an error at a
chosen byte count to test how your application reports a failed write.

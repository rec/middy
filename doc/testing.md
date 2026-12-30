# Test a MIDI application without devices

## Python

The following examples form one pytest module. Save them together and run
`python -m pytest` in that directory.

Accept a `PlaybackOutput` in your playback function. The caller supplies an
`Output` for live playback or a `testing.Output` to capture packets in memory.
Both `testing.Input` and `testing.Output` default to MIDI 1 wire
bytes. Pass `encoding=midi.Encoding.Ump` to work with Universal MIDI Packets instead.

```python
from collections.abc import Iterator

import pytest

from middy import PlaybackOutput, messages, testing


def play_middle_c(output: PlaybackOutput) -> None:
    output.send(messages.NoteOn(note=60, velocity=100, channel=1))


@pytest.fixture
def output() -> Iterator[testing.Output]:
    with testing.Output() as sink:
        yield sink


def test_play_middle_c(output: testing.Output) -> None:
    play_middle_c(output)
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
        play_middle_c(output)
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

Test inputs accept the same timeouts as live inputs. They always poll
immediately, even with a positive timeout. An empty queue returns `None`.
No manual clock advances. Pass `cancel=token` in Python or
`receive(None, Some(&token))?` in Rust. Cancellation leaves queued data in place.

Use `source.batches()` in Python or `source.batches(128)?` in Rust to read
bounded groups of messages. Iteration ends once the simulated queue is empty.

The packet and event queues each hold up to 128 items and 8 MiB by default.
When the packet queue fills, `inject` returns false and the input reports
loss. If decoded events overflow their queue, you can read the accepted
prefix before the next poll reports a terminal resource error.

To test timers in application code, pass a time-reading callable backed by `testing.ManualClock` and advance
it from the test. Playback advances the output's manual clock to each deadline
without sleeping.

```python
def test_timed_note(output: testing.Output) -> None:
    report = output.send(messages.NoteOnOff("10 ms", 60, velocity=100))
    assert report.sent_events == 2
    assert output.clock.now_ns == 10_000_000
    assert output.drain_packets() == [b"\x90\x3c\x64", b"\x80\x3c\x00"]
```

Calling `close()` captures cleanup packets for held notes and tracked
controls, including in their original UMP groups.
`silence()` sends All Sound Off on channels 1 through 16 in UMP group 1
or on the MIDI 1 byte connection. To select channels
on UMP output, use `silence([2, 4], group=3)`.

## Test a workflow

In both languages, pass test inputs and outputs directly to
`routing.run`, `inspection.run`, `tuning.query`, `ci.browse`,
`universal.identify` and `sysex.dump_sysex`.

For a tuning query, inject a matching reply before calling `tuning.query`.
A MIDI tuning dump has no transaction ID, so a matching queued reply
counts. On a live instrument, start with a fresh input if an earlier reply
could be mistaken for this one.

Identity discovery and SysEx capture discard queued traffic before sending
a request or starting a manual capture. A preloaded reply will be ignored.
Use an empty test input to exercise the timeout path. To simulate a reply
in Rust, implement the [workflow traits](../crates/middy/src/drivers.rs)
and have the sender queue the reply when it receives the request.

The test input polls its queue immediately. Workflow deadlines
use elapsed time, independently of the test output's playback clock.
For an open-ended monitor or router, supply a duration or cancel it
when the test has received enough data.

## Rust

Use `testing::Input::new("keyboard")?` for the same defaults as
`testing.Input(stream="keyboard")`. Use `Input::with_limits` to choose
the encoding and queue sizes.

The same receive step can run against a live input or an injected packet.
Here the application accepts any `drivers::Receiver`.

```rust
use middy::{
    drivers::Receiver,
    events::{Clock, InputItem, Payload},
    messages::AnyMessage,
    midi, testing::Input, transport::Packet,
};
use std::time::Duration;

fn poll(source: &mut impl Receiver) -> midi::Result<Option<InputItem>> {
    source.receive(Duration::ZERO)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let clock = Clock::new("keyboard".into(), 1, 1_000_000_000, "test".into(), None)?;
    let mut source = Input::new("keyboard")?;
    assert!(source.inject(Packet::Bytes(vec![0x90, 60, 100]), clock, Some(20))?);
    let Some(InputItem::Message(message)) = poll(&mut source)? else {
        panic!("expected a note");
    };
    assert!(matches!(*message, Payload::Message(AnyMessage::NoteOn(_))));
    source.lose(1)?;
    let Some(InputItem::Diagnostic(loss)) = poll(&mut source)? else {
        panic!("expected packet loss");
    };
    assert_eq!(loss.lost, 1);
    assert!(poll(&mut source)?.is_none());
    Ok(())
}
```

Accept `&mut impl PlaybackOutput` so the same function can send through a
live `Output` or a `testing::Output`. The caller owns the output.
The test output's `send` and `send_with` run normal playback. Read the
clock through `clock()` and retrieve captured packets through
`drain_packets()`, including after `close()`.

```rust
use middy::events::PlaybackReport;
use middy::transport::Packet;
use middy::{NoteOnOff, PlaybackOutput, testing};
use std::time::Duration;

fn play_middle_c(
    output: &mut impl PlaybackOutput,
) -> Result<PlaybackReport, Box<dyn std::error::Error>> {
    let note = NoteOnOff::new(Duration::from_millis(10), 60)?.with_velocity(100)?;
    Ok(output.send(note)?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut output = testing::Output::new();
    let report = play_middle_c(&mut output)?;
    assert_eq!(report.sent_events, 2);
    assert_eq!(output.clock().now_ns(), 10_000_000);
    assert_eq!(output.drain_packets(), [
        Packet::Bytes(vec![0x90, 60, 100]),
        Packet::Bytes(vec![0x80, 60, 0]),
    ]);
    Ok(())
}
```

For low-level timestamped playback, pass a `testing::ManualClock` and a send
closure to `events::play`. The clock starts at zero by default, records each
successful wait in `deadlines_ns()`, and advances without sleeping. Assert the
deadlines and observed output order separately from the playback report. See the
[playback example in the testing reference](api/testing.md).
Use `silence()` for all channels (UMP group 1), or `silence_with([2, 4], 3)` for selected
channels in UMP group 3.

For applications that store captures, use `archive::Writer` over a borrowed
`Vec<u8>` and `archive::Reader` over a `std::io::Cursor` of the resulting bytes.
A small test-local `std::io::Write` implementation can return an error at a
chosen byte count to test how your application reports a failed write.

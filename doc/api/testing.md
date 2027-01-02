# testing

Exercise input and playback in memory without MIDI devices, threads or
real-time waits. The caller supplies packets and controls the clock.

```python
import middy as md

clock = md.testing.ManualClock()
clock.advance(500)
assert clock.now_ns == 500
```

- `ManualClock` A clock that advances without sleeping and records successful waits. Clones share time and wait history.

```rust
use middy::events::{play, Cancellation, Clock, Payload, PlaybackPlan, Timestamp};
use middy::messages::{Message, NoteOn, ValueError};
use middy::testing::ManualClock;
use std::io;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source_clock = Clock::new("test".into(), 1, 1_000_000_000, "manual".into(), None)?;
    let timestamp = |ticks| Timestamp {
        ticks,
        clock: source_clock.clone(),
    };
    let plan = PlaybackPlan::new(timestamp(100), vec![], false)?;
    let event = |note, ticks| -> Result<Payload, ValueError> {
        let note = NoteOn::new(note)?
            .with_channel(1)?
            .with_timestamp(timestamp(ticks))?;
        Ok(note.into())
    };
    let expected = [event(60, 100)?, event(62, 100)?, event(64, 120)?];
    let input = expected.iter().cloned().map(Ok);
    let mut clock = ManualClock::new(7);
    let mut sent = Vec::new();
    let report = play(
        input,
        plan,
        &mut clock,
        &Cancellation::default(),
        |item| {
            sent.push(item.clone());
            Ok::<_, io::Error>(())
        },
        false,
    )?;
    assert_eq!(sent, expected);
    assert_eq!(clock.deadlines_ns(), &[7, 7, 27]);
    assert_eq!(report.max_lateness_ns, 0);
    Ok(())
}
```

- `Input` A bounded input queue with packet injection and simulated loss.

```python
import middy as md

with md.testing.Input(stream='keys') as source:
    clock = md.Clock(identity='test')
    source.inject(bytes.fromhex('90 3C 5A'), clock=clock)
    assert source.receive() == md.NoteOn('C4', 90, channel=1)
```

- `Input.encoding` Wire encoding of injected packets.
- `Input.items` Yield messages and stream diagnostics until the queue is empty. Ordinary iteration yields messages only. Queued items precede a terminal failure.

<!-- python -->
Each new iterator reports the terminal error after any remaining messages.
Read input.failure to inspect the error without consuming an item.

<!-- rust -->
Ordinary iteration reports a terminal error once and then ends. Use
input.failure() to inspect the error again.

- `Input.forward_to` Forward queued messages using the same filters and defaults as a live input. Supply a duration or cancellation token. An empty queue keeps polling until the route stops.
- `InputReport` Current queue usage, loss counters and terminal state of a test input.
- `Output` Run normal playback with manual time and an in-memory packet sink.

```python
import middy as md

with md.testing.Output() as output:
    output.send(md.TimedNote(0.5, 'C4'))
    assert output.clock.now_ns == 500_000_000
    assert output.take_packet() == bytes.fromhex('90 3C 5A')
```

- `OutputReport` Send attempts, accepted packets and remaining output queue usage.
- `Output.packet_limit` Maximum number of retained output packets.
- `Output.byte_limit` Maximum number of bytes retained in the output queue.
- `now_ns` Current value of the manual clock in nanoseconds.
- `deadlines_ns` Requested playback deadlines in nanoseconds, in call order.
- `advance` Move forward by the given nanoseconds. Overflow leaves the clock unchanged.
- `inject` Offer a raw packet in the configured encoding and report acceptance. Malformed or partial messages are allowed.
- `receive` Poll immediately, even for a positive timeout. Cancellation consumes nothing. On overflow, the accepted prefix precedes a terminal resource error.
- `Input.batches` Yield ready messages in bounded groups, skipping stream diagnostics. Iteration ends when the queue is empty and reports a terminal failure after the accepted messages.
- `lose` Simulate a gap of the given number of packets.
- `fail` Simulate a terminal input failure with the supplied reason.
- `clock` Manual clock used to schedule test playback.
- `fail_next_send` Make the next send fail, optionally simulating acceptance before failure.

After a failure, check snapshot() for attempted and accepted sends
before deciding whether a retry could duplicate a message.

- `take_packet` Remove the oldest retained packet, if any.
- `drain_packets` Remove and return all retained packets in send order, even after close.
- `queued_bytes` Bytes currently held in the queue.
- `queued_events` Decoded events waiting to be received.
- `queued_packets` Raw packets currently retained.
- `dropped_events` Decoded events lost before delivery.
- `next_sequence` Sequence number to assign to the next packet.
- `attempts` Number of attempted sends, including failures.
- `accepted` Packets accepted by the sink, including those accepted before a simulated failure.
- `Input.close` Stop accepting new traffic and retain the final report.

## Rust API

- `Output.new` Create an in-memory MIDI 1 sink with default queue limits.
- `with_limits` Bound queue capacity and memory use.
- `with_clock` Select the manual clock used for playback.
- `send` Run normal scheduling and capture the resulting packets in memory.
- `send_with` Capture playback using options specific to this call.
- `silence` Send All Sound Off for all channels.
- `silence_with` Send All Sound Off for the supplied channels.
- `set_bpm` Change the tempo for subsequent beat durations.
- `clear_bpm` Clear this output's tempo so it inherits the global tempo or 120 BPM.
- `argument.bpm` Tempo in beats per minute. Omit or pass None to use the global tempo or 120 BPM.
- `with_sequence_event_limit` Limit the number of playback items.
- `with_sequence_byte_limit` Limit the bytes retained for playback.
- `fail_next_send_with` Configure how the simulated send should fail.

## Python arguments

- `argument.timestamp_ns` Arrival time in nanoseconds, if known.
- `argument.Input.inject.clock` Source clock for the injected packet.
- `argument.accepted` Set True to simulate an error after the packet was accepted.
- `argument.Input.receive.timeout` Polls immediately even if a positive timeout is supplied.
- `argument.Input.batches.max_items` Positive maximum number of messages per batch. The default is 128.

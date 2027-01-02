# events

Associate MIDI data with its source and clock. A timestamp counts ticks
on a particular clock. Use an explicit mapping to compare different clocks.

## Clock

Define the length of one tick as a fraction of a second. The resolution
describes what the clock can distinguish.

<!-- python -->
In Python, the default tick is one nanosecond.

```python
import middy as md

clock = md.Clock(identity="take", tick_denominator=1000)
stamp = md.Timestamp(ticks=500, clock=clock)
assert stamp.seconds.numerator == 1
assert stamp.seconds.denominator == 2
```

## Time and provenance

- `Timestamp` A count of ticks measured on one clock.

```python
import middy as md

clock = md.Clock(identity='recorder', tick_denominator=1000)
stamp = md.Timestamp(ticks=750, clock=clock)
assert stamp.seconds.numerator == 3 and stamp.seconds.denominator == 4
```

- `PortInfo` Description of a source that can outlive the connection.
- `PortInfo.from_port` Copy a port description with a fresh identity for this use.
- `Clock.backend` Backend recorded with the clock. A saved clock may name a backend newer than the reader.
- `SourceSpan` Inclusive range of packets that contributed to a decoded message.
- `Rational` An exact fraction reduced to lowest terms.
- `identity` Identifier that distinguishes this clock or source from others.
- `Clock.origin` Description of the instant represented by tick zero.
- `mode` Timestamp convention selected on the transport.
- `tick_numerator` Numerator of the tick duration in seconds.
- `tick_denominator` Denominator of the tick duration in seconds.
- `resolution_ns` Clock resolution in whole nanoseconds when exactly representable.
- `resolution_ticks` Smallest distinguishable interval in ticks, when known.
- `ticks` Number of clock ticks from the origin.
- `seconds` Exact elapsed time in seconds from the clock origin.
- `numerator` Signed numerator of the reduced fraction.
- `denominator` Positive denominator of the reduced fraction.
- `round` Return an integer and the rounding error. Fractional input requires permission to round.
- `first_packet` Sequence number of the first contributing packet.
- `last_packet` Sequence number of the last contributing packet.

## Receiving data

- `ReceivedPacket` Raw bytes or UMP words with their clock and optional arrival metadata.
- `PacketDecoder` Incrementally decode packets from a single stream using its wire encoding.
- `StreamDiagnostic` Report a decoding problem or loss of input on a stream.
- `Observation` An interpreted value with the source range that produced it.
- `packet` Raw MIDI bytes or a single Universal MIDI Packet.
- `StreamDiagnostic.packet` Packet index associated with this diagnostic.
- `sequence` Packet's position in admission order, if supplied.
- `timestamp_ns` Packet time in nanoseconds on the supplied clock, when available.
- `kind` Category of the stream problem.
- `loss` Record missing packets and return a diagnostic for the gap.
- `pending` Whether decoding still needs more input to complete a message.
- `finish` Return any final items and report partial messages.
- `value` Interpreted result produced by the observer.

## Scheduling playback

- `with_gap` Yield each untimestamped item followed by a delay, including the last.

Python raises ValueError when the iterator reaches a timestamped message.
Rust keeps the iterator generic and checks timestamps when playback consumes
it. Both reject the sequence before sending any of its messages.

```python
import middy as md

messages = [md.Start(), md.Stop()]
sequence = list(md.events.with_gap(messages, '10 ms'))
assert len(sequence) == 4 and isinstance(sequence[-1], md.Rest)
```

- `Cancellation` Share a cancellation request between a caller and a running operation.

```python
import middy as md

cancel = md.Cancellation()
cancel.cancel()
with md.testing.Output() as output:
    report = output.send(md.TimedNote(1, 'C4'), cancel=cancel)
    assert report.cancelled and report.sent_events == 0
```

- `wait_for` Return true if the wait finishes without cancellation. Return false if already cancelled or cancelled during the wait.
- `ClockMapping` Convert source time to target time by scaling it and adding an offset.
- `source` Clock whose timestamps are being converted.
- `target` Clock used for the result.
- `rate` Factor applied to elapsed source time.
- `offset` Time added after scaling the source time.
- `uncertainty` Estimated uncertainty of the clock conversion, when known.
- `map_time` Convert a source timestamp to exact seconds on the target clock.
- `PlannedEvent` Delay and rounding error for one scheduled event.
- `PlaybackPlan` Calculate event deadlines relative to an origin using explicit clock mappings.

Choose the first timestamp as the origin to start immediately, or
an earlier timestamp to keep an initial delay. Supply a ClockMapping
for events measured on another clock.

```python
import middy as md

clock = md.Clock(identity='take', tick_denominator=1000)
plan = md.events.PlaybackPlan(origin=md.Timestamp(ticks=100, clock=clock))
attack = md.NoteOn('C4').replace(timestamp=md.Timestamp(ticks=350, clock=clock))
assert plan.deadline(attack).delay_ns == 250_000_000
```

- `deadline` Resolve the timestamp of a message into a delay from the plan origin.
- `delay_ns` Scheduled offset from the playback origin in nanoseconds.
- `rounding_error_ns` Exact rounding error from using a whole number of nanoseconds.
- `PlaybackReport` Progress and timing measurements for one playback operation.
- `PlaybackError` Playback stopped with an error. Inspect the report for progress before the failure.
- `lateness` Distribution of missed deadline times when metrics are enabled.
- `max_lateness_ns` Largest delay past a scheduled deadline in nanoseconds.
- `rounded_events` Number of deadlines rounded to whole nanoseconds.
- `sent_events` Number of events successfully sent.
- `buffered_events` Immediate messages queued by this call for later delivery. Excluded from sent_events.
- `dropped_events` Immediate messages discarded by this call because their replay window was zero or expired.
- `uncertain_events` Immediate messages with unknown or partial delivery. Middy never replays them.

## Rust API

- `ObservationValue` A typed interpretation or a break in observation history.
- `Control` Interpreted controller or parameter activity.
- `Velocity` Interpreted note velocity.
- `Mpe` Member channel expression.
- `Timecode` Assembled timecode or a timecode diagnostic.
- `Tuning` MIDI Tuning Standard observation.
- `Ump` Universal MIDI Packet data or assembly result.
- `Boundary` A break that invalidates earlier interpretation state.
- `View` Interpret input incrementally and discard state at stream boundaries.
- `Item` An input value in a sequence with explicit waits.
- `Rest` A delay inserted between values or after the final value.
- `Clock.new` Define the tick duration, clock identity, origin and optional resolution.
- `Clock.validate_packet_time` Check that a received packet can use this clock and optional timestamp. The clock must identify a native backend and count nanoseconds. Pass None when timestamps are disabled.
- `with_transport` Associate this clock with a backend and timestamp policy.
- `validate` Check consistency of the event data and its source information.
- `Payload` A message, UMP packet value or compound command.
- `Command` A command that can expand into primitive messages.
- `Rational.new` Reduce a ratio with a nonzero denominator.
- `checked_add` Add two fractions and report arithmetic overflow.
- `checked_sub` Subtract another fraction and report arithmetic overflow.
- `multiply` Scale the fraction by a checked ratio.
- `PortInfo.new` Store a port description independently of a discovery snapshot.
- `StreamDiagnosticKind` Classify packet loss, malformed data or a change of time base.
- `Loss` One or more packets were lost.
- `Malformed` The input contains invalid MIDI data.
- `ClockChange` The source changed its timestamp clock.
- `Truncated` A partial message remained at the end of input.
- `InputItem` A musical payload or a stream diagnostic.
- `PacketDecoder.new` Select the stream, packet encoding and SysEx limit.
- `PacketDecoder.skip_lost_packets` Report a loss, discard any partial message and advance the expected packet sequence by the number lost. Use this when the missing packets occupied sequence numbers. Calling loss alone leaves the expected sequence unchanged.
- `with_port` Include the port description in decoded messages.
- `ClockMapping.new` Relate two clocks with an exact rate and offset.
- `map` Convert a timestamp to exact seconds on the destination clock.
- `PlaybackPlan.new` Set the origin, clock mappings and deadline rounding policy.
- `PlaybackClock` Provide a monotonic time source and cancellable waits for playback.
- `now_ns` Read the current playback time in nanoseconds.
- `wait_until` Wait until the deadline or cancellation and report whether playback should continue.
- `MonotonicClock` Elapsed time measured using the system monotonic clock.
- `PlaybackCause` Distinguish source, transmission and cleanup failures.
- `Source` Input iteration or planning failed.
- `Send` The output rejected a scheduled event.
- `Cleanup` Cleanup failed after playback stopped.
- `error` Failure reported by cleanup.
- `trigger` Original failure that led to cleanup, if any.
- `report` Progress recorded before the failure.
- `play` Schedule events relative to the supplied clock's time when playback begins. Return delivery progress.

## Python arguments

- `argument.mappings` Clock mappings that convert incoming timestamps to the origin clock.
- `argument.PlaybackPlan.allow_rounding` Permit rounding a deadline to the nearest whole nanosecond.

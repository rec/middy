# inspection

Inspect recorded or live MIDI traffic. If reading fails, counts cover
the verified prefix. Check completion before comparing totals.
Completion alone says nothing about lost traffic or whether replay is safe.

## run

Run a fresh monitor without closing its input. Open the input first.
If it follows ports, exactly one port must match when monitoring starts.
Silent ports count. The monitor uses that port's stream and clock.
The optional callback receives typed entries including loss
notifications. Callbacks must not reenter the monitor.

Known loss resets interpretation and monitoring continues. Terminal
failures raise an error. Take a snapshot to inspect progress afterward.

<!-- python -->
Returns

    A MonitorReport. Compare the number of messages that passed the
    filters with any loss reported by the input.

See also

    Monitor.feed, Monitor.snapshot, inspect_file

## Live monitoring

- `Monitor` Filter incoming traffic and optionally retain interpretations and timing metrics.
- `MonitorEntry` One message, diagnostic or transport loss update. The monitor keeps no payload history.
- `MonitorReport` Inspection results with filter counts, loss and delivery measurements.
- `Observer` Accumulate an inspection report from caller-supplied input.
- `Monitor.feed` Process one item and return an entry when it passes the monitor filters.
- `Observer.feed` Add one message or diagnostic to the inspection totals.
- `observe_drops` Supply the cumulative transport drop count and report changes.
- `loss_counter_changed` Break observation history without adding asynchronous losses to potentially overlapping sequence gaps.
- `channel_states` Read note observations for one source, group and channel.
- `kind` Category of this entry or timing problem.
- `message` Message that passed the filter, when present.
- `diagnostic` Input diagnostic associated with this entry.
- `transport_drop_total` Cumulative packet loss reported by the transport.
- `observations` Interpretations produced by this input item.
- `note_state` Note and pedal counts observed up to this point.
- `MonitorReport.inspection` Inspection totals for the monitored traffic.
- `filtered` Input items excluded by the monitor's filters.
- `diagnostics` Number of stream diagnostics encountered.
- `transport_drops` Packet losses reported by the transport.
- `interrupted` Whether monitoring was interrupted before normal completion.
- `delivery` Interarrival measurements when metrics are enabled.

## Records and timing

- `inspect_file` Read a file and summarize its records, message types, timing and losses.

```python
import middy as md

md.write([md.SysEx(bytes([125, 1]))], 'patch.syx')
report = md.inspection.inspect_file('patch.syx', format='syx')
assert report.complete and report.records == 1
```

Read the completion flag and any failure before relying on the counts.

- `Report` Counts and bounded timing details for the observed input.
- `TimingSegment` Timing statistics for one continuous portion of a source's history.
- `TimingDiagnostic` Timing problem associated with a source and record position.
- `source_counts` Record counts grouped by source.
- `message_counts` Message counts grouped by type.
- `timing_segments` Retained continuous timing intervals by source.
- `timing_diagnostics` Retained problems in timestamp order or continuity.
- `timestamp_regressions` Number of backward timestamp steps across segments.
- `omitted_segments` Timing segments beyond the detail limit.
- `clocks` Clock declarations encountered.
- `streams` Stream declarations encountered.
- `smf_header` Standard MIDI File header, when present.
- `track_records` Record counts by track number.
- `gap_records` Count of explicit loss records.
- `lost_events` Total loss reported by gaps.
- `discontinuities` Explicit breaks in stream continuity.
- `untimed_events` Events without a timestamp.
- `opaque_records` Records with uninterpreted payloads.
- `source` Source stream associated with this timing observation.
- `clock_identity` Clock used by this segment, when known.
- `number` Segment identifier within the timing history.
- `events` Events counted in this segment.
- `untimed` Segment events without a timestamp.
- `first` First timestamp observed in ticks.
- `last` Last timestamp observed in ticks.
- `minimum` Smallest timestamp in ticks.
- `maximum` Largest timestamp in ticks.
- `regressions` Backward timestamp steps within the segment.
- `record` Record position where the problem was detected, when available.
- `Difference.record` Zero-based record position. An absent position identifies the SMF header.

## Comparing files

- `compare_files` Compare records from two sources and retain a bounded set of differences.

```python
import middy as md

patch = md.SysEx(bytes([125, 1]))
md.write([patch], 'original.syx')
md.write([patch], 'copy.syx')
comparison = md.inspection.compare_files(
    'original.syx', 'copy.syx', format='syx'
)
assert comparison.equal
```

- `ComparisonReport` Comparison outcome with separate completion and failure details for each file.
- `Difference` Location and explanation of one mismatch.
- `equal` Whether the inputs compared equal under the selected rules.
- `left_complete` Whether the first source completed successfully.
- `right_complete` Whether the second source completed successfully.
- `left_failure` Error encountered while reading the first source, if any.
- `right_failure` Error encountered while reading the second source, if any.
- `left_records` Records read from the first source.
- `right_records` Records read from the second source.
- `differences` Total mismatches, including those beyond the example limit.
- `examples` Retained sample differences.

## run_with

Run a fresh monitor with an explicit clock and cancellation token.
The clock measures elapsed time and delivery metrics. It must advance
for a duration limit to take effect. Event timestamps keep their source
clock. As in [run], a receiver that follows ports must have exactly one
matching port at startup, including silent ports. The callback may cancel
the run but must not reenter the monitor.

Stop after the first entry without waiting for a timeout.

```rust
use middy::{events, inspection, testing, Packet};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = events::Clock::new("keys".into(), 1, 1_000_000_000, "manual".into(), None)?;
    let mut input = testing::Input::new("keys")?;
    input.inject(Packet::Bytes(vec![0x90, 60, 100]), source.clone(), None)?;
    let mut monitor = inspection::Monitor::new("keys".into(), source, Default::default())?;
    let cancel = events::Cancellation::default();
    let report = inspection::run_with(
        &mut monitor,
        &mut input,
        |_| {
            cancel.cancel();
            Ok(())
        },
        &mut testing::ManualClock::new(0),
        None,
        &cancel,
        false,
    )?;
    assert_eq!(report.inspection.records(), 1);
    Ok(())
}
```

## Rust API

- `Format` Source format used for inspection and comparison.
- `Archive` A middy capture with stream descriptors.
- `Smf` A Standard MIDI File with track and tick positions.
- `Syx` A sequence of System Exclusive messages.
- `Clip` A MIDI Clip packet stream.
- `ComparisonOptions` Timing tolerance, clock mapping and detail limits for comparing records.
- `clock_map` Correspondence between clock identities in the two sources.
- `ignore_timestamps` Exclude timestamp differences from the comparison.
- `tick_tolerance` Maximum permitted difference in tick positions.
- `compare` Compare two readable streams using a known format and comparison options.
- `Monitor.new` Configure filtering and retained detail before receiving live input.
- `Observer.new` Begin accumulating observations with the specified limits.
- `types` Message kinds to include in monitoring.
- `LossCounter` Change in cumulative transport loss.

## Python arguments

- `argument.format` Choose 'archive', 'smf', 'syx' or 'clip' to match the input.
- `argument.callback` Function called for each monitor entry. Keep it short and do not reenter the monitor.
- `argument.source_map` Match stream identifiers in the left archive to identifiers in the right archive.

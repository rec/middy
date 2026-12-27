# metrics

Measure delivery intervals and queue pressure without storing each sample.

- `Distribution` Snapshot of a histogram with nanosecond bounds and one overflow bucket.
- `Histogram` Accumulate a fixed-size distribution of durations in nanoseconds.

```python
import middy as md

intervals = md.metrics.Histogram()
intervals.observe(1000)
intervals.observe(2000)
report = intervals.snapshot()
assert report.count == 2 and report.maximum_ns == 2000
```

- `Histogram.observe` Add one duration in nanoseconds to the histogram.
- `Pressure` Admission counts and peak reservations for a bounded recorder.
- `DeliveryReport` Event count and interarrival times over the observation period.
- `Delivery` Track delivery times relative to a starting time in nanoseconds.
- `Delivery.observe` Record the arrival of an event on the same clock as the start time.
- `accepted_records` Records admitted by the recorder.
- `capacity_rejections` Records refused because a capacity limit was reached.
- `peak_reserved_records` Largest number of records reserved simultaneously.
- `peak_reserved_bytes` Largest number of bytes reserved simultaneously.
- `buckets` Sample counts in increasing duration order, ending with overflow.
- `upper_bounds_ns` Upper bounds for the finite buckets in nanoseconds.
- `count` Number of duration samples.
- `sum_ns` Sum of all sample durations in nanoseconds.
- `minimum_ns` Shortest observed duration, absent for an empty histogram.
- `maximum_ns` Longest observed duration, absent for an empty histogram.
- `elapsed_ns` Time in nanoseconds from the start to the snapshot.
- `events` Number of arrivals observed.
- `intervals` Distribution of time between consecutive arrivals.

## Rust API

- `UPPER_BOUNDS_NS` Inclusive upper bounds for the finite histogram buckets in nanoseconds.
- `Delivery.new` Begin measuring arrivals at the given clock reading in nanoseconds.

## Python arguments

- `argument.start_ns` Beginning of the measurement interval in nanoseconds.

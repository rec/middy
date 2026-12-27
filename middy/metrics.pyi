"""Measure delivery intervals and queue pressure without storing each sample."""

class Distribution:
    """Snapshot of a histogram with nanosecond bounds and one overflow
    bucket.
    """
    @property
    def count(self) -> int:
        """Number of duration samples."""
    @property
    def sum_ns(self) -> int:
        """Sum of all sample durations in nanoseconds."""
    @property
    def minimum_ns(self) -> int | None:
        """Shortest observed duration, absent for an empty histogram."""
    @property
    def maximum_ns(self) -> int | None:
        """Longest observed duration, absent for an empty histogram."""
    @property
    def upper_bounds_ns(self) -> list[int]:
        """Upper bounds for the finite buckets in nanoseconds."""
    @property
    def buckets(self) -> list[int]:
        """Sample counts in increasing duration order, ending with overflow."""

class Histogram:
    """Accumulate a fixed-size distribution of durations in nanoseconds.

    >>> import middy as md

    >>> intervals = md.metrics.Histogram()
    >>> intervals.observe(1000)
    >>> intervals.observe(2000)
    >>> report = intervals.snapshot()
    >>> assert report.count == 2 and report.maximum_ns == 2000
    """
    def __init__(self) -> None: ...
    def observe(self, nanoseconds: int | str) -> None:
        """Add one duration in nanoseconds to the histogram."""
    def snapshot(self) -> Distribution:
        """Return the current observations without clearing them."""

class Pressure:
    """Admission counts and peak reservations for a bounded recorder."""
    @property
    def accepted_records(self) -> int:
        """Records admitted by the recorder."""
    @property
    def capacity_rejections(self) -> int:
        """Records refused because a capacity limit was reached."""
    @property
    def peak_reserved_records(self) -> int:
        """Largest number of records reserved simultaneously."""
    @property
    def peak_reserved_bytes(self) -> int:
        """Largest number of bytes reserved simultaneously."""

class DeliveryReport:
    """Event count and interarrival times over the observation period."""
    @property
    def events(self) -> int:
        """Number of arrivals observed."""
    @property
    def elapsed_ns(self) -> int:
        """Time in nanoseconds from the start to the snapshot."""
    @property
    def intervals(self) -> Distribution:
        """Distribution of time between consecutive arrivals."""

class Delivery:
    """Track delivery times relative to a starting time in nanoseconds.

    Keyword arguments

        start_ns
            Beginning of the measurement interval in nanoseconds.
    """
    def __init__(self, *, start_ns: int | str) -> None: ...
    def observe(self, now_ns: int | str) -> None:
        """Record the arrival of an event on the same clock as the start time."""
    def snapshot(self, now_ns: int | str) -> DeliveryReport:
        """Return the current observations without clearing them."""

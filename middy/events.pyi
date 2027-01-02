"""Associate MIDI data with its source and clock. A timestamp counts ticks
on a particular clock. Use an explicit mapping to compare different clocks.
"""

from collections.abc import Iterable, Iterator

from . import messages, metrics, midi

type InputItem = messages.Message | StreamDiagnostic

class PortInfo:
    """Description of a source that can outlive the connection.

    Keyword arguments

        name
            Human-readable name supplied by the device or backend.
        backend
            MIDI implementation used to communicate with the operating
            system.
        backend_id
            Numeric identifier assigned by the backend.
        identity
            Identifier that distinguishes this clock or source from others.
    """
    @staticmethod
    def from_port(port: midi.Port) -> PortInfo:
        """Copy a port description with a fresh identity for this use."""
    def __init__(
        self,
        *,
        name: str,
        backend: midi.Backend,
        backend_id: int,
        identity: str | None = None,
    ) -> None: ...
    @property
    def name(self) -> str:
        """Human-readable name supplied by the device or backend."""
    @property
    def backend(self) -> midi.Backend:
        """MIDI implementation used to communicate with the operating system."""
    @property
    def backend_id(self) -> int:
        """Numeric identifier assigned by the backend."""
    @property
    def identity(self) -> str:
        """Identifier that distinguishes this clock or source from others."""
    def __eq__(self, other: object) -> bool: ...

def with_gap[T](items: Iterable[T], gap: float | str) -> Iterator[T | messages.Rest]:
    """Yield each untimestamped item followed by a delay, including the last.

    Python raises ValueError when the iterator reaches a timestamped message.
    Rust keeps the iterator generic and checks timestamps when playback consumes
    it. Both reject the sequence before sending any of its messages.

    >>> import middy as md

    >>> messages = [md.Start(), md.Stop()]
    >>> sequence = list(md.events.with_gap(messages, '10 ms'))
    >>> assert len(sequence) == 4 and isinstance(sequence[-1], md.Rest)
    """

class Clock:
    """Define the length of one tick as a fraction of a second. The resolution
    describes what the clock can distinguish.

    In Python, the default tick is one nanosecond.

    >>> import middy as md

    >>> clock = md.Clock(identity="take", tick_denominator=1000)
    >>> stamp = md.Timestamp(ticks=500, clock=clock)
    >>> assert stamp.seconds.numerator == 1
    >>> assert stamp.seconds.denominator == 2

    Keyword arguments

        identity
            Identifier that distinguishes this clock or source from others.
        backend
            Backend recorded with the clock. A saved clock may name a
            backend newer than the reader.
        mode
            Timestamp convention selected on the transport.
        tick_numerator
            Numerator of the tick duration in seconds.
        tick_denominator
            Denominator of the tick duration in seconds.
        origin
            Description of the instant represented by tick zero.
        resolution_ticks
            Smallest distinguishable interval in ticks, when known.
    """
    def __init__(
        self,
        *,
        identity: str,
        backend: midi.Backend | None = None,
        mode: midi.TimestampMode | None = None,
        tick_numerator: int = 1,
        tick_denominator: int = 1_000_000_000,
        origin: str | None = None,
        resolution_ticks: int | str | None = None,
    ) -> None: ...
    @property
    def identity(self) -> str:
        """Identifier that distinguishes this clock or source from others."""
    @property
    def backend(self) -> midi.Backend | None:
        """Backend recorded with the clock. A saved clock may name a backend
        newer than the reader.
        """
    @property
    def mode(self) -> midi.TimestampMode | None:
        """Timestamp convention selected on the transport."""
    @property
    def tick_numerator(self) -> int:
        """Numerator of the tick duration in seconds."""
    @property
    def tick_denominator(self) -> int:
        """Denominator of the tick duration in seconds."""
    @property
    def resolution_ns(self) -> int | None:
        """Clock resolution in whole nanoseconds when exactly representable."""
    @property
    def origin(self) -> str:
        """Description of the instant represented by tick zero."""
    @property
    def resolution_ticks(self) -> int | None:
        """Smallest distinguishable interval in ticks, when known."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class ReceivedPacket:
    """Raw bytes or UMP words with their clock and optional arrival metadata.

    Keyword arguments

        timestamp_ns
            Packet time in nanoseconds on the supplied clock, when
            available.
        clock
            Clock that defines the origin and units of the timestamps.
        packet
            Raw MIDI bytes or a single Universal MIDI Packet.
        sequence
            Packet's position in admission order, if supplied.
    """
    def __init__(
        self,
        *,
        timestamp_ns: int | str | None,
        clock: Clock,
        packet: bytes | bytearray | memoryview | midi.UmpWords,
        sequence: int | None = None,
    ) -> None: ...
    @property
    def timestamp_ns(self) -> int | None:
        """Packet time in nanoseconds on the supplied clock, when available."""
    @property
    def sequence(self) -> int | None:
        """Packet's position in admission order, if supplied."""
    @property
    def clock(self) -> Clock:
        """Clock that defines the origin and units of the timestamps."""
    @property
    def packet(self) -> bytes | midi.UmpWords:
        """Raw MIDI bytes or a single Universal MIDI Packet."""
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...

class Timestamp:
    """A count of ticks measured on one clock.

    >>> import middy as md

    >>> clock = md.Clock(identity='recorder', tick_denominator=1000)
    >>> stamp = md.Timestamp(ticks=750, clock=clock)
    >>> assert stamp.seconds.numerator == 3 and stamp.seconds.denominator == 4

    Keyword arguments

        ticks
            Number of clock ticks from the origin.
        clock
            Clock that defines the origin and units of the timestamps.
    """
    def __init__(self, *, ticks: int | str, clock: Clock) -> None: ...
    @property
    def ticks(self) -> int:
        """Number of clock ticks from the origin."""
    @property
    def clock(self) -> Clock:
        """Clock that defines the origin and units of the timestamps."""
    @property
    def seconds(self) -> Rational:
        """Exact elapsed time in seconds from the clock origin."""
    def replace(self, **changes: object) -> Timestamp:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class SourceSpan:
    """Inclusive range of packets that contributed to a decoded message.

    Keyword arguments

        first_packet
            Sequence number of the first contributing packet.
        last_packet
            Sequence number of the last contributing packet.
        first_timestamp
            Timestamp of the first contributing input, when available.
        last_timestamp
            Timestamp of the last contributing input, when available.
    """
    def __init__(
        self,
        *,
        first_packet: int,
        last_packet: int,
        first_timestamp: Timestamp | None = None,
        last_timestamp: Timestamp | None = None,
    ) -> None: ...
    @property
    def first_packet(self) -> int:
        """Sequence number of the first contributing packet."""
    @property
    def last_packet(self) -> int:
        """Sequence number of the last contributing packet."""
    @property
    def first_timestamp(self) -> Timestamp | None:
        """Timestamp of the first contributing input, when available."""
    @property
    def last_timestamp(self) -> Timestamp | None:
        """Timestamp of the last contributing input, when available."""
    def replace(self, **changes: object) -> SourceSpan:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class Rational:
    """An exact fraction reduced to lowest terms.

    Keyword arguments

        numerator
            Signed numerator of the reduced fraction.
        denominator
            Positive denominator of the reduced fraction.
    """
    def __init__(self, *, numerator: int, denominator: int) -> None: ...
    @property
    def numerator(self) -> int:
        """Signed numerator of the reduced fraction."""
    @property
    def denominator(self) -> int:
        """Positive denominator of the reduced fraction."""
    def round(self, *, allow_rounding: bool = False) -> tuple[int, Rational]:
        """Return an integer and the rounding error. Fractional input requires
        permission to round.

        Keyword arguments

            allow_rounding
                Permit rounding when the exact result falls between integers.
        """
    def replace(self, **changes: object) -> Rational:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class StreamDiagnostic:
    """Report a decoding problem or loss of input on a stream."""
    @property
    def stream(self) -> str:
        """Identifier linking observations from the same source."""
    @property
    def packet(self) -> int:
        """Packet index associated with this diagnostic."""
    @property
    def kind(self) -> str:
        """Category of the stream problem."""
    @property
    def lost(self) -> int:
        """Number of missing items reported by the source."""
    @property
    def reason(self) -> str:
        """Explanation of the reported outcome."""

class PacketDecoder:
    """Incrementally decode packets from a single stream using its wire
    encoding.

    Keyword arguments

        stream
            Identifier linking observations from the same source.
        encoding
            Wire representation, either MIDI 1 bytes or UMP words.
        sysex_limit
            Maximum size of an assembled System Exclusive message in bytes.
    """
    def _feed_with_port(
        self, packet: ReceivedPacket, port: PortInfo | None
    ) -> list[InputItem]: ...
    def _skip_lost_packets(self, lost: int, reason: str) -> StreamDiagnostic: ...
    def __init__(
        self,
        *,
        stream: str,
        encoding: midi.Encoding,
        sysex_limit: int | str = 1_048_576,
    ) -> None: ...
    def feed(self, packet: ReceivedPacket) -> list[InputItem]:
        """Process the next input in arrival order and return its observations."""
    def loss(self, *, lost: int, reason: str) -> StreamDiagnostic:
        """Record missing packets and return a diagnostic for the gap.

        Keyword arguments

            lost
                Number of missing items reported by the source.
            reason
                Explanation of the reported outcome.
        """
    @property
    def pending(self) -> bool:
        """Whether decoding still needs more input to complete a message."""
    def reset(self) -> None:
        """Discard accumulated state before processing a new stream."""
    def finish(self) -> list[InputItem]:
        """Return any final items and report partial messages."""

class Cancellation:
    """Share a cancellation request between a caller and a running operation.

    >>> import middy as md

    >>> cancel = md.Cancellation()
    >>> cancel.cancel()
    >>> with md.testing.Output() as output:
    ...     report = output.send(md.TimedNote(1, 'C4'), cancel=cancel)
    ...     assert report.cancelled and report.sent_events == 0
    """
    def __init__(self) -> None: ...
    def cancel(self) -> None:
        """Request cancellation of the current operation."""
    def wait_for(self, duration: float | str) -> bool:
        """Return true if the wait finishes without cancellation. Return false if
        already cancelled or cancelled during the wait.
        """
    @property
    def cancelled(self) -> bool:
        """Whether cancellation has been requested."""

class ClockMapping:
    """Convert source time to target time by scaling it and adding an offset.

    Keyword arguments

        source
            Clock whose timestamps are being converted.
        target
            Clock used for the result.
        rate
            Factor applied to elapsed source time.
        offset
            Time added after scaling the source time.
        uncertainty
            Estimated uncertainty of the clock conversion, when known.
    """
    def __init__(
        self,
        *,
        source: Clock,
        target: Clock,
        rate: Rational | str | None = None,
        offset: Rational | str | None = None,
        uncertainty: Rational | str | None = None,
    ) -> None: ...
    @property
    def source(self) -> Clock:
        """Clock whose timestamps are being converted."""
    @property
    def target(self) -> Clock:
        """Clock used for the result."""
    @property
    def rate(self) -> Rational:
        """Factor applied to elapsed source time."""
    @property
    def offset(self) -> Rational:
        """Time added after scaling the source time."""
    @property
    def uncertainty(self) -> Rational | None:
        """Estimated uncertainty of the clock conversion, when known."""
    def map_time(self, timestamp: Timestamp) -> Rational:
        """Convert a source timestamp to exact seconds on the target clock."""
    def replace(self, **changes: object) -> ClockMapping:
        """Return a validated copy with the specified fields changed. Pass the
        new values by field name. Other fields keep their values.
        """

class PlannedEvent:
    """Delay and rounding error for one scheduled event."""
    @property
    def delay_ns(self) -> int:
        """Scheduled offset from the playback origin in nanoseconds."""
    @property
    def rounding_error_ns(self) -> Rational:
        """Exact rounding error from using a whole number of nanoseconds."""

class PlaybackPlan:
    """Calculate event deadlines relative to an origin using explicit clock
    mappings.

    Choose the first timestamp as the origin to start immediately, or
    an earlier timestamp to keep an initial delay. Supply a ClockMapping
    for events measured on another clock.

    >>> import middy as md

    >>> clock = md.Clock(identity='take', tick_denominator=1000)
    >>> plan = md.events.PlaybackPlan(origin=md.Timestamp(ticks=100, clock=clock))
    >>> attack = md.NoteOn('C4').replace(timestamp=md.Timestamp(ticks=350, clock=clock))
    >>> assert plan.deadline(attack).delay_ns == 250_000_000

    Keyword arguments

        origin
            Timestamp used as the zero point for relative times.
        mappings
            Clock mappings that convert incoming timestamps to the origin
            clock.
        allow_rounding
            Permit rounding a deadline to the nearest whole nanosecond.
    """
    def __init__(
        self,
        *,
        origin: Timestamp,
        mappings: list[ClockMapping] | tuple[ClockMapping, ...] | None = None,
        allow_rounding: bool = False,
    ) -> None: ...
    def deadline(self, event: messages.Message) -> PlannedEvent:
        """Resolve the timestamp of a message into a delay from the plan origin."""

class PlaybackReport:
    """Progress and timing measurements for one playback operation."""
    @property
    def lateness(self) -> metrics.Distribution | None:
        """Distribution of missed deadline times when metrics are enabled."""
    @property
    def sent_events(self) -> int:
        """Number of events successfully sent."""
    @property
    def buffered_events(self) -> int:
        """Immediate messages queued by this call for later delivery. Excluded
        from sent_events.
        """
    @property
    def dropped_events(self) -> int:
        """Immediate messages discarded by this call because their replay window
        was zero or expired.
        """
    @property
    def uncertain_events(self) -> int:
        """Immediate messages with unknown or partial delivery. Middy never
        replays them.
        """
    @property
    def cancelled(self) -> bool:
        """Whether cancellation has been requested."""
    @property
    def max_lateness_ns(self) -> int:
        """Largest delay past a scheduled deadline in nanoseconds."""
    @property
    def rounded_events(self) -> int:
        """Number of deadlines rounded to whole nanoseconds."""

class PlaybackError(midi.MidiError):
    """Playback stopped with an error. Inspect the report for progress before
    the failure.
    """

    report: PlaybackReport

class Observation:
    """An interpreted value with the source range that produced it."""
    @property
    def stream(self) -> str | None:
        """Identifier linking observations from the same source."""
    @property
    def group(self) -> int | None:
        """UMP group from 1 to 16 when present. Ungrouped MIDI has no group."""
    @property
    def first_index(self) -> int | None:
        """Index of the first input contributing to this observation."""
    @property
    def last_index(self) -> int | None:
        """Index of the last input contributing to this observation."""
    @property
    def first_timestamp(self) -> Timestamp | None:
        """Timestamp of the first contributing input, when available."""
    @property
    def last_timestamp(self) -> Timestamp | None:
        """Timestamp of the last contributing input, when available."""
    @property
    def value(self) -> object:
        """Interpreted result produced by the observer."""

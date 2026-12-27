"""Exercise input and playback in memory without MIDI devices, threads or
real-time waits. The caller supplies packets and controls the clock.

>>> import middy as md

>>> clock = md.testing.ManualClock()
>>> clock.advance(500)
>>> assert clock.now_ns == 500
"""

from types import TracebackType
from typing import Self

from . import _native, events, messages, midi
from ._clients import _PlaybackOutput

class ManualClock:
    """A clock that advances without sleeping and records successful waits.
    Clones share time and wait history.
    """
    def __init__(self, *, now_ns: int | str = 0) -> None: ...
    @property
    def now_ns(self) -> int:
        """Current value of the manual clock in nanoseconds."""
    @property
    def deadlines_ns(self) -> list[int]:
        """Requested playback deadlines in nanoseconds, in call order."""
    def advance(self, nanoseconds: int | str) -> None:
        """Move forward by the given nanoseconds. Overflow leaves the clock
        unchanged.
        """

class Input:
    """A bounded input queue with packet injection and simulated loss."""
    def __init__(
        self,
        *,
        stream: str,
        encoding: midi.Encoding = midi.Encoding.Midi1Bytes,
        packet_limit: int = 128,
        event_limit: int = 128,
        byte_limit: int | str = 8_388_608,
        sysex_limit: int | str = 1_048_576,
    ) -> None: ...
    def inject(
        self,
        packet: bytes | bytearray | memoryview | midi.UmpPacket,
        *,
        clock: events.Clock,
        timestamp_ns: int | str | None = None,
    ) -> bool:
        """Offer a raw packet in the configured encoding and report acceptance.
        Malformed or partial messages are allowed.
        """
    def receive(
        self,
        *,
        timeout: float | str | None = None,
        cancel: events.Cancellation | None = None,
    ) -> events.InputItem | None:
        """Poll immediately, even for a positive timeout. Cancellation consumes
        nothing. On overflow, the accepted prefix precedes a terminal resource
        error.
        """
    def lose(self, count: int) -> None:
        """Simulate a gap of the given number of packets."""
    def fail(self, reason: str) -> None:
        """Simulate a terminal input failure with the supplied reason."""
    def close(self) -> None:
        """Stop accepting new traffic and retain the final report."""
    @property
    def stream(self) -> str:
        """Identifier linking observations from the same source."""
    @property
    def dropped_packets(self) -> int:
        """Number of packets lost before delivery."""
    @property
    def closed(self) -> bool:
        """Whether the resource has been closed."""
    @property
    def failure(self) -> Exception | None:
        """Failure that interrupted processing, if any."""
    def snapshot(self) -> InputReport:
        """Return the current observations without clearing them."""
    def __enter__(self) -> Self: ...
    def __exit__(
        self,
        kind: type[BaseException] | None,
        value: BaseException | None,
        traceback: TracebackType | None,
    ) -> None: ...

class InputReport:
    """Current queue usage, loss counters and terminal state of a test input."""
    @property
    def next_sequence(self) -> int:
        """Sequence number to assign to the next packet."""
    @property
    def dropped_packets(self) -> int:
        """Number of packets lost before delivery."""
    @property
    def dropped_events(self) -> int:
        """Decoded events lost before delivery."""
    @property
    def queued_packets(self) -> int:
        """Raw packets currently retained."""
    @property
    def queued_events(self) -> int:
        """Decoded events waiting to be received."""
    @property
    def queued_bytes(self) -> int:
        """Bytes currently held in the queue."""
    @property
    def closed(self) -> bool:
        """Whether the resource has been closed."""
    @property
    def failure(self) -> str | None:
        """Failure that interrupted processing, if any."""

class Output(_PlaybackOutput):
    """Run normal playback with manual time and an in-memory packet sink.

    bpm  Tempo in beats per minute for durations expressed in beats.
    """
    @property
    def bpm(self) -> int | float | None:
        """Tempo in beats per minute for durations expressed in beats."""
    @bpm.setter
    def bpm(self, value: int | float | str | None) -> None:
        """Tempo in beats per minute for durations expressed in beats."""
    def __init__(
        self,
        *,
        encoding: midi.Encoding = midi.Encoding.Midi1Bytes,
        packet_limit: int = 128,
        byte_limit: int | str = 8_388_608,
        clock: ManualClock | None = None,
        channel: int | None = None,
        bpm: int | float | str | None = None,
        sequence_limit: int = 65_536,
        sequence_byte_limit: int = 67_108_864,
    ) -> None: ...
    @property
    def clock(self) -> ManualClock:
        """Manual clock used to schedule test playback."""
    def fail_next_send(
        self, *, accepted: bool = False, reason: str = "simulated send failure"
    ) -> None:
        """Make the next send fail, optionally simulating acceptance before
        failure.
        """
    def take_packet(self) -> bytes | midi.UmpPacket | None:
        """Remove the oldest retained packet, if any."""
    def drain_packets(self) -> list[bytes | midi.UmpPacket]:
        """Remove and return all retained packets in send order, even after
        close.
        """
        ...
    def close(self) -> None:
        """Release held notes, center pitch bend and reset pressure and CC 1, 64,
        66 and 67 to zero where confirmed sends changed them. Track each UMP
        group separately. Leave other controls and programs alone. Close the
        transport even if cleanup fails.
        """
    @property
    def closed(self) -> bool:
        """Whether the resource has been closed."""
    def snapshot(self) -> OutputReport:
        """Return the current observations without clearing them."""
    def __enter__(self) -> Self: ...

class OutputReport:
    """Send attempts, accepted packets and remaining output queue usage."""
    @property
    def attempts(self) -> int:
        """Number of attempted sends, including failures."""
    @property
    def accepted(self) -> int:
        """Packets accepted by the sink, including those accepted before a
        simulated failure.
        """
    @property
    def queued_packets(self) -> int:
        """Raw packets currently retained."""
    @property
    def queued_bytes(self) -> int:
        """Bytes currently held in the queue."""
    @property
    def closed(self) -> bool:
        """Whether the resource has been closed."""
    @property
    def failure(self) -> str | None:
        """Failure that interrupted processing, if any."""

class _PacketOutput:
    def __init__(
        self,
        *,
        encoding: midi.Encoding = midi.Encoding.Midi1Bytes,
        packet_limit: int = 128,
        byte_limit: int | str = 8_388_608,
    ) -> None: ...
    def send(self, packet: bytes | midi.UmpPacket) -> None: ...
    def send_byte_batch(self, packets: tuple[bytes, ...]) -> None: ...
    def send_cleanup(self, packet: bytes | midi.UmpPacket) -> None: ...
    def send_mpe(
        self,
        message: messages.Message,
        prepared: bytes | midi.UmpPacket | tuple[bytes, ...],
        start: int | None,
        end: bool,
    ) -> None: ...
    def finish_mpe(self, state: _native.OutputState | None) -> None: ...
    def fail_next_send(self, *, accepted: bool, reason: str) -> None: ...
    def take_packet(self) -> bytes | midi.UmpPacket | None: ...
    def drain_packets(self) -> list[bytes | midi.UmpPacket]: ...
    def close(self) -> None: ...
    @property
    def closed(self) -> bool: ...
    @property
    def worker_failure(self) -> None: ...
    def snapshot(self) -> OutputReport: ...
    def __enter__(self) -> Self: ...

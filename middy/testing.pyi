"""Exercise input and playback in memory without MIDI devices, threads or
real-time waits. The caller supplies packets and controls the clock.

>>> import middy as md

>>> clock = md.testing.ManualClock()
>>> clock.advance(500)
>>> assert clock.now_ns == 500
"""

from collections.abc import Callable, Iterable, Iterator
from types import TracebackType
from typing import Self

from . import _native, events, messages, midi, routing

class ManualClock:
    """A clock that advances without sleeping and records successful waits.
    Clones share time and wait history.

    Keyword arguments

        now_ns
            Current value of the manual clock in nanoseconds.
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
    """A bounded input queue with packet injection and simulated loss.

    >>> import middy as md

    >>> with md.testing.Input(stream='keys') as source:
    ...     clock = md.Clock(identity='test')
    ...     source.inject(bytes.fromhex('90 3C 5A'), clock=clock)
    ...     assert source.receive() == md.NoteOn('C4', 90, channel=1)

    Keyword arguments

        stream
            Identifier linking observations from the same source.
        encoding
            Wire encoding of injected packets.
        packet_limit
            Maximum number of queued packets.
        event_limit
            Maximum number of queued events.
        byte_limit
            Byte budget for the operation.
        sysex_limit
            Maximum size of an assembled System Exclusive message in bytes.
    """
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
        packet: bytes | bytearray | memoryview | midi.UmpWords,
        *,
        clock: events.Clock,
        timestamp_ns: int | str | None = None,
    ) -> bool:
        """Offer a raw packet in the configured encoding and report acceptance.
        Malformed or partial messages are allowed.

        Keyword arguments

            clock
                Source clock for the injected packet.
            timestamp_ns
                Arrival time in nanoseconds, if known.
        """
    @property
    def encoding(self) -> midi.Encoding:
        """Wire encoding of injected packets."""
    def forward_to(
        self,
        output: midi.PlaybackOutput,
        *,
        channel: int | None = None,
        to_channel: int | None = None,
        group: int | None = None,
        to_group: int | None = None,
        include_system: bool | None = None,
        reconnect_window: float | str = 0.5,
        duration: float | str | None = None,
        cancel: events.Cancellation | None = None,
        transform: Callable[
            [messages.Message],
            messages.Message | Iterable[messages.Message | None] | None,
        ]
        | None = None,
        pair_notes: bool = True,
    ) -> routing.Report:
        """Forward queued messages using the same filters and defaults as a live
        input. Supply a duration or cancellation token. An empty queue keeps
        polling until the route stops.

        Keyword arguments

            channel
                MIDI channel from 1 to 16 when assigned.
            to_channel
                Replace the channel after filtering. Messages without a channel
                pass through unchanged when included.
            group
                UMP group from 1 to 16 when present. Ungrouped MIDI has no
                group.
            to_group
                Replace the UMP group after filtering.
            include_system
                Include messages without a channel. By default they pass unless
                you select a channel.
            reconnect_window
                How long to keep unsent channel messages for a followed output.
                Defaults to 0.5 seconds. Use zero to drop them immediately.
            duration
                How long to run, in seconds or as a time expression. Omit to run
                until stopped.
            cancel
                Pass a Cancellation object. Call its cancel() method to stop the
                operation.
            transform
                Called with each selected message before remapping. Return one
                decoded message, None to skip it, or up to 128 messages and None
                values in an iterable.
            pair_notes
                Remember the notes produced by each key press and release them
                automatically, oldest press first. Set False to handle releases
                in the transform.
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

        Keyword arguments

            timeout
                Polls immediately even if a positive timeout is supplied.
            cancel
                Pass a Cancellation object. Call its cancel() method to stop the
                operation.
        """
    def batches(self, max_items: int = 128) -> Iterator[list[messages.Message]]:
        """Yield ready messages in bounded groups, skipping stream diagnostics.
        Iteration ends when the queue is empty and reports a terminal failure
        after the accepted messages.

        Keyword arguments

            max_items
                Positive maximum number of messages per batch. The default is
                128.
        """
    def __iter__(self) -> Iterator[messages.Message]: ...
    def items(self) -> Iterator[events.InputItem]:
        """Yield messages and stream diagnostics until the queue is empty.
        Ordinary iteration yields messages only. Queued items precede a
        terminal failure.

        Each new iterator reports the terminal error after any remaining messages.
        Read input.failure to inspect the error without consuming an item.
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

class Output(midi.PlaybackOutput):
    """Run normal playback with manual time and an in-memory packet sink.

    >>> import middy as md

    >>> with md.testing.Output() as output:
    ...     output.send(md.TimedNote(0.5, 'C4'))
    ...     assert output.clock.now_ns == 500_000_000
    ...     assert output.take_packet() == bytes.fromhex('90 3C 5A')

    Keyword arguments

        encoding
            Wire representation, either MIDI 1 bytes or UMP words.
        packet_limit
            Maximum number of retained output packets.
        byte_limit
            Maximum number of bytes retained in the output queue.
        clock
            Manual clock used to schedule test playback.
        channel
            MIDI channel from 1 to 16 when assigned.
        bpm
            Tempo in beats per minute. Omit or pass None to use the global
            tempo or 120 BPM.
        sequence_event_limit
            Maximum number of items in an untimed playback batch.
        sequence_byte_limit
            Maximum encoded size of an untimed playback batch in bytes.
    """

    packet_limit: int
    byte_limit: int
    def _connection_locked(self) -> object: ...
    def __init__(
        self,
        *,
        encoding: midi.Encoding = midi.Encoding.Midi1Bytes,
        packet_limit: int = 128,
        byte_limit: int | str = 8_388_608,
        clock: ManualClock | None = None,
        channel: int | None = None,
        bpm: int | float | str | None = None,
        sequence_event_limit: int = midi.DEFAULT_SEQUENCE_EVENT_LIMIT,
        sequence_byte_limit: int = midi.DEFAULT_SEQUENCE_BYTE_LIMIT,
    ) -> None: ...
    @property
    def clock(self) -> ManualClock:
        """Manual clock used to schedule test playback."""
    def fail_next_send(
        self, *, accepted: bool = False, reason: str = "simulated send failure"
    ) -> None:
        """Make the next send fail, optionally simulating acceptance before
        failure.

        After a failure, check snapshot() for attempted and accepted sends
        before deciding whether a retry could duplicate a message.

        Keyword arguments

            accepted
                Set True to simulate an error after the packet was accepted.
            reason
                Explanation of the reported outcome.
        """
    def take_packet(self) -> bytes | midi.UmpWords | None:
        """Remove the oldest retained packet, if any."""
    def drain_packets(self) -> list[bytes | midi.UmpWords]:
        """Remove and return all retained packets in send order, even after
        close.
        """
        ...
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
    @property
    def byte_limit(self) -> int: ...
    def send(self, packet: bytes | midi.UmpWords) -> None: ...
    def send_byte_batch(
        self,
        packets: tuple[bytes, ...],
        *,
        dispatch: _native.BatchDispatch | None = None,
    ) -> None: ...
    def send_cleanup(self, packet: bytes | midi.UmpWords) -> None: ...
    def send_mpe(
        self,
        message: messages.Message,
        prepared: bytes | midi.UmpWords | tuple[bytes, ...],
        start: int | None,
        end: bool,
    ) -> None: ...
    def finish_mpe(self, state: _native.OutputState | None) -> None: ...
    def fail_next_send(self, *, accepted: bool, reason: str) -> None: ...
    def take_packet(self) -> bytes | midi.UmpWords | None: ...
    def drain_packets(self) -> list[bytes | midi.UmpWords]: ...
    def close(self) -> None: ...
    @property
    def closed(self) -> bool: ...
    @property
    def worker_failure(self) -> None: ...
    def snapshot(self) -> OutputReport: ...
    def __enter__(self) -> Self: ...

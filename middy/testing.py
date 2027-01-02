"""Exercise input and playback in memory without MIDI devices, threads or
real-time waits. The caller supplies packets and controls the clock.

>>> import middy as md

>>> clock = md.testing.ManualClock()
>>> clock.advance(500)
>>> assert clock.now_ns == 500
"""

import sys
from collections.abc import Iterator
from typing import TYPE_CHECKING

from pydantic import PrivateAttr

from . import _clients, _core, _help, events, messages, midi, ump

_core.populate_testing(sys.modules[__name__])

if TYPE_CHECKING:
    from .events import InputItem
    from .testing import Input, ManualClock, OutputReport, _PacketOutput
else:
    ManualClock = sys.modules[__name__].ManualClock
    _PacketOutput = sys.modules[__name__]._PacketOutput


@_help.public_class
class Output(_clients.PlaybackOutput, frozen=True):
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

    packet_limit: int = 128
    byte_limit: int = 8_388_608

    _sink: _PacketOutput = PrivateAttr()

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
    ) -> None:
        sink = _PacketOutput(
            encoding=encoding, packet_limit=packet_limit, byte_limit=byte_limit
        )
        if clock is not None and not isinstance(clock, ManualClock):
            raise TypeError("clock must be a ManualClock")
        super().__init__(
            encoding=encoding,
            channel=channel,
            bpm=bpm,
            sequence_event_limit=sequence_event_limit,
            sequence_byte_limit=sequence_byte_limit,
            # Pydantic initializes the subclass's fields through this constructor.
            packet_limit=packet_limit,  # ty: ignore[unknown-argument]
            byte_limit=sink.byte_limit,  # ty: ignore[unknown-argument]
        )
        self._sink = sink
        self._playback_clock = ManualClock() if clock is None else clock
        self._output._native = sink

    def _connection_locked(self) -> _clients._OutputState:
        return self._output

    @property
    def clock(self) -> ManualClock:
        """Manual clock used to schedule test playback."""
        assert self._playback_clock is not None
        return self._playback_clock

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
        self._sink.fail_next_send(accepted=accepted, reason=reason)

    def take_packet(self) -> bytes | midi.UmpWords | None:
        """Remove the oldest retained packet, if any."""
        return self._sink.take_packet()

    def drain_packets(self) -> list[bytes | midi.UmpWords]:
        """Remove and return all retained packets in send order, even after
        close.
        """
        return self._sink.drain_packets()

    def snapshot(self) -> "OutputReport":
        """Return the current observations without clearing them."""
        return self._sink.snapshot()


def _input_items(source: "Input") -> Iterator["InputItem"]:
    while not source.closed:
        try:
            item = source.receive()
        except midi.StateError:
            if source.closed:
                return
            raise
        if item is None:
            return
        yield item


def _input_messages(source: "Input") -> Iterator[messages.Message]:
    from .messages import Message

    for item in _input_items(source):
        if isinstance(item, Message):
            yield item


def _input_batches(source: "Input", max_items: int) -> Iterator[list[messages.Message]]:
    from .messages import Message

    pending = _input_messages(source)
    while True:
        batch: list[Message] = []
        try:
            while len(batch) < max_items:
                if (message := next(pending, None)) is None:
                    break
                batch.append(message)
        except _clients.INPUT_ERRORS:
            if batch:
                yield batch
            raise
        if not batch:
            return
        yield batch


del sys, _core, events, messages, ump

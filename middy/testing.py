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
    from .testing import Input, ManualClock, OutputReport, _PacketOutput
else:
    ManualClock = sys.modules[__name__].ManualClock
    _PacketOutput = sys.modules[__name__]._PacketOutput


@_help.public_class
class Output(_clients.PlaybackOutput, frozen=True):
    """Run normal playback with manual time and an in-memory packet sink.

    >>> import middy as md

    >>> with md.testing.Output() as output:
    ...     output.send(md.NoteOnOff(0.5, 'C4'))
    ...     assert output.clock.now_ns == 500_000_000
    ...     assert output.take_packet() == bytes.fromhex('90 3C 5A')

    Keyword arguments

        encoding
            Wire representation, either MIDI 1 bytes or UMP words.
        packet_limit
            Maximum number of queued packets.
        byte_limit
            Byte budget for the operation.
        clock
            Manual clock used to schedule test playback.
        channel
            MIDI channel from 1 to 16 when assigned.
        bpm
            Tempo in beats per minute. Omit or pass None to use the global
            tempo or 120 BPM.
        sequence_limit
            Maximum number of items in an untimed playback batch.
        sequence_byte_limit
            Maximum encoded size of an untimed playback batch in bytes.
    """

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
        sequence_limit: int = 65_536,
        sequence_byte_limit: int = 67_108_864,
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
            sequence_limit=sequence_limit,
            sequence_byte_limit=sequence_byte_limit,
        )
        self._sink = sink
        self._playback_clock = ManualClock() if clock is None else clock
        connection = _clients._OutputState._create(self)
        connection._native = sink
        connection._closed = False
        self._session.connection = connection

    def _connection_locked(self) -> _clients._OutputState:
        assert self._session.connection is not None
        return self._session.connection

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

    def take_packet(self) -> bytes | midi.UmpPacket | None:
        """Remove the oldest retained packet, if any."""
        return self._sink.take_packet()

    def drain_packets(self) -> list[bytes | midi.UmpPacket]:
        """Remove and return all retained packets in send order, even after
        close.
        """
        return self._sink.drain_packets()

    def snapshot(self) -> "OutputReport":
        """Return the current observations without clearing them."""
        return self._sink.snapshot()


def _input_batches(source: "Input", max_items: int) -> Iterator[list[messages.Message]]:
    from .messages import Message

    while not source.closed:
        batch: list[Message] = []
        try:
            while len(batch) < max_items:
                item = source.receive()
                if item is None:
                    break
                if isinstance(item, Message):
                    batch.append(item)
        except _clients.INPUT_ERRORS as error:
            closed = isinstance(error, midi.StateError) and source.closed
            if batch:
                yield batch
            if not closed:
                raise
            return
        if not batch:
            return
        yield batch


del sys, _core, events, messages, ump

"""Deterministic in-memory test connections, without devices, threads or sleeps."""

import sys
from typing import TYPE_CHECKING, Never

from pydantic import PrivateAttr

from . import _core, events, messages, midi, ump
from ._clients import Output as _LiveOutput
from ._clients import _OutputState

_core.populate_testing(sys.modules[__name__])

if TYPE_CHECKING:
    from .testing import ManualClock, OutputReport, _PacketOutput
else:
    ManualClock = sys.modules[__name__].ManualClock
    _PacketOutput = sys.modules[__name__]._PacketOutput


class Output(_LiveOutput, frozen=True):
    """Run normal playback with manual time and an in-memory packet sink."""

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
        connection = _OutputState._create(self)
        connection._native = sink
        connection._closed = False
        self._connection = connection

    @property
    def clock(self) -> ManualClock:
        assert self._playback_clock is not None
        return self._playback_clock

    def _client_locked(self) -> Never:
        raise midi.StateError("test output has no native MIDI client")

    def fail_next_send(
        self, *, accepted: bool = False, reason: str = "simulated send failure"
    ) -> None:
        self._sink.fail_next_send(accepted=accepted, reason=reason)

    def take_packet(self) -> bytes | midi.UmpPacket | None:
        return self._sink.take_packet()

    def drain_packets(self) -> list[bytes | midi.UmpPacket]:
        return self._sink.drain_packets()

    def snapshot(self) -> "OutputReport":
        return self._sink.snapshot()


del sys, _core, events, messages, ump

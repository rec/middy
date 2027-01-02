"""Unified output behavior against a device-free native transport stand-in."""

from __future__ import annotations

import gc
import weakref
from collections.abc import Callable, Iterable, Iterator
from concurrent.futures import ThreadPoolExecutor
from itertools import repeat
from pathlib import Path
from threading import Event
from time import monotonic
from typing import cast
from unittest.mock import Mock

import pytest

import middy
from middy import (
    Chord,
    TimedNote,
    _clients,
    _native,
    archive,
    controls,
    events,
    messages,
    midi,
    midi1,
    testing,
)
from middy.mpe import ZoneConfiguration


@pytest.mark.parametrize("as_list", [True, False])
def test_diagnostic_rejects_the_whole_untimed_sequence(as_list: bool) -> None:
    loss = events.PacketDecoder(stream="keys", encoding=midi.Encoding.Midi1Bytes).loss(
        lost=2, reason="overflow"
    )
    attack = messages.NoteOn(60)
    with testing.Output() as output:
        with pytest.raises(events.PlaybackError, match="keys: loss.*overflow") as error:
            if as_list:
                output.send([attack, loss])
            else:
                output.send(attack, loss)
        assert error.value.report.sent_events == 0
        assert not output.drain_packets()


class NativeConnection:
    worker_failure = None
    recovery = midi.RecoveryReport()

    def __init__(self) -> None:
        self.sink = testing._PacketOutput(encoding=midi.Encoding.Midi1Bytes)
        self.closed = False
        self.fail_release = False
        self.partial: int | None = None
        self.group_state: _native.OutputState | None = None
        self.before_open: Callable[[], None] | None = None
        self.followed: tuple[list[str] | None, float | str | None] | None = None
        self.immediate: list[bytes | midi.UmpWords] = []
        self.outcome = _native.DeliveryOutcome.Sent

    def send(self, packet: bytes | midi.UmpWords) -> None:
        if self.fail_release and isinstance(packet, bytes) and packet[0] & 0xF0 == 0x80:
            raise midi.SendError("release failed")
        self.sink.send(packet)
        if self.group_state is not None:
            if isinstance(packet, bytes):
                self.group_state.feed(packet)
            else:
                self.group_state.feed_ump(packet)

    def send_immediate(
        self,
        packet: bytes | midi.UmpWords,
        *,
        cancel: events.Cancellation | None = None,
    ) -> _native.DeliveryOutcome | None:
        if cancel is not None and cancel.cancelled:
            return None
        self.immediate.append(packet)
        if self.outcome == _native.DeliveryOutcome.Sent:
            self.send(packet)
        return self.outcome

    def try_send_simultaneous(
        self, packets: tuple[bytes, ...], dispatch: _native.BatchDispatch
    ) -> bool:
        try:
            self.send_byte_batch(packets, dispatch=dispatch)
        except midi.CompoundSendError as error:
            port = events.PortInfo(
                name="Synth", backend=midi.Backend.CoreMidi, backend_id=1
            )
            raise midi.BroadcastSendError("partial", [], port, 1) from error
        return True

    def send_byte_batch(
        self,
        packets: tuple[bytes, ...],
        *,
        dispatch: _native.BatchDispatch | None = None,
    ) -> None:
        for i, packet in enumerate(packets):
            if self.partial == i:
                raise midi.CompoundSendError("partial", i, len(packets))
            try:
                at = dispatch.start() if dispatch is not None else 0
                self.send(packet)
                if dispatch is not None:
                    dispatch.confirm(at)
            except midi.SendError as error:
                raise midi.CompoundSendError(str(error), i, len(packets)) from error

    def send_cleanup(self, packet: bytes | midi.UmpWords) -> None:
        assert isinstance(packet, bytes)
        self.send(packet)

    def send_mpe(
        self,
        message: messages.Message,
        prepared: bytes | midi.UmpWords | tuple[bytes, ...],
        start: int | None,
        end: bool,
    ) -> None:
        if isinstance(prepared, tuple):
            self.send_byte_batch(prepared)
        else:
            assert isinstance(prepared, bytes)
            self.send(prepared)

    def finish_mpe(self, _state: _native.OutputState | None) -> None:
        pass

    def close(self) -> None:
        try:
            if self.group_state is not None:
                state, self.group_state = self.group_state, None
                for packet in state.cleanup():
                    self.send(packet)
        finally:
            self.closed = True

    def __enter__(self) -> NativeConnection:
        return self

    def packets(self) -> list[bytes | midi.UmpWords]:
        result: list[bytes | midi.UmpWords] = []
        while (packet := self.sink.take_packet()) is not None:
            result.append(packet)
        return result


@pytest.fixture
def transport(monkeypatch: pytest.MonkeyPatch) -> Iterator[NativeConnection]:
    connection = NativeConnection()

    class Client:
        def __init__(self, **settings: object) -> None:
            pass

        def ports(self) -> list[midi.Port]:
            return [
                midi.Port._from_wire("test", 0, i, n, midi.Backend.CoreMidi, i, False)
                for i, n in enumerate(["FLOW 8 MIDI", "Other"])
            ]

        def connect(self, port: midi.Port) -> NativeConnection:
            if connection.before_open is not None:
                connection.before_open()
            return connection

        def connect_matching(
            self,
            patterns: list[str] | None,
            *,
            reconnect_window: float | str | None = None,
        ) -> NativeConnection:
            connection.followed = (patterns, reconnect_window)
            connection.group_state = _native.OutputState()
            return self.connect(self.ports()[0])

        def create_virtual(self, name: str) -> NativeConnection:
            return self.connect(self.ports()[0])

    monkeypatch.setattr(_native, "Output", Client)
    yield connection


@pytest.mark.parametrize("operation", ["connect", "connect_matching", "create_virtual"])
def test_close_retires_output_opened_concurrently(
    transport: NativeConnection, operation: str
) -> None:
    opening = Event()
    release = Event()
    closing = Event()
    output = midi.Output(port="FLOW 8" if operation == "connect_matching" else None)

    def wait_in_open() -> None:
        opening.set()
        assert release.wait(5)

    def close_output() -> None:
        closing.set()
        output.close()

    transport.before_open = wait_in_open
    with ThreadPoolExecutor(max_workers=2) as pool:
        if operation == "create_virtual":
            opened = pool.submit(output.create_virtual, "test")
        elif operation == "connect":
            opened = pool.submit(output.connect, output.ports()[0])
        else:
            opened = pool.submit(output.open)
        try:
            assert opening.wait(5)
            closed = pool.submit(close_output)
            assert closing.wait(5)
            assert not closed.done()
        finally:
            release.set()
        assert opened.result(timeout=5) is output
        closed.result(timeout=5)
    assert output.closed
    assert transport.closed


def test_concurrent_send_cannot_interleave_with_an_active_playback(
    transport: NativeConnection,
) -> None:
    preparing = Event()
    release = Event()

    def source() -> Iterator[messages.NoteOn]:
        preparing.set()
        assert release.wait(5)
        yield messages.NoteOn(60)

    with midi.Output() as output, ThreadPoolExecutor(max_workers=1) as pool:
        sending = pool.submit(output.send, source())
        try:
            assert preparing.wait(5)
            with pytest.raises(events.PlaybackError, match="already sending"):
                output.send(messages.NoteOn(64))
        finally:
            release.set()
        assert sending.result(timeout=5).sent_events == 1
        assert output.send(messages.NoteOff(60)).sent_events == 1
    assert transport.packets() == [b"\x90\x3c\x5a", b"\x80\x3c\x00"]


def test_close_can_retire_output_while_playback_waits_for_its_source(
    transport: NativeConnection,
) -> None:
    preparing = Event()
    release = Event()

    def source() -> Iterator[messages.NoteOn]:
        preparing.set()
        assert release.wait(5)
        yield messages.NoteOn(64)

    with midi.Output() as output, ThreadPoolExecutor(max_workers=2) as pool:
        output.send(messages.NoteOn(60))
        sending = pool.submit(output.send, source())
        try:
            assert preparing.wait(5)
            pool.submit(output.close).result(timeout=5)
            assert transport.closed
        finally:
            release.set()
        with pytest.raises(events.PlaybackError, match="closed"):
            sending.result(timeout=5)
    assert transport.packets() == [b"\x90\x3c\x5a", b"\x80\x3c\x00"]


def test_untimed_preflight_limits_iterables_and_generated_events(
    transport: NativeConnection,
) -> None:
    output = midi.Output(sequence_event_limit=2)
    with pytest.raises(events.PlaybackError, match="sequence limit"):
        output.send(repeat(messages.NoteOn(60)))
    with pytest.raises(events.PlaybackError, match="sequence limit"):
        output.send(Chord(TimedNote(0, 60), TimedNote(0, 64)))
    assert transport.packets() == []
    assert output.send(TimedNote(0, 60)).sent_events == 2
    output.close()


def test_untimed_preflight_counts_packet_bytes_before_sending(
    transport: NativeConnection,
) -> None:
    output = midi.Output(sequence_byte_limit=7)
    with pytest.raises(events.PlaybackError, match="sequence byte limit"):
        output.send(iter([b"\xf0\x01\x02\xf7", messages.SysEx(b"\x7d\x01")]))
    assert transport.packets() == []
    assert output.send(b"\xf0\x01\x02\xf7", messages.NoteOff(60)).sent_events == 2
    assert transport.packets() == [b"\xf0\x01\x02\xf7", b"\x80\x3c\x00"]
    output.close()


def test_cancellation_during_preflight_sends_nothing(
    transport: NativeConnection,
) -> None:
    cancel = events.Cancellation()

    def source() -> Iterator[messages.NoteOn]:
        yield messages.NoteOn(60)
        cancel.cancel()
        yield messages.NoteOn(64)
        pytest.fail("playback consumed another item after cancellation")

    output = midi.Output()
    report = output.send(source(), cancel=cancel)
    assert report.cancelled and report.sent_events == 0
    assert transport.packets() == []
    output.close()


def test_output_channel_overrides_messages_and_tracks_cleanup(
    transport: NativeConnection,
) -> None:
    note = messages.NoteOn(60)
    with midi.Output(channel=2, port="FLOW 8") as out:
        out.send(note, note, messages.NoteOff(60), messages.NoteOn(63, 70, 3))
    assert note.channel is None
    assert transport.packets() == [
        b"\x91\x3c\x5a",
        b"\x91\x3c\x5a",
        b"\x81\x3c\x00",
        b"\x91\x3f\x46",
        b"\x81\x3c\x00",
        b"\x81\x3f\x00",
    ]
    assert transport.closed


def test_midi2_output_resolves_channel_and_tracks_confirmed_note_off(
    transport: NativeConnection,
) -> None:
    transport.sink = testing._PacketOutput(encoding=midi.Encoding.Ump)
    with midi.Output(encoding=midi.Encoding.Ump, channel=3) as out:
        out.send(messages.NoteOn(60, 65535, version=2))
        out.send(messages.NoteOff(60, channel=9, version=2))
    assert transport.packets() == [
        midi.UmpWords(words=(0x40923C00, 0xFFFF0000)),
        midi.UmpWords(words=(0x40823C00, 0)),
    ]
    assert transport.closed


def test_parameter_step_uses_output_channel_and_preserves_nrpn_family(
    transport: NativeConnection,
) -> None:
    step = messages.ParameterStep(
        16383, controls.StepDirection.Decrement, family=controls.ParameterFamily.Nrpn
    )
    with midi.Output(channel=2) as out:
        out.send(step)
    assert step.channel is None
    assert transport.packets() == [
        b"\xb1\x63\x7f",
        b"\xb1\x62\x7f",
        b"\xb1\x61\x00",
        b"\xb1\x65\x7f",
        b"\xb1\x64\x7f",
    ]


def test_ump_channel_override_covers_every_musical_family_and_grouped_commands(
    transport: NativeConnection,
) -> None:
    from middy import ump

    transport.sink = testing._PacketOutput(encoding=midi.Encoding.Ump)
    values = [
        messages.PerNoteController(
            group=5, channel=7, note=60, controller=3, value=1234
        ),
        messages.PerNoteController(
            family=messages.ControllerFamily.Assignable,
            group=5,
            channel=7,
            note=60,
            controller=3,
            value=1234,
        ),
        messages.PerNoteManagement(group=5, channel=7, note=60, flags=3),
        messages.PerNotePitchBend(group=5, channel=7, note=60, value=-1234),
        messages.ParameterController(group=5, channel=7, bank=1, index=2, value=1234),
        messages.ParameterController(
            family=messages.ControllerFamily.Assignable,
            group=5,
            channel=7,
            bank=1,
            index=2,
            value=1234,
        ),
        messages.RelativeParameterController(
            group=5, channel=7, bank=1, index=2, value=-1234
        ),
        messages.RelativeParameterController(
            family=messages.ControllerFamily.Assignable,
            group=5,
            channel=7,
            bank=1,
            index=2,
            value=-1234,
        ),
    ]
    with midi.Output(encoding=midi.Encoding.Ump, channel=3) as output:
        report = output.send(values)
        assert report.sent_events == 8
        original = [ump.encode(v) for v in values]
        expected = [
            midi.UmpWords(words=((w[0] & ~0xF0000) | 0x20000, w[1])) for w in original
        ]
        assert transport.packets() == expected
        assert all(v.channel == 7 and v.group == 5 for v in values)
        report = output.send(
            messages.ControlChange(7, 10000, 2, resolution=14, group=3)
        )
        assert report.sent_events == 1
        assert transport.packets() == [midi.UmpWords(words=(0x22B2074E, 0x22B22710))]
        with pytest.raises(events.PlaybackError, match="group"):
            output.send(
                [messages.NoteOn(60, channel=1, group=1), messages.TimingClock()]
            )
        assert transport.packets() == []


def test_call_schedules_cumulative_delays_including_trailing_time(
    transport: NativeConnection,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from middy import _native

    deadlines: list[int] = []

    def sequence(
        send: Callable[[object], None],
        prepare: Callable[[], Iterable[tuple[int, object, bool, int | None]]],
        **options: object,
    ) -> None:
        timeline = [(t, m) for t, m, _, _ in prepare()]
        for t, m in timeline:
            deadlines.append(t)
            if m is not None:
                send(m)

    monkeypatch.setattr(_native, "output_sequence", sequence)
    with midi.Output() as out:
        out.send(
            messages.NoteOn(60),
            messages.Rest("300ms"),
            messages.NoteOn(63),
            messages.Rest("3 / 10"),
            messages.NoteOn(65),
            messages.Rest(1),
        )
    assert deadlines == [0, 300_000_000, 600_000_000, 1_600_000_000]
    assert len(transport.packets()) == 6


def test_first_packet_sequence_opens_after_wait_only_source_before_its_own_rest(
    transport: NativeConnection, monkeypatch: pytest.MonkeyPatch
) -> None:
    clock = testing.ManualClock()
    opened: list[int] = []
    transport.before_open = lambda: opened.append(clock.now_ns)
    output = midi.Output()
    monkeypatch.setattr(output, "_playback_clock", clock)
    output.send([messages.Rest(1)], [messages.Rest(2), messages.NoteOn(60)])
    assert opened == [1_000_000_000]
    assert clock.now_ns == 3_000_000_000
    output.close()


def test_delay_only_call_waits_without_sending(transport: NativeConnection) -> None:
    with midi.Output() as out:
        start = monotonic()
        out.send(messages.Rest("2ms"))
        assert monotonic() - start >= 0.002
    assert transport.packets() == []


def test_staggered_chord_bends_only_one_note_and_advances_to_last_release(
    transport: NativeConnection, monkeypatch: pytest.MonkeyPatch
) -> None:
    wire: list[tuple[int, bytes | midi.UmpWords]] = []

    clock = testing.ManualClock()
    send = transport.send

    def observe(packet: bytes) -> None:
        send(packet)
        wire.append((clock.now_ns, packet))

    monkeypatch.setattr(transport, "send", observe)
    with midi.Output(bpm=120) as out:
        monkeypatch.setattr(out, "_playback_clock", clock)
        out.send(
            Chord(
                TimedNote(duration="2 beats", note=60),
                TimedNote(duration=1, note=64, velocity=75, start=0.02).bend(
                    at=0.5, semitones=2
                ),
            ),
            TimedNote(duration="0 ms", note=67),
        )
    setup = midi1.expand(ZoneConfiguration(manager_channel=1, members=2))
    teardown = midi1.expand(ZoneConfiguration(manager_channel=1, members=0))
    assert wire[: len(setup)] == [(0, midi1.encode(m)) for m in setup]
    assert wire[-len(teardown) - 2 : -2] == [
        (1_020_000_000, midi1.encode(m)) for m in teardown
    ]
    assert [
        (t, p) for t, p in wire if isinstance(p, bytes) and p[0] & 0xF0 != 0xB0
    ] == [
        (0, b"\xe1\x00\x40"),
        (0, b"\xe2\x00\x40"),
        (0, b"\x91\x3c\x5a"),
        (20_000_000, b"\x92\x40\x4b"),
        (520_000_000, b"\xe2\x55\x42"),
        (1_000_000_000, b"\x81\x3c\x00"),
        (1_000_000_000, b"\xe1\x00\x40"),
        (1_020_000_000, b"\x82\x40\x00"),
        (1_020_000_000, b"\xe2\x00\x40"),
        (1_020_000_000, b"\x90\x43\x5a"),
        (1_020_000_000, b"\x80\x43\x00"),
    ]


def test_bend_outside_note_fails_before_sending(transport: NativeConnection) -> None:
    with pytest.raises(events.PlaybackError, match="bend offset"):
        midi.Output(bpm=120).send(
            TimedNote(duration=1, note=60).bend(at=1, semitones=2)
        )
    assert transport.packets() == []


@pytest.mark.parametrize(
    ("gap", "bpm", "step"),
    [
        (0.1, None, 100_000_000),
        (0.1, 120, 100_000_000),
        ("100 ms", "120 bpm", 100_000_000),
        ("1 / 2 beat", "500 ms / beat", 250_000_000),
    ],
)
def test_with_gap_schedules_sysex_and_trailing_wait(
    transport: NativeConnection,
    monkeypatch: pytest.MonkeyPatch,
    gap: float | str,
    bpm: int | str | None,
    step: int,
) -> None:
    from middy import _native

    deadlines: list[int] = []

    def sequence(
        send: Callable[[object], None],
        prepare: Callable[[], Iterable[tuple[int, object, bool, int | None]]],
        **options: object,
    ) -> None:
        for t, m, _, _ in prepare():
            deadlines.append(t)
            if m is not None:
                send(m)

    monkeypatch.setattr(_native, "output_sequence", sequence)
    message = messages.SysEx(data=b"\x7d")
    with midi.Output(bpm=bpm) as out:
        out.send(events.with_gap(iter([message, message]), gap))
    assert deadlines == [0, step, 2 * step]
    assert transport.packets() == [b"\xf0\x7d\xf7"] * 2


@pytest.mark.parametrize(
    "delay", [1, "1 s", -1, True, float("inf"), float("nan"), "3 Hz", "2 beats"]
)
def test_bare_delay_rejects_the_whole_call_before_sending(
    transport: NativeConnection,
    delay: float | str,
) -> None:
    with midi.Output() as out:
        with pytest.raises(events.PlaybackError, match="Rest") as caught:
            out.send(messages.NoteOn(60), delay, metrics=True)  # ty: ignore[invalid-argument-type]
        report = caught.value.report
        assert report.sent_events == 0
        assert report.lateness is not None and report.lateness.count == 0
    assert transport.packets() == []


def test_cleanup_resets_only_changed_controls_and_tracks_raw_packets(
    transport: NativeConnection,
) -> None:
    with midi.Output() as out:
        out.send(b"\x90\x3c\x5a", messages.NoteOn(61, 0))
        out.send(
            messages.PitchBend(200),
            messages.ChannelPressure(40),
            messages.PolyPressure(60, 20),
        )
        for controller in [1, 64, 66, 67, 7, 10, 11]:
            out.send(messages.ControlChange(controller, 100))
        out.send(messages.ControlChange(1, 0))
        sent = transport.packets()
    assert len(sent) == 13
    assert transport.packets() == [
        b"\x80\x3c\x00",
        b"\xb0\x40\x00",
        b"\xb0\x42\x00",
        b"\xb0\x43\x00",
        b"\xe0\x00\x40",
        b"\xd0\x00",
        b"\xa0\x3c\x00",
    ]


def test_cleanup_orders_channels_and_notes_and_preserves_held_counts(
    transport: NativeConnection,
) -> None:
    with midi.Output() as out:
        out.send(
            messages.NoteOn(70, channel=3),
            messages.NoteOn(65, channel=1),
            messages.NoteOn(60, channel=1),
            messages.NoteOn(60, channel=1),
            messages.NoteOff(60, channel=1),
        )
        transport.packets()
    assert transport.packets() == [b"\x80\x3c\x00", b"\x80\x41\x00", b"\x82\x46\x00"]


def test_cleanup_runs_on_body_failure_and_always_closes_transport(
    transport: NativeConnection,
) -> None:
    transport.fail_release = True
    with pytest.raises(ExceptionGroup) as failure:
        with midi.Output() as out:
            out.send(messages.NoteOn(60))
            raise ValueError("body failed")
    assert [type(e) for e in failure.value.exceptions] == [ValueError, midi.SendError]
    assert transport.closed


def test_compound_failure_cleanup_uses_confirmed_prefix(
    transport: NativeConnection,
) -> None:
    transport.partial = 1
    with pytest.raises(events.PlaybackError) as caught:
        with midi.Output() as out:
            out.send(messages.ControlChange(1, 128, resolution=14))
    assert isinstance(caught.value.__cause__, midi.CompoundSendError)
    assert transport.packets() == [b"\xb0\x01\x01", b"\xb0\x01\x00"]
    assert transport.closed


def test_empty_port_patterns_are_rejected_before_discovery() -> None:
    with pytest.raises(ValueError, match="port"):
        midi.Input(port="")
    with pytest.raises(ValueError, match="port"):
        midi.Output(port="")


@pytest.mark.parametrize(
    "window", [True, -0.5, float("inf"), "1 beat", "0.5 ns", 2**64]
)
def test_invalid_output_reconnect_window_fails_before_discovery(
    window: float | str, monkeypatch: pytest.MonkeyPatch
) -> None:
    def unexpected(**settings: object) -> None:
        pytest.fail("invalid output settings opened a transport")

    monkeypatch.setattr(_native, "Output", unexpected)
    with pytest.raises(ValueError, match="reconnect_window"):
        midi.Output(reconnect_window=window)


@pytest.mark.parametrize("window", [0, "750 ms"])
def test_output_recovery_settings_round_trip_without_opening(
    window: float | str,
) -> None:
    output = midi.Output(reconnect_window=window)
    copy = midi.Output(**output.model_dump())
    assert copy.recover and copy.reconnect_window == window
    snapshot = copy.recovery
    assert snapshot.buffered == snapshot.pending == snapshot.dropped == 0
    copy.close()
    assert copy.recovery.uncertain == 0


@pytest.mark.parametrize(
    ("outcome", "expected"),
    [
        (_native.DeliveryOutcome.Sent, (1, 0, 0, 0)),
        (_native.DeliveryOutcome.Buffered, (0, 1, 0, 0)),
        (_native.DeliveryOutcome.Dropped, (0, 0, 1, 0)),
        (_native.DeliveryOutcome.Uncertain, (0, 0, 0, 1)),
    ],
)
def test_immediate_recovery_counts_match_the_delivery_outcome(
    transport: NativeConnection,
    outcome: _native.DeliveryOutcome,
    expected: tuple[int, int, int, int],
) -> None:
    transport.outcome = outcome
    with midi.Output() as output:
        report = output.send(messages.NoteOn(60), metrics=True)
        assert transport.followed == (None, 0.5)
        assert transport.immediate == [b"\x90\x3c\x5a"]
        assert (
            report.sent_events,
            report.buffered_events,
            report.dropped_events,
            report.uncertain_events,
        ) == expected
        assert report.lateness is not None
        assert report.lateness.count == report.sent_events
        assert transport.packets() == ([b"\x90\x3c\x5a"] if expected[0] else [])


def test_compound_scheduled_and_forwarded_sends_use_strict_delivery(
    transport: NativeConnection,
) -> None:
    transport.outcome = _native.DeliveryOutcome.Buffered
    source = testing.Input(stream="keys")
    source.inject(b"\x80\x3d\x00\xf4", clock=events.Clock(identity="keys"))
    with midi.Output() as output:
        command = messages.ControlChange(7, 129, resolution=14)
        assert output.send(command).sent_events == 1
        assert output.send([messages.ProgramChange(4)]).sent_events == 1
        assert source.forward_to(output, duration=0.1).confirmed == 1
        assert transport.followed == (None, 0.5)
        assert transport.immediate == []
        assert transport.packets() == [
            b"\xb0\x07\x01",
            b"\xb0\x27\x01",
            b"\xc0\x03",
            b"\x80\x3d\x00",
        ]


def test_two_stage_connection_and_close_are_idempotent(
    transport: NativeConnection,
) -> None:
    client = midi.Output(channel=4)
    with client.connect(client.ports()[0]) as out:
        out.send(messages.NoteOn(60))
        assert transport.immediate == [] and transport.followed is None
    out.close()
    assert transport.packets() == [b"\x93\x3c\x5a", b"\x83\x3c\x00"]
    with pytest.raises(events.PlaybackError):
        out.send(messages.NoteOn(60))


def test_bank_selection_inherits_output_channel(transport: NativeConnection) -> None:
    command = messages.ProgramChange(12, channel=7, bank_msb=0, bank_lsb=0)
    with midi.Output(channel=3) as out:
        out.send(command)
    assert command.channel == 7
    assert transport.packets() == [b"\xb2\x00\x00", b"\xb2\x20\x00", b"\xc2\x0b"]


def test_full_notes_and_rests_schedule_beats_and_release_before_next_attack(
    transport: NativeConnection,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    clock = testing.ManualClock()
    note = messages.TimedNote(1, 60)
    with midi.Output(bpm=120, channel=2) as out:
        monkeypatch.setattr(out, "_playback_clock", clock)
        out.send(
            note,
            messages.TimedNote(0.5, 60, 70),
            messages.Rest("1 beat"),
            messages.TimedNote("250ms", 64, channel=3),
        )
    assert note.channel is None
    assert clock.deadlines_ns == [
        0,
        1_000_000_000,
        1_500_000_000,
        2_000_000_000,
        2_250_000_000,
        2_250_000_000,
    ]
    assert transport.packets() == [
        b"\x91\x3c\x5a",
        b"\x81\x3c\x00",
        b"\x91\x3c\x46",
        b"\x81\x3c\x00",
        b"\x91\x40\x5a",
        b"\x81\x40\x00",
    ]


def test_full_note_defaults_to_seconds_and_interrupt_cleanup_releases_it(
    transport: NativeConnection,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from middy import _native

    def sequence(
        send: Callable[[object], None],
        prepare: Callable[[], Iterable[tuple[int, object, bool, int | None]]],
        **options: object,
    ) -> None:
        timeline = [(t, m) for t, m, _, _ in prepare()]
        assert [t for t, _ in timeline] == [0, 500_000_000, 500_000_000]
        send(timeline[0][1])
        raise KeyboardInterrupt

    monkeypatch.setattr(_native, "output_sequence", sequence)
    with pytest.raises(KeyboardInterrupt):
        with midi.Output() as out:
            out.send(messages.TimedNote(0.5, 60))
    assert transport.packets() == [b"\x90\x3c\x5a", b"\x80\x3c\x00"]
    assert transport.closed


def test_fractional_beat_deadlines_round_totals_without_drift(
    transport: NativeConnection,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from middy import _native

    deadlines: list[int] = []

    def sequence(
        send: Callable[[object], None],
        prepare: Callable[[], Iterable[tuple[int, object, bool, int | None]]],
        **options: object,
    ) -> None:
        timeline = [(t, m) for t, m, _, _ in prepare()]
        deadlines.extend(t for t, _ in timeline)

    monkeypatch.setattr(_native, "output_sequence", sequence)
    with midi.Output(bpm=123) as out:
        out.send(*(messages.TimedNote("1/3 beat", 60) for _ in range(123)))
    assert deadlines[-1] == 20_000_000_000
    assert deadlines[1] == 162_601_626


def test_authored_beat_period_is_exact_and_snapshotted_per_send() -> None:
    with testing.Output(bpm="7 ms / beat") as output:
        assert output.bpm == 60_000 / 7

        def source() -> Iterator[messages.Rest]:
            output.bpm = "13 ms / beat"
            yield messages.Rest("1 beat")

        note = messages.TimedNote("1 beat", 60)
        report = output.send(source(), note)
        assert report.rounded_events == 0
        assert output.clock.now_ns == 14_000_000
        assert output.bpm == 60_000 / 13

        report = output.send(note)
        assert report.rounded_events == 0
        assert output.clock.now_ns == 27_000_000


def test_beats_default_to_120_bpm() -> None:
    assert middy.bpm is None
    with testing.Output() as output:
        output.send(TimedNote("1 beat", "C4"), messages.Rest("1 beat"))
        assert output.clock.now_ns == 1_000_000_000


@pytest.mark.parametrize("create", [midi.Output, testing.Output])
def test_output_inherits_global_tempo_until_overridden(
    create: Callable[[], midi.PlaybackOutput], monkeypatch: pytest.MonkeyPatch
) -> None:
    output = create()
    monkeypatch.setattr(middy, "bpm", 90)
    assert output.bpm == 90
    assert output.bpm_override is None
    output.bpm = "60 bpm"
    middy.bpm = 100
    assert output.bpm == output.bpm_override == 60
    output.bpm = None
    assert output.bpm == 100
    assert output.bpm_override is None
    middy.bpm = None
    assert output.bpm == 120
    output.close()


def test_send_snapshots_the_exact_global_tempo(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(middy, "bpm", "7 ms / beat")

    def source() -> Iterator[messages.Rest]:
        middy.bpm = "60 bpm"
        yield messages.Rest("1 beat")

    with testing.Output() as output:
        assert output.bpm == 60_000 / 7
        note = TimedNote("1 beat", "C4")
        report = output.send(source(), note, messages.Rest(0.1))
        assert report.rounded_events == 0
        assert output.clock.now_ns == 114_000_000
        output.send(note)
        assert output.clock.now_ns == 1_114_000_000


@pytest.mark.parametrize("bpm", [0, -1, float("inf"), float("nan"), True, "fast"])
def test_invalid_tempo_is_rejected(transport: NativeConnection, bpm: object) -> None:
    with pytest.raises((ValueError, TypeError)):
        midi.Output(bpm=bpm)  # ty: ignore[invalid-argument-type]
    with pytest.raises((ValueError, TypeError)):
        middy.bpm = bpm  # ty: ignore[invalid-assignment]
    assert middy.bpm is None


def test_only_explicit_beat_rests_follow_tempo(
    transport: NativeConnection,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from middy import _native

    deadlines: list[int] = []

    def sequence(
        send: Callable[[object], None],
        prepare: Callable[[], Iterable[tuple[int, object, bool, int | None]]],
        **options: object,
    ) -> None:
        timeline = [(t, m) for t, m, _, _ in prepare()]
        deadlines.extend(t for t, _ in timeline)

    monkeypatch.setattr(_native, "output_sequence", sequence)
    with midi.Output(bpm=120) as out:
        out.send(
            messages.Rest(1),
            messages.Rest("1"),
            messages.Rest("500 ms"),
            messages.Rest("1 beat"),
        )
    assert deadlines == [3_000_000_000]


def test_full_note_releases_at_its_deadline_before_context_exit(
    transport: NativeConnection,
) -> None:
    with midi.Output() as out:
        out.send(messages.TimedNote("2 ms", 60))
        assert transport.packets() == [b"\x90\x3c\x5a", b"\x80\x3c\x00"]
    assert transport.packets() == []


@pytest.mark.parametrize("channel", [None, 1])
def test_output_distinguishes_no_channel_from_explicit_channel_one(
    transport: NativeConnection, channel: int | None
) -> None:
    with midi.Output(channel=channel) as out:
        out.send(messages.ProgramChange(34, channel=3), messages.ProgramChange(81))
    assert transport.packets() == [
        bytes([0xC2 if channel is None else 0xC0, 33]),
        b"\xc0\x50",
    ]


def test_client_play_infers_origin_and_closes_reader_and_output(
    transport: NativeConnection, tmp_path: Path
) -> None:
    from middy import events

    clock = events.Clock(identity="capture")
    path = tmp_path / "rec.middy"
    writer = archive.Writer(path)
    writer.write(clock)
    writer.write(archive.Stream(id="s", label=""))
    writer.write(
        (messages.NoteOn(60, channel=2)).replace(
            stream="s", timestamp=events.Timestamp(ticks=123_000_000_000, clock=clock)
        )
    )
    writer.finish()
    with archive.Reader(path) as reader:
        report = midi.Output().send(reader)
        assert next(reader, None) is None
    assert report.sent_events == 1
    assert transport.closed
    assert transport.packets() == [b"\x91\x3c\x5a", b"\x81\x3c\x00"]
    with pytest.raises(ValueError, match="closed"):
        next(reader)


def test_client_play_accepts_empty_capture(transport: NativeConnection) -> None:
    report = midi.Output().send([])
    assert report.sent_events == 0
    assert not transport.closed


def test_playback_keeps_a_retained_output_available_for_reuse(
    transport: NativeConnection,
) -> None:
    from middy import events

    timestamp = events.Timestamp(ticks=0, clock=events.Clock(identity="capture"))
    note = messages.NoteOn(60, channel=1).replace(timestamp=timestamp)
    with midi.Output() as output:
        assert output.send([note]).sent_events == 1
        assert not output.closed
        assert output.send([note.transpose(7)]).sent_events == 1
        output.send(messages.NoteOff(60), messages.NoteOff(67))
        assert not output.closed
    assert transport.closed
    assert transport.packets() == [
        b"\x90\x3c\x5a",
        b"\x90\x43\x5a",
        b"\x80\x3c\x00",
        b"\x80\x43\x00",
    ]


@pytest.mark.parametrize("connected", [False, True])
def test_output_is_automatically_collected_and_releases_notes(
    transport: NativeConnection,
    connected: bool,
) -> None:
    class ObservedOutput(midi.Output):
        pass

    def open_output() -> weakref.ReferenceType[ObservedOutput]:
        client = ObservedOutput()
        if connected:
            connection = client.__enter__()
            connection.send(messages.NoteOn(60))
        return weakref.ref(client)

    reference = open_output()
    gc.collect()
    assert reference() is None
    if connected:
        assert transport.closed
        assert transport.packets() == [b"\x90\x3c\x5a", b"\x80\x3c\x00"]


def test_playback_accepts_timing_without_source_metadata(
    transport: NativeConnection,
) -> None:
    from middy import events

    note = messages.NoteOn(60, channel=1).replace(
        timestamp=events.Timestamp(ticks=100, clock=events.Clock(identity="score"))
    )
    assert midi.Output().send([note]).sent_events == 1
    assert note.stream is None
    assert transport.packets() == [b"\x90\x3c\x5a", b"\x80\x3c\x00"]


@pytest.mark.parametrize("tick_denominator", [1_000_000_000, 2_000_000_000])
def test_timestamp_before_origin_does_not_open_midi_client(
    monkeypatch: pytest.MonkeyPatch, tick_denominator: int
) -> None:
    def fail_initialization(**settings: object) -> None:
        pytest.fail("invalid playback opened a MIDI client")

    monkeypatch.setattr(_native, "Output", fail_initialization)
    clock = events.Clock(identity="score", tick_denominator=tick_denominator)
    note = messages.NoteOn(60).replace(timestamp=events.Timestamp(ticks=0, clock=clock))
    with pytest.raises(events.PlaybackError, match="precedes") as caught:
        midi.Output().send(
            [note],
            origin=events.Timestamp(ticks=1, clock=clock),
            allow_rounding=True,
        )
    assert caught.value.report.sent_events == 0


@pytest.mark.parametrize(
    ("ticks", "allow_rounding", "deadline", "rounded_events"),
    [(1, True, 1, 0), (6, False, 4, 2)],
)
def test_timestamp_offsets_join_exact_elapsed_before_rounding(
    ticks: int, allow_rounding: bool, deadline: int, rounded_events: int
) -> None:
    clock = events.Clock(identity="half-nanoseconds", tick_denominator=2_000_000_000)
    note = messages.NoteOn(60).replace(
        timestamp=events.Timestamp(ticks=ticks, clock=clock)
    )
    with testing.Output() as output:
        report = output.send(
            messages.Rest("1/2 ns"),
            [note],
            messages.NoteOff(60),
            origin=events.Timestamp(ticks=0, clock=clock),
            allow_rounding=allow_rounding,
        )
        assert report.sent_events == 2
        assert report.rounded_events == rounded_events
        assert output.clock.deadlines_ns == [0, deadline, deadline, deadline]


def test_fractional_timestamp_requires_permission_even_with_exact_final_deadline() -> (
    None
):
    clock = events.Clock(identity="half-nanoseconds", tick_denominator=2_000_000_000)
    note = messages.NoteOn(60).replace(timestamp=events.Timestamp(ticks=1, clock=clock))
    with testing.Output() as output:
        with pytest.raises(events.PlaybackError, match="rounding permission") as caught:
            output.send(
                messages.Rest("1/2 ns"),
                [note],
                origin=events.Timestamp(ticks=0, clock=clock),
            )
        assert caught.value.report.sent_events == 0
        assert output.drain_packets() == []


@pytest.mark.parametrize("run_in_subprocess", [False, True])
@pytest.mark.parametrize("declarations", [False, True])
def test_empty_playback_does_not_initialize_transport(
    monkeypatch: pytest.MonkeyPatch, run_in_subprocess: bool, declarations: bool
) -> None:
    from middy import _native, events

    def fail_initialization(*args: object, **kwargs: object) -> None:
        raise AssertionError("empty playback opened a MIDI client")

    monkeypatch.setattr(_native, "Output", fail_initialization)
    source = (
        [events.Clock(identity="empty"), archive.Stream(id="s", label="")]
        if declarations
        else []
    )
    output = midi.Output(subprocess=run_in_subprocess)
    assert output.send(None).sent_events == 0
    assert output.send([None, None]).sent_events == 0
    report = output.send(iter(source))
    assert report.sent_events == 0
    assert not output.closed
    output.close()


def test_scalar_archive_records_share_preflight_with_adjacent_messages() -> None:
    with testing.Output() as output:
        clock = events.Clock(identity="keys")
        stream = archive.Stream(id="a", label="keys")
        assert output.send(clock, stream).sent_events == 0
        gap = archive.Gap(stream="a", lost=1, reason="lost")
        with pytest.raises(events.PlaybackError, match="input loss") as failure:
            output.send(messages.NoteOn(60), None, stream, gap)
        assert failure.value.report.sent_events == 0
        assert output.drain_packets() == []
        assert output.send(clock, stream, messages.NoteOn(60)).sent_events == 1


def test_send_combines_notes_recorded_timing_and_immediate_messages(
    transport: NativeConnection,
) -> None:
    from middy import events

    clock = events.Clock(identity="recording")
    notes = [
        messages.NoteOn(n, channel=1).replace(
            timestamp=events.Timestamp(ticks=t, clock=clock)
        )
        for n, t in [(62, 1_000_000), (64, 2_000_000)]
    ]
    with midi.Output() as output:
        report = output.send(
            messages.TimedNote("1 ms", 60), notes, messages.NoteOff(62), metrics=True
        )
        assert report.sent_events == 5
        assert report.lateness is not None and report.lateness.count == 5
        assert not report.cancelled
        assert not callable(output)
        assert not hasattr(output, "play")
        assert transport.packets() == [
            b"\x90\x3c\x5a",
            b"\x80\x3c\x00",
            b"\x90\x3e\x5a",
            b"\x90\x40\x5a",
            b"\x80\x3e\x00",
        ]


@pytest.mark.parametrize("timed_first", [False, True])
def test_send_rejects_mixed_timing_and_retains_confirmed_progress(
    transport: NativeConnection, timed_first: bool
) -> None:
    from middy import events

    plain = messages.NoteOn(60, channel=1)
    timed = plain.replace(
        timestamp=events.Timestamp(ticks=0, clock=events.Clock(identity="s"))
    )
    source = [timed, plain] if timed_first else [plain, timed]
    with midi.Output() as output:
        with pytest.raises(events.PlaybackError, match="mix") as caught:
            output.send(source)
        if timed_first:
            assert caught.value.report.sent_events == 1
            assert transport.packets() == [b"\x90\x3c\x5a"]
        else:
            assert transport.packets() == []


def test_cancelled_send_does_not_consume_source_or_open_ports(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from middy import _native, events

    def no_ports(**settings: object) -> None:
        raise AssertionError("cancelled send opened a client")

    def source() -> Iterator[messages.Message]:
        raise AssertionError("cancelled send consumed its source")
        yield messages.NoteOn(60)

    monkeypatch.setattr(_native, "Output", no_ports)
    cancel = events.Cancellation()
    cancel.cancel()
    report = midi.Output().send(source(), cancel=cancel, metrics=True)
    assert report.cancelled and report.sent_events == 0
    assert report.lateness is not None and report.lateness.count == 0


def test_send_failure_keeps_original_type_and_report(
    transport: NativeConnection,
) -> None:
    transport.fail_release = True
    output = midi.Output()
    with pytest.raises(events.PlaybackError) as caught:
        output.send(messages.TimedNote(0, 60))
    assert caught.value.report.sent_events == 1
    assert isinstance(caught.value.__cause__, midi.SendError)
    transport.fail_release = False
    output.close()


def test_scalar_note_report_counts_rounded_deadlines(
    transport: NativeConnection,
) -> None:
    with midi.Output(bpm=120_000_000_000) as output:
        report = output.send(messages.TimedNote("1 beat", 60))
        assert report.sent_events == 2
        assert report.rounded_events == 1


@pytest.mark.parametrize("recover", [True, False])
def test_simultaneous_notes_retain_progress_and_cleanup(
    transport: NativeConnection,
    recover: bool,
) -> None:
    output = midi.Output(channel=1, recover=recover)
    transport.partial = 1
    with pytest.raises(events.PlaybackError) as failure:
        output.send(messages.NoteOn(60), messages.NoteOn(64), messages.NoteOn(67))
    assert failure.value.report.sent_events == 1
    assert isinstance(failure.value.__cause__, midi.SendError)
    assert transport.packets() == [b"\x90\x3c\x5a"]
    output.close()
    assert transport.packets() == [b"\x80\x3c\x00"]


@pytest.mark.parametrize("metrics", [False, True])
@pytest.mark.parametrize("fail", [False, True])
def test_batch_and_individual_dispatch_agree_on_progress_lateness_and_cleanup(
    transport: NativeConnection,
    monkeypatch: pytest.MonkeyPatch,
    metrics: bool,
    fail: bool,
) -> None:
    output = midi.Output(recover=False)
    clock = testing.ManualClock(now_ns=100)
    monkeypatch.setattr(output, "_playback_clock", clock)
    send = transport.send
    batch = Mock(wraps=transport.send_byte_batch)
    monkeypatch.setattr(transport, "send_byte_batch", batch)

    def delayed_send(packet: bytes) -> None:
        clock.advance(7)
        if fail and packet[0] == 0xC2:
            raise midi.SendError("program change failed")
        send(packet)

    monkeypatch.setattr(transport, "send", delayed_send)
    values = (
        messages.NoteOn(60, channel=1),
        messages.ControlChange(64, 100, channel=2),
        messages.ProgramChange(4, channel=3),
        messages.NoteOff(60, channel=1),
    )
    if fail:
        with pytest.raises(events.PlaybackError) as failure:
            output.send(*values, metrics=metrics)
        assert isinstance(failure.value.__cause__, midi.SendError)
        report = failure.value.report
    else:
        report = output.send(*values, metrics=metrics)
    assert batch.call_count == int(not metrics)
    assert report.sent_events == (2 if fail else 4)
    assert report.max_lateness_ns == (7 if fail else 21)
    expected = [b"\x90\x3c\x5a", b"\xb1\x40\x64"]
    if not fail:
        expected.extend([b"\xc2\x03", b"\x80\x3c\x00"])
    assert transport.packets() == expected
    output.close()
    assert transport.packets() == ([b"\x80\x3c\x00"] if fail else []) + [
        b"\xb1\x40\x00"
    ]


def test_mixed_channel_batches_follow_deadlines_and_stop_at_128_packets(
    transport: NativeConnection, monkeypatch: pytest.MonkeyPatch
) -> None:
    output = midi.Output(recover=False)
    clock = testing.ManualClock()
    monkeypatch.setattr(output, "_playback_clock", clock)
    transport.sink = testing._PacketOutput(packet_limit=132)
    batches: list[tuple[int, tuple[bytes, ...]]] = []
    send_byte_batch = transport.send_byte_batch

    def record_batch(
        packets: tuple[bytes, ...], *, dispatch: _native.BatchDispatch | None = None
    ) -> None:
        batches.append((clock.now_ns, packets))
        send_byte_batch(packets, dispatch=dispatch)

    monkeypatch.setattr(transport, "send_byte_batch", record_batch)
    pair = (b"\xc2\x04", b"\xb1\x40\x00")
    with output:
        report = output.send(
            messages.Rest("1 ms"), *pair * 65, messages.Rest("1 ms"), *pair
        )

    assert report.sent_events == 132 and report.max_lateness_ns == 0
    assert batches == [(1_000_000, pair * 64), (1_000_000, pair), (2_000_000, pair)]
    assert transport.packets() == list(pair * 66)


def test_tracker_limit_reports_lateness_of_last_sent_packet(
    transport: NativeConnection, monkeypatch: pytest.MonkeyPatch
) -> None:
    output = midi.Output(recover=False)
    clock = testing.ManualClock()
    monkeypatch.setattr(output, "_playback_clock", clock)
    tracker = cast(_clients.Output, output)._output.send_lock
    for _ in range(4095):
        tracker.feed(b"\x90\x3c\x5a")
    send = transport.send

    def delayed_send(packet: bytes) -> None:
        clock.advance(7)
        send(packet)

    monkeypatch.setattr(transport, "send", delayed_send)
    with (
        output,
        pytest.raises(events.PlaybackError, match="held note limit") as failure,
    ):
        try:
            output.send(b"\xc0\x04", b"\x90\x3e\x5a", b"\x90\x40\x5a")
        finally:
            tracker.feed(b"\xb0\x7b\x00")

    assert failure.value.report.sent_events == 2
    assert failure.value.report.max_lateness_ns == 7
    assert transport.packets() == [b"\xc0\x04", b"\x90\x3e\x5a"]


def test_immediate_send_obeys_the_same_manual_clock_as_a_sequence(
    transport: NativeConnection, monkeypatch: pytest.MonkeyPatch
) -> None:
    clock = testing.ManualClock()
    with midi.Output() as output:
        monkeypatch.setattr(output, "_playback_clock", clock)
        ticks = iter((0, 100))
        monkeypatch.setattr(_clients, "monotonic_ns", lambda: next(ticks))
        message = messages.ProgramChange(4)
        direct = output.send(message)
        scheduled = output.send([message])
        assert direct.max_lateness_ns == scheduled.max_lateness_ns == 0
        assert transport.packets() == [b"\xc0\x03"] * 2


@pytest.mark.parametrize(
    ("message", "limit"),
    [
        (messages.NoteOn(60, channel=2), 3),
        (messages.NoteOn(60, channel=2), 2),
        (messages.TimingClock(), 1),
        (b"\x91\x3c\x5a", 3),
        (messages.ProgramChange(4), 2),
        (messages.ControlChange(7, 10000, 2, resolution=14), 6),
        (messages.NoteOn(60, group=1), 3),
        (midi.UmpWords(words=(0x20B10740,)), 4),
        (midi.UmpWords(words=(0x20B10740,)), 3),
    ],
)
def test_immediate_and_scheduled_sends_agree_on_wire_progress_and_cleanup(
    transport: NativeConnection,
    monkeypatch: pytest.MonkeyPatch,
    message: messages.Message | bytes | midi.UmpWords,
    limit: int,
) -> None:
    encoding = (
        midi.Encoding.Ump
        if isinstance(message, midi.UmpWords)
        else midi.Encoding.Midi1Bytes
    )
    sequence = Mock(wraps=_native.output_sequence)
    monkeypatch.setattr(_native, "output_sequence", sequence)
    results = []
    for scheduled in (False, True):
        transport.closed = False
        transport.sink = testing._PacketOutput(encoding=encoding)
        with midi.Output(
            encoding=encoding, channel=5, sequence_byte_limit=limit
        ) as output:
            cause = None
            try:
                report = output.send([message] if scheduled else message)
            except events.PlaybackError as error:
                report = error.report
                cause = type(error.__cause__)
            sent = transport.packets()
        assert sequence.call_count == int(scheduled)
        results.append((sent, transport.packets(), report.sent_events, cause))
    assert results[0] == results[1]


def test_immediate_send_respects_byte_limit_and_metrics(
    transport: NativeConnection,
) -> None:
    with midi.Output(sequence_byte_limit=1) as output:
        with pytest.raises(events.PlaybackError) as failure:
            output.send(b"\x90\x3c\x5a")
        assert failure.value.report.sent_events == 0
        report = output.send(b"\xf8", metrics=True)
        assert report.sent_events == 1 and report.lateness is not None
        assert report.lateness.count == 1
        assert transport.packets() == [b"\xf8"]


def test_immediate_send_dispatches_without_a_timeline(
    transport: NativeConnection, monkeypatch: pytest.MonkeyPatch
) -> None:
    def unexpected_sequence(*args: object, **kwargs: object) -> None:
        pytest.fail("immediate send built a playback timeline")

    monkeypatch.setattr(_native, "output_sequence", unexpected_sequence)
    output = midi.Output(channel=2)
    report = output.send(messages.NoteOn(60))
    assert report.sent_events == 1
    assert not report.cancelled
    assert report.rounded_events == 0
    assert report.lateness is None
    assert transport.packets() == [b"\x91\x3c\x5a"]

    transport.fail_release = True
    with pytest.raises(events.PlaybackError, match="release failed") as failure:
        output.send(messages.NoteOff(60))
    assert isinstance(failure.value.__cause__, midi.SendError)
    assert failure.value.report.sent_events == 0
    assert transport.packets() == []

    transport.fail_release = False
    output.close()
    assert transport.packets() == [b"\x81\x3c\x00"]


def test_immediate_send_cancelled_while_opening_sends_nothing(
    transport: NativeConnection,
) -> None:
    cancel = events.Cancellation()
    transport.before_open = cancel.cancel
    with midi.Output() as output:
        report = output.send(messages.NoteOn(60), cancel=cancel, metrics=True)
        assert report.cancelled and report.sent_events == 0
        assert report.lateness is not None and report.lateness.count == 0
        assert transport.packets() == []


def test_root_api_sends_a_full_note(transport: NativeConnection) -> None:
    import middy as md

    report = md.Output().send(md.TimedNote("500 ms", 60))
    assert report.sent_events == 2
    assert transport.packets() == [b"\x90\x3c\x5a", b"\x80\x3c\x00"]
    assert transport.closed

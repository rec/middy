"""Source-local timing, typed adapters, recording and supervised cancellation."""

import gc
import weakref
from collections.abc import Callable, Iterable, Iterator
from doctest import DocTestParser, DocTestRunner
from inspect import getdoc
from io import BytesIO
from pathlib import Path
from threading import Event, Thread
from time import monotonic
from typing import Self, cast

import pytest
from pydantic import PrivateAttr

from middy import _native, archive, events, files, inspection, messages, midi, ump


@pytest.mark.parametrize("read", ["receive", "iterate", "batch"])
def test_failure_opening_input_implicitly_is_terminal(
    monkeypatch: pytest.MonkeyPatch, read: str
) -> None:
    attempts = 0

    def unavailable(**settings: object) -> None:
        nonlocal attempts
        attempts += 1
        raise midi.InitError("backend unavailable")

    monkeypatch.setattr(_native, "Input", unavailable)
    source = midi.Input()
    with pytest.raises(midi.InitError) as failure:
        if read == "iterate":
            next(iter(source))
        elif read == "batch":
            next(source.batches())
        else:
            source.receive(timeout=0)
    assert source.closed and source.failure is failure.value
    with pytest.raises(midi.InitError, match="backend unavailable"):
        source.receive(timeout=0)
    items = source.items()
    with pytest.raises(midi.InitError, match="backend unavailable"):
        next(items)
    assert list(items) == []
    assert attempts == 1


def test_input_failure_retains_the_worker_error_from_discovery(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    failure = midi.ConnectError("discovery worker failed")

    class Client:
        worker_failure = failure

        def __init__(self, **settings: object) -> None:
            pass

        def ports(self) -> list[midi.Port]:
            raise failure

    monkeypatch.setattr(_native, "Input", Client)
    source = midi.Input(subprocess=True)
    with pytest.raises(midi.ConnectError) as caught:
        source.ports()

    assert source.failure is caught.value and source.closed
    source.close()
    assert source.failure is caught.value
    assert not hasattr(source, "worker_failure")


def test_input_can_open_after_a_failed_clock_lookup(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    def unavailable(**settings: object) -> None:
        raise midi.InitError("backend unavailable")

    with monkeypatch.context() as patch:
        patch.setattr(_native, "Input", unavailable)
        source = midi.Input()
        stream = source.stream
        with pytest.raises(midi.InitError, match="backend unavailable"):
            _ = source.clock
        assert not source.closed and source.failure is None

    clock = source.clock
    assert source.stream == stream
    assert len(iterable_input) == 1
    assert source.receive(timeout=0) == messages.NoteOn(60, 100, 1)
    source.close()
    assert source.clock == clock


def test_wait_for_returns_false_on_cancellation() -> None:
    token = events.Cancellation()
    assert token.wait_for(0)
    token.cancel()
    assert not token.wait_for(0)


def test_close_during_open_retires_late_connection(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    opening, resume = Event(), Event()
    capture_clock = clock()
    closed: list[bool] = []
    errors: list[str] = []

    class Connection:
        clock = capture_clock
        dropped_packets = 0
        worker_failure = None
        last_packet_time = None
        closed = False

        def close(self) -> None:
            self.closed = True
            closed.append(True)

    class Client:
        def __init__(self, **kwargs: object) -> None:
            pass

        def create_virtual(self, *args: object) -> Connection:
            opening.set()
            assert resume.wait(5)
            return Connection()

    monkeypatch.setattr(_native, "Input", Client)
    source = midi.Input()

    def connect() -> None:
        try:
            source.create_virtual("test")
        except midi.StateError as error:
            errors.append(str(error))

    thread = Thread(target=connect)
    thread.start()
    try:
        assert opening.wait(5)
        with pytest.raises(midi.StateError):
            source.create_virtual("second")
        source.close()
    finally:
        resume.set()
        thread.join(5)
    assert source.closed and closed == [True]
    assert errors == ["input closed during open"]


def test_invalid_recording_limits_leave_previous_take_intact(tmp_path: Path) -> None:
    path = tmp_path / "take.middy"
    path.write_bytes(b"previous")
    with pytest.raises(OSError, match="limit"):
        archive.Recorder(
            path, clock=clock(), stream="s", payload_limit=14, overwrite=True
        )
    assert path.read_bytes() == b"previous"


def test_file_recording_shortens_only_the_trailer_reason(tmp_path: Path) -> None:
    path = tmp_path / "take.middy"
    recorder = archive.Recorder(path, clock=clock(), stream="s", payload_limit=100)
    reason = "é" * 50
    recorder.fail(reason)
    report = recorder.stop()
    assert not report.complete and report.failure == reason
    with archive.Reader(path, payload_limit=100) as reader:
        for _ in range(report.records):
            next(reader)
        with pytest.raises(OSError, match="incomplete capture: " + "é" * 42 + "$"):
            next(reader)


def test_unopened_diagnostics_remain_readable_without_native_initialization(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    def unexpected(**settings: object) -> None:
        raise AssertionError("diagnostics initialized native MIDI")

    monkeypatch.setattr(_native, "Input", unexpected)
    monkeypatch.setattr(_native, "Output", unexpected)
    source = midi.Input()
    output = midi.Output()
    assert not source.closed and not output.closed
    assert source.dropped_packets == 0
    assert source.failure is None
    assert source.last_packet_time is None and source.recording_report is None
    source.close()
    output.close()
    assert source.closed and output.closed
    assert source.dropped_packets == 0 and source.failure is None
    assert source.last_packet_time is None and source.recording_report is None
    assert source.stream
    with pytest.raises(midi.StateError):
        _ = source.clock


def clock() -> events.Clock:
    return events.Clock(
        identity="c", backend=midi.Backend.CoreMidi, mode=midi.TimestampMode.Absolute
    )


def packet(
    data: bytes | midi.UmpWords, sequence: int, ticks: int
) -> events.ReceivedPacket:
    return events.ReceivedPacket(
        timestamp_ns=ticks, clock=clock(), packet=data, sequence=sequence
    )


def event(ticks: int) -> messages.Message:
    return (messages.NoteOn(channel=1, note=60, velocity=100)).replace(
        stream="s", timestamp=events.Timestamp(ticks=ticks, clock=clock())
    )


def test_native_packet_spans_use_completion_time_without_realtime_contamination() -> (
    None
):
    decoder = events.PacketDecoder(stream="s", encoding=midi.Encoding.Midi1Bytes)
    assert decoder.feed(packet(b"\x90\x3c", 0, 10)) == []
    result = decoder.feed(packet(b"\xf8\x64\x3d\x65", 1, 20))
    assert len(result) == 3
    first, note, running = result
    assert isinstance(first, messages.Message) and first.span is not None
    assert first.span.first_packet == first.span.last_packet == 1
    assert (
        isinstance(note, messages.Message)
        and note.timestamp is not None
        and note.span is not None
    )
    assert note.timestamp.ticks == 20
    assert (
        note.span.first_timestamp is not None and note.span.first_timestamp.ticks == 10
    )
    assert (note.span.first_packet, note.span.last_packet) == (0, 1)
    assert (
        isinstance(running, messages.Message)
        and running.span is not None
        and running.span.first_packet == 1
    )
    decoder.reset()
    assert decoder.feed(packet(b"\x90\x3c", 2, 30)) == []
    lost = decoder.feed(packet(b"\x64", 4, 40))
    assert (
        isinstance(lost[0], events.StreamDiagnostic)
        and lost[0].kind == "loss"
        and lost[0].lost == 1
    )
    assert not any(isinstance(v, messages.Message) for v in lost)


def test_ump_framing_and_typed_send_never_downgrade_or_send_opaque_values() -> None:
    decoder = events.PacketDecoder(stream="u", encoding=midi.Encoding.Ump)
    assert decoder.feed(packet(midi.UmpWords(words=(0x40903C00,)), 0, 1)) == []
    value = decoder.feed(packet(midi.UmpWords(words=(0xFFFF0000,)), 1, 2))[0]
    assert isinstance(value, messages.Message) and isinstance(value, messages.NoteOn)
    assert value.span is not None and value.span.first_packet == 0
    with pytest.raises(midi.CapabilityError):
        _native.prepare_output(midi.Encoding.Midi1Bytes, value)
    opaque = ump.decode((0x60000000,), preserve_undecodable=True)
    with pytest.raises(midi.CapabilityError, match="opaque"):
        _native.prepare_output(midi.Encoding.Ump, opaque)


def test_clock_mapping_and_rounding_require_explicit_policy() -> None:
    fractional = events.Clock(
        identity="fraction", tick_numerator=1, tick_denominator=3, origin="test"
    )
    a = event(0).replace(timestamp=events.Timestamp(ticks=0, clock=fractional))
    b = a.replace(timestamp=events.Timestamp(ticks=1, clock=fractional))
    with pytest.raises(ValueError, match="unmapped"):
        events.PlaybackPlan(origin=events.Timestamp(ticks=0, clock=clock())).deadline(a)
    mapping = events.ClockMapping(source=fractional, target=clock())
    planner = events.PlaybackPlan(
        origin=events.Timestamp(ticks=0, clock=clock()), mappings=[mapping]
    )
    assert planner.deadline(a).delay_ns == 0
    with pytest.raises(ValueError, match="rounding"):
        planner.deadline(b)
    planner = events.PlaybackPlan(
        origin=events.Timestamp(ticks=0, clock=fractional), allow_rounding=True
    )
    planner.deadline(a)
    assert planner.deadline(b).delay_ns == 333_333_333


class Sink(midi.Output):
    _sent: list[messages.Message] = PrivateAttr(default_factory=list)
    _fail_at: int | None = PrivateAttr(default=None)

    def __init__(self, fail_at: int | None = None) -> None:
        super().__init__()
        self._fail_at = fail_at

    def _send(self, message: messages.Message) -> None:
        if len(self._sent) == self._fail_at:
            raise midi.SendError("device failed")
        self._sent.append(message)

    def __enter__(self) -> Self:
        return self


def test_playback_cancellation_and_partial_failure_do_not_send_cleanup() -> None:
    sink = Sink(fail_at=1)
    with pytest.raises(events.PlaybackError) as error:
        sink.send(
            [event(0), event(0), event(0)],
            origin=events.Timestamp(ticks=0, clock=clock()),
        )
    assert error.value.report.sent_events == 1 and len(sink._sent) == 1
    assert isinstance(error.value.__cause__, midi.SendError)
    cancel = events.Cancellation()
    cancel.cancel()
    report = sink.send(
        [event(0)], origin=events.Timestamp(ticks=0, clock=clock()), cancel=cancel
    )
    assert report.cancelled and report.sent_events == 0
    sink = Sink()
    cancel = events.Cancellation()
    reports: list[events.PlaybackReport] = []
    worker = Thread(
        target=lambda: reports.append(
            sink.send(
                [event(0), event(60_000_000_000)],
                origin=events.Timestamp(ticks=0, clock=clock()),
                cancel=cancel,
            )
        )
    )
    worker.start()
    cancel.cancel()
    worker.join(2)
    assert not worker.is_alive() and reports[0].cancelled
    assert len(sink._sent) <= 1


def test_recording_preserves_verified_events_and_reports_observed_loss(
    tmp_path: Path,
) -> None:
    path = tmp_path / "capture.middy"
    recorder = archive.Recorder(path, clock=clock(), stream="s")
    assert recorder.record(event(1))
    report = recorder.stop()
    assert report.complete and report.gap_records == 0
    assert recorder.records is None
    reader = archive.Reader(path)
    assert len(list(reader)) == 3 and reader.complete
    previous = path.read_bytes()
    with pytest.raises(FileExistsError):
        archive.Recorder(path, clock=clock(), stream="s")
    assert path.read_bytes() == previous
    recorder = archive.Recorder(path, clock=clock(), stream="s", overwrite=True)
    assert not recorder.record(archive.Gap(stream="s", lost=1, reason="lost input"))
    assert not recorder.stop().complete
    with pytest.raises(OSError, match="incomplete"):
        list(archive.Reader(path))
    recorder = archive.Recorder(
        path, clock=clock(), stream="s", best_effort=True, overwrite=True
    )
    assert recorder.record(archive.Gap(stream="s", lost=1, reason="lost input"))
    report = recorder.stop()
    assert report.complete and report.gap_records == 1
    assert len(list(archive.Reader(path))) == 3


def test_memory_recorder_retains_diagnostics_and_stops_admission() -> None:
    recorder = archive.Recorder(clock=clock(), stream="s")
    assert recorder.records is None
    assert recorder.record(event(1))
    assert recorder.record(archive.Gap(stream="s", lost=1, reason="lost input"))
    assert recorder.record(archive.Discontinuity(stream="s", reason="clock changed"))
    assert recorder.record(event(2))
    report = recorder.stop()
    assert not report.complete and report.failure == "lost input"
    assert report.records == 6 and report.gap_records == 1
    records = recorder.records
    assert records is not None
    assert [r for r in records if isinstance(r, messages.Message)] == [
        event(1),
        event(2),
    ]
    assert not recorder.record(event(3))
    assert recorder.stop().records == report.records
    assert recorder.records == records


@pytest.mark.parametrize("timeout", [True, None, -1, float("inf"), 1e30])
def test_invalid_recorder_stop_timeout_preserves_admission(
    timeout: float | str,
) -> None:
    recorder = archive.Recorder(clock=clock(), stream="s")
    with pytest.raises(ValueError, match="timeout"):
        recorder.stop(timeout=timeout)
    assert recorder.record(event(1))
    report = recorder.stop(timeout="0 ms")
    assert report.complete and report.records == 3


def test_memory_recording_reports_limit_and_transfers_prefix_once() -> None:
    recorder = archive.Recorder(clock=clock(), stream="s", record_limit=3)
    assert recorder.record(event(1))
    assert not recorder.record(event(2))
    report = recorder.stop()
    assert not report.complete
    assert (
        report.failure is not None
        and "memory recording limit exceeded" in report.failure
    )
    prefix = recorder.take_records()
    assert prefix is not None and len(prefix) == report.records == 3
    assert prefix[2] == event(1)
    assert recorder.take_records() is None


def test_oversized_failure_reason_leaves_a_writable_prefix(tmp_path: Path) -> None:
    recorder = archive.Recorder(clock=clock(), stream="s", payload_limit=256)
    assert recorder.record(event(1))
    reason = "é" * 150
    recorder.fail(reason)
    report = recorder.stop()
    assert not report.complete and report.failure == reason
    records = recorder.take_records()
    assert records is not None and len(records) == report.records == 3
    path = tmp_path / "prefix.middy"
    writer = archive.Writer(path, payload_limit=256)
    for record in records:
        writer.write(record)
    writer.finish(complete=False, reason="capture failed")
    with archive.Reader(path, payload_limit=256) as reader:
        assert [next(reader) for _ in records] == records
        with pytest.raises(OSError, match="capture failed"):
            next(reader)


def test_file_recording_reports_automatic_port_metadata(tmp_path: Path) -> None:
    path = tmp_path / "take.middy"
    recorder = archive.Recorder(path, clock=clock(), stream="s")
    port = events.PortInfo(name="Keyboard", backend=midi.Backend.CoreMidi, backend_id=1)
    assert recorder.record(event(1).replace(port=port))
    assert recorder.record(event(2).replace(port=port))
    report = recorder.stop()
    records = list(archive.Reader(path))
    assert report.complete and report.records == len(records) == 5
    assert isinstance(records[2], archive.Metadata)
    assert records[2].key == "middy.port"


def test_memory_recording_stops_without_closing_input(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
) -> None:
    with midi.Input() as receiver:
        recorder = receiver.start_recording()
        assert not hasattr(recorder, "stop")
        iterable_input[0](packet(b"\x90\x3e\x64", 1, 2))
        report = receiver.stop_recording(timeout=0)
        assert report.complete and receiver.recording_report is report
        assert not receiver.closed
        records = recorder.records
        assert records is not None
        assert [r.note for r in records if isinstance(r, messages.NoteOn)] == [60, 62]
        iterable_input[0](packet(b"\x90\x40\x64", 2, 3))
        assert recorder.records == records
        assert receiver.receive(timeout=0) == messages.NoteOn(60, 100, 1)
        # The receive queue remains independent of recording.
        assert receiver.receive(timeout=0) == messages.NoteOn(62, 100, 1)
        assert receiver.receive(timeout=0) == messages.NoteOn(64, 100, 1)


@pytest.mark.parametrize("after_recording", [False, True])
def test_memory_capture_preserves_buffered_prefix_after_receive_overflow(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    after_recording: bool,
) -> None:
    receiver = midi.Input(event_limit=1)
    receiver.connect(receiver.ports()[0])
    if after_recording:
        receiver.start_recording()
        assert receiver.stop_recording(timeout=0).complete
    iterable_input[0](packet(b"\x90\x3e\x64", 1, 2))
    recording = receiver.record(0)
    assert [r.note for r in recording.records if isinstance(r, messages.NoteOn)] == [60]
    failures = [r for r in recording.records if isinstance(r, archive.Discontinuity)]
    assert len(failures) == 1 and "overflow" in failures[0].reason
    assert receiver.recording_report is recording.report
    assert not recording.report.complete


def test_memory_capture_declares_changed_clocks_and_retains_later_events(
    iterable_input: list[Callable[[events.ReceivedPacket], object]], tmp_path: Path
) -> None:
    receiver = midi.Input()
    recorder = receiver.start_recording()
    changed = events.Clock(
        identity="changed",
        backend=midi.Backend.CoreMidi,
        mode=midi.TimestampMode.Absolute,
    )
    iterable_input[0](
        events.ReceivedPacket(
            timestamp_ns=2, clock=changed, packet=b"\x90\x3e\x64", sequence=1
        )
    )
    report = receiver.stop_recording()
    assert not report.complete
    records = recorder.records
    assert records is not None
    assert [r.identity for r in records if isinstance(r, events.Clock)] == [
        "c",
        "changed",
    ]
    assert [r.note for r in records if isinstance(r, messages.NoteOn)] == [60, 62]
    assert len([r for r in records if isinstance(r, archive.Discontinuity)]) == 1
    path = tmp_path / "changed.middy"
    with path.open("wb") as destination:
        writer = archive.Writer(destination)
        for r in records:
            writer.write(r)
        writer.finish()
    reader = archive.Reader(path)
    try:
        assert list(reader) == records
    finally:
        reader.close()
    receiver.close()


def test_replay_rejects_loss_records_and_missing_times() -> None:
    sink = Sink()
    with pytest.raises(events.PlaybackError, match="mix"):
        sink.send(
            [event(0), event(0).replace(timestamp=None)],
            origin=events.Timestamp(ticks=0, clock=clock()),
        )
    stream = BytesIO()
    writer = archive.Writer(stream)
    writer.write(clock())
    writer.write(archive.Stream(id="s", label=""))
    writer.write(archive.Gap(stream="s", lost=1, reason="loss"))
    writer.finish()
    with pytest.raises(events.PlaybackError, match="input loss"):
        sink.send(
            archive.Reader(BytesIO(stream.getvalue())),
            origin=events.Timestamp(ticks=0, clock=clock()),
        )


@pytest.mark.parametrize("lost", [False, True])
def test_typed_capture_reports_a_final_loss_even_without_a_following_packet(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, lost: bool
) -> None:
    callbacks: list[Callable[[events.ReceivedPacket], object]] = []
    capture_clock = clock()

    class Connection:
        closed = False
        worker_failure = None
        dropped_packets = 0
        last_packet_time = None
        clock = capture_clock

        def recording_cutoff(self, complete: Callable[[int, bool], None]) -> None:
            complete(self.dropped_packets, False)

        def close(self) -> None:
            self.closed = True

    connection = Connection()

    class Input:
        def __init__(self, **settings: object) -> None:
            pass

        def create_virtual(
            self,
            name: str,
            callback: Callable[[events.ReceivedPacket], object],
            identity: str,
        ) -> Connection:
            callbacks.append(callback)
            return connection

    monkeypatch.setattr(_native, "Input", Input)
    receiver = midi.Input(subprocess=False).create_virtual("test-only")
    path = tmp_path / "typed.middy"
    receiver.start_recording(path)
    callback = callbacks[0]
    callback(packet(b"\x90\x3c\x64", 0, 1))
    value = receiver.receive(timeout=0)
    assert isinstance(value, messages.Message) and value == event(1)
    connection.dropped_packets = int(lost)
    report = receiver.stop_recording()
    assert report.complete is not lost
    receiver.close()
    assert receiver.closed
    assert receiver.clock == capture_clock
    assert receiver.stream
    assert receiver.dropped_packets == int(lost)
    assert receiver.recording_report == report
    reader = archive.Reader(path)
    values = []
    if lost:
        with pytest.raises(OSError, match="incomplete capture"):
            values.extend(reader)
    else:
        values.extend(reader)
    assert len([v for v in values if isinstance(v, messages.Message)]) == 1
    assert reader.complete is not lost
    reader.close()


@pytest.mark.parametrize("raw", [False, True])
@pytest.mark.parametrize("callback_mode", [False, True])
def test_unified_input_delivers_decoded_messages_or_unchanged_packets(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    raw: bool,
    callback_mode: bool,
) -> None:
    callbacks: list[Callable[[events.ReceivedPacket], object]] = []
    observed: list[object] = []
    capture_clock = clock()

    class Connection:
        closed = False
        worker_failure = None
        dropped_packets = 0
        last_packet_time = None
        clock = capture_clock

        def close(self) -> None:
            self.closed = True

    native_connection = Connection()

    class Client:
        def __init__(self, **settings: object) -> None:
            pass

        def create_virtual(
            self,
            name: str,
            callback: Callable[[events.ReceivedPacket], object],
            identity: str,
        ) -> Connection:
            callbacks.append(callback)
            return native_connection

    monkeypatch.setattr(_native, "Input", Client)
    client = midi.Input(raw=raw, subprocess=False)
    with client.create_virtual(
        "fixture", observed.append if callback_mode else None
    ) as receiver:
        first = packet(b"\xf0\x7d\x01", 0, 100)
        last = packet(b"\x02\xf7", 1, 200)
        callbacks[0](first)
        callbacks[0](last)
        items = receiver.items()
        if callback_mode:
            with pytest.raises(midi.StateError, match="callback"):
                receiver.receive(timeout=0)
        elif raw:
            observed.extend([next(items), next(items)])
        else:
            while (item := receiver.receive(timeout=0)) is not None:
                observed.append(item)
        if raw:
            assert observed == [first, last]
            with pytest.raises(midi.StateError, match="decoded"):
                receiver.start_recording(tmp_path / "raw.middy")
            assert not (tmp_path / "raw.middy").exists()
            native_connection.dropped_packets = 1
            receiver.close()
            diagnostic = observed[-1] if callback_mode else next(items)
            assert isinstance(diagnostic, events.StreamDiagnostic)
            assert diagnostic.kind == "loss"
            assert diagnostic.lost == 1 and diagnostic.packet == 2
            if not callback_mode:
                assert list(items) == []
        else:
            assert len(observed) == 1
            message = observed[0]
            assert isinstance(message, messages.Message)
            assert message == messages.SysEx(b"\x7d\x01\x02")
            assert message.timestamp is not None and message.timestamp.ticks == 200
            assert message.stream == receiver.stream
            assert message.port == events.PortInfo(
                name="fixture",
                backend=midi.Backend.CoreMidi,
                backend_id=0,
                identity=receiver.stream,
            )
            assert message.span is not None
            assert (message.span.first_packet, message.span.last_packet) == (0, 1)
    assert receiver.closed


def test_raw_receive_queue_is_bounded_and_drains_before_reporting_overflow(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    callbacks: list[Callable[[events.ReceivedPacket], object]] = []

    capture_clock = clock()

    class Connection:
        clock = capture_clock
        closed = False
        dropped_packets = 0
        last_packet_time = None
        worker_failure = None

        def close(self) -> None:
            self.closed = True

    class Client:
        def __init__(self, **settings: object) -> None:
            pass

        def create_virtual(
            self,
            name: str,
            callback: Callable[[events.ReceivedPacket], object],
            identity: str,
        ) -> Connection:
            callbacks.append(callback)
            return Connection()

    monkeypatch.setattr(_native, "Input", Client)
    with midi.Input(raw=True, subprocess=False, event_limit=1).create_virtual(
        "fixture"
    ) as receiver:
        first = packet(b"\xf8", 0, 100)
        callbacks[0](first)
        callbacks[0](packet(b"\xfa", 1, 200))
        assert receiver.closed
        assert receiver.receive(timeout=0) == first
        with pytest.raises(midi.ResourceError, match="overflowed"):
            receiver.receive(timeout=0)
        assert isinstance(receiver.failure, midi.ResourceError)


@pytest.fixture
def iterable_input(
    monkeypatch: pytest.MonkeyPatch,
) -> list[Callable[[events.ReceivedPacket], object]]:
    callbacks: list[Callable[[events.ReceivedPacket], object]] = []
    capture_clock = clock()
    port = midi.Port._from_wire(
        "fixture", 0, 0, "Keyboard", midi.Backend.CoreMidi, 1, True
    )

    class Connection:
        single_source: tuple[str, events.Clock] | None = None
        closed = False
        worker_failure = None
        dropped_packets = 0
        last_packet_time: float | None = None
        clock = capture_clock

        def recording_cutoff(self, complete: Callable[[int, bool], None]) -> None:
            complete(self.dropped_packets, False)

        def close(self) -> None:
            self.closed = True

    class Client:
        def __init__(self, **settings: object) -> None:
            encoding = settings["encoding"]
            assert isinstance(encoding, midi.Encoding)
            self.encoding = encoding

        def listen_all(
            self,
            callback: Callable[[object], object],
            stream: str,
            sysex_limit: int,
            raw: bool,
            patterns: list[str] | None,
        ) -> Connection:
            decoder = events.PacketDecoder(
                stream=stream + "/keyboard",
                encoding=self.encoding,
                sysex_limit=sysex_limit,
            )
            info = events.PortInfo(
                name=port.name, backend=port.backend, backend_id=port.backend_id
            )

            def deliver(value: events.ReceivedPacket) -> None:
                if raw:
                    callback(value)
                else:
                    for item in decoder.feed(value):
                        callback(
                            item.replace(port=info)
                            if isinstance(item, messages.Message)
                            else item
                        )

            connection = self.connect(port, deliver, stream)
            if len(self.ports()) == 1:
                connection.single_source = (stream + "/keyboard", capture_clock)
            return connection

        def ports(self) -> list[midi.Port]:
            return [port]

        def connect(
            self,
            port: midi.Port,
            callback: Callable[[events.ReceivedPacket], object],
            identity: str,
        ) -> Connection:
            connection = Connection()
            reference = weakref.ref(connection)

            def deliver(value: events.ReceivedPacket) -> None:
                if (active := reference()) is not None and not active.closed:
                    active.last_packet_time = monotonic()
                    callback(value)

            callbacks.append(deliver)
            initial = (
                midi.UmpWords(words=(0x20903C64,))
                if self.encoding == midi.Encoding.Ump
                else b"\x90\x3c\x64"
            )
            deliver(packet(initial, 0, 1))
            return connection

        def create_virtual(
            self,
            name: str,
            callback: Callable[[events.ReceivedPacket], object],
            identity: str,
        ) -> Connection:
            return self.connect(port, callback, identity)

    monkeypatch.setattr(_native, "Input", Client)
    return callbacks


def test_monitor_rejects_a_second_silent_port_before_reading(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(_native.Input, "ports", lambda self: ["keyboard", "silent"])
    with midi.Input() as source:
        monitor = inspection.Monitor(stream=source.stream, clock=source.clock)
        with pytest.raises(ValueError, match="single input"):
            inspection.run(monitor, source, duration=0)
        assert source.receive(timeout=0) == messages.NoteOn(60, 100, 1)


def test_monitor_uses_the_only_available_input(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
) -> None:
    with midi.Input() as source:
        monitor = inspection.Monitor(
            stream=source.stream, clock=events.Clock(identity="all")
        )
        cancel = events.Cancellation()
        report = inspection.run(
            monitor,
            source,
            duration=1,
            cancel=cancel,
            callback=lambda _: cancel.cancel(),
        )
        assert report.interrupted
        assert report.inspection.records == 1
        assert report.inspection.streams[0].id == source.stream + "/keyboard"
        assert report.inspection.clocks == [clock()]
        assert not source.closed


@pytest.mark.parametrize(
    "target",
    [midi.Input, midi.Input.receive, midi.Input.record, midi.Input.start_recording],
)
def test_input_help_examples(
    target: object,
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from middy import _clients

    doc = getdoc(target)
    assert doc
    monkeypatch.chdir(tmp_path)
    if target is midi.Input.record:
        ticks = iter([100.0, 100.0, 100.0, 110.0])
        monkeypatch.setattr(_clients, "monotonic", lambda: next(ticks, 110.0))
    example = DocTestParser().get_doctest(doc, {}, "Input", "midi.md", 0)
    result = DocTestRunner().run(example)
    assert result.attempted and not result.failed


def test_direct_input_iteration_opens_all_ports_and_leaves_input_open(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
) -> None:
    client = midi.Input(subprocess=False)
    iterator = client.items()
    assert next(iterator) == messages.NoteOn(60, 100, 1)
    iterator.close()
    assert not client.closed
    client.close()
    assert client.closed
    with pytest.raises(midi.StateError, match="closed"):
        client.__enter__()


@pytest.mark.parametrize("raw", [False, True])
def test_input_batches_skip_loss_and_leave_items_beyond_the_limit_queued(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    raw: bool,
) -> None:
    source = midi.Input(raw=raw)
    with source.connect(source.ports()[0]):
        initial = packet(b"\x90\x3c\x64", 0, 1)
        second = packet(b"\x90\x3d\x64", 2, 2)
        third = packet(b"\x90\x3e\x64", 3, 3)
        iterable_input[0](second)
        iterable_input[0](third)
        assert next(source.batches(max_items=2)) == (
            [initial, second]
            if raw
            else [messages.NoteOn(60, 100, 1), messages.NoteOn(61, 100, 1)]
        )
        assert source.receive(timeout=0) == (
            third if raw else messages.NoteOn(62, 100, 1)
        )
        assert source.receive(timeout=0) is None
        assert not source.closed


def test_input_batches_open_lazily_and_default_to_128_items(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
) -> None:
    source = midi.Input(event_limit=129)
    batches = source.batches()
    assert not iterable_input
    assert next(batches) == [messages.NoteOn(60, 100, 1)]
    with source:
        for sequence in range(1, 130):
            iterable_input[0](packet(b"\xf8", sequence, sequence))
        assert next(batches) == [messages.TimingClock()] * 128
        assert next(batches) == [messages.TimingClock()]
    assert next(batches, None) is None


@pytest.mark.parametrize(
    ("limit", "error"), [(0, ValueError), (-1, ValueError), (True, TypeError)]
)
def test_input_batches_validate_limit_without_opening(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    limit: int,
    error: type[Exception],
) -> None:
    with pytest.raises(error):
        midi.Input().batches(limit)
    assert not iterable_input


def test_open_follows_patterns_with_callback_and_connect_requires_snapshot(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
) -> None:
    client = midi.Input(port="keys")
    with pytest.raises(TypeError, match="discovery snapshot"):
        client.connect(None)  # ty: ignore[invalid-argument-type]
    observed: list[events.InputItem] = []
    assert client.open(observed.append) is client
    iterable_input[0](packet(b"\x90\x3e\x64", 1, 2))
    client.close()
    assert observed == [messages.NoteOn(60, 100, 1), messages.NoteOn(62, 100, 1)]


@pytest.mark.parametrize("callback_mode", [False, True])
def test_single_raw_input_reports_a_sequence_gap_before_the_next_packet(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    callback_mode: bool,
) -> None:
    observed: list[events.ReceivedPacket | events.StreamDiagnostic] = []
    client = midi.Input(raw=True)
    with client.connect(client.ports()[0], observed.append if callback_mode else None):
        latest = packet(b"\xf8", 2, 2)
        iterable_input[0](latest)
        if not callback_mode:
            while (item := client.receive(timeout=0)) is not None:
                observed.append(item)
    assert len(observed) == 3
    loss = observed[1]
    assert isinstance(loss, events.StreamDiagnostic)
    assert loss.kind == "loss" and loss.lost == 1 and loss.packet == 1
    assert observed[2] == latest


def test_single_input_callback_receives_truncated_message_when_closed(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
) -> None:
    observed: list[events.InputItem] = []
    client = midi.Input()
    with client.connect(client.ports()[0], observed.append):
        iterable_input[0](packet(b"\xf0\x7d\x11", 1, 2))
        assert observed == [messages.NoteOn(60, 100, 1)]
    diagnostic = observed[-1]
    assert isinstance(diagnostic, events.StreamDiagnostic)
    assert diagnostic.kind == "truncated"


@pytest.mark.parametrize("recording", [False, True])
def test_close_failure_retains_original_error_and_input_metadata(
    monkeypatch: pytest.MonkeyPatch,
    recording: bool,
) -> None:
    capture_clock = clock()
    failure = midi.MidiError("native close failed")

    class Connection:
        clock = capture_clock
        closed = False
        dropped_packets = 3
        worker_failure = None
        last_packet_time = None

        def close(self) -> None:
            raise failure

    class Client:
        def __init__(self, **settings: object) -> None:
            pass

        def create_virtual(
            self, name: str, callback: object, identity: str
        ) -> Connection:
            return Connection()

    monkeypatch.setattr(_native, "Input", Client)
    client = midi.Input(raw=not recording).create_virtual("fixture")
    stream = client.stream
    if recording:
        capture = client.record(0)
        assert not capture.report.complete
        assert capture.report.failure == str(failure)
        assert any(
            isinstance(record, archive.Discontinuity) for record in capture.records
        )
    else:
        with pytest.raises(midi.MidiError) as caught:
            client.close()
        assert caught.value is failure
    assert client.failure is failure
    assert client.closed and client.dropped_packets == 3
    assert client.stream == stream and client.clock == capture_clock
    client.close()
    with pytest.raises(midi.StateError, match="closed"):
        client.__enter__()


@pytest.mark.parametrize("encoding", [midi.Encoding.Midi1Bytes, midi.Encoding.Ump])
@pytest.mark.parametrize(
    "channels, expected_notes, nonchannel",
    [
        (None, [60, 61, 62, 63], True),
        (1, [60, 63], False),
        ([1, 3], [60, 62, 63], False),
        ((1, 3), [60, 62, 63], False),
        ({1, 3}, [60, 62, 63], False),
        ((1, None), [60, 63], True),
        ({1, None}, [60, 63], True),
        ((None,), [], True),
        ([], [], False),
    ],
)
def test_input_channel_selection_filters_messages_but_keeps_diagnostics(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    encoding: midi.Encoding,
    channels: int | Iterable[int | None] | None,
    expected_notes: list[int],
    nonchannel: bool,
) -> None:
    with midi.Input(channel=channels, encoding=encoding, subprocess=False) as receiver:
        if encoding == midi.Encoding.Ump:
            incoming = midi.UmpWords(
                words=(0x21913D64, 0x22923E64, 0x10F80000, 0x30027D01, 0)
            )
            final = midi.UmpWords(words=(0x20903F64,))
        else:
            incoming = b"\x91\x3d\x64\x92\x3e\x64\xf8\xf0\x7d\x01\xf7"
            final = b"\x90\x3f\x64"
        iterable_input[0](packet(incoming, 1, 2))
        iterable_input[0](packet(final, 3, 3))
        receiver.close()
        items = list(receiver.items())
    notes = [i.note for i in items if isinstance(i, messages.NoteOn)]
    assert notes == expected_notes
    assert (
        len(
            [
                i
                for i in items
                if isinstance(i, events.StreamDiagnostic) and i.kind == "loss"
            ]
        )
        == 1
    )
    assert any(isinstance(i, messages.TimingClock) for i in items) is nonchannel
    assert (
        any(isinstance(i, (messages.SysEx, ump.SysEx7Packet)) for i in items)
        is nonchannel
    )
    assert all(
        isinstance(
            i,
            (
                messages.NoteOn,
                messages.TimingClock,
                messages.SysEx,
                ump.SysEx7Packet,
                events.StreamDiagnostic,
            ),
        )
        for i in items
    )


@pytest.mark.parametrize("include_diagnostics", [False, True])
def test_input_iteration_reports_diagnostics_and_continues(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    capsys: pytest.CaptureFixture[str],
    include_diagnostics: bool,
) -> None:
    with midi.Input(subprocess=False) as receiver:
        iterable_input[0](packet(b"\x90\x3d\x64", 2, 2))
        receiver.close()
        items = list(receiver.items() if include_diagnostics else receiver)
    assert [i.note for i in items if isinstance(i, messages.NoteOn)] == [60, 61]
    assert (
        any(isinstance(i, events.StreamDiagnostic) for i in items)
        is include_diagnostics
    )
    assert not capsys.readouterr().err


@pytest.mark.parametrize("read", ["messages", "items", "batches"])
def test_input_iteration_drains_then_reports_terminal_overflow(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    capsys: pytest.CaptureFixture[str],
    read: str,
) -> None:
    with midi.Input(subprocess=False, event_limit=1) as receiver:
        iterable_input[0](packet(b"\x90\x3d\x64", 1, 2))
        iterator = (
            receiver.batches()
            if read == "batches"
            else receiver.items()
            if read == "items"
            else iter(receiver)
        )
        note = messages.NoteOn(60, 100, 1)
        assert next(iterator) == ([note] if read == "batches" else note)
        with pytest.raises(midi.ResourceError, match="overflowed"):
            next(iterator)
        assert list(iterator) == []
    assert not capsys.readouterr().err


@pytest.mark.parametrize("channel", [0, 17, [1, 17], [None, 0], [1, True], [1, 1.0]])
def test_input_rejects_invalid_channel_selection(
    channel: int | list[int | None],
) -> None:
    with pytest.raises(ValueError, match="channel"):
        midi.Input(channel=channel, subprocess=False)


@pytest.mark.parametrize("channel", [1, [1, None], [None], []])
def test_raw_input_rejects_channel_selection(channel: int | list[int | None]) -> None:
    with pytest.raises(ValueError, match="decoded"):
        midi.Input(raw=True, channel=channel, subprocess=False)


@pytest.mark.parametrize("port", ["", [""], ["Keyboard", ""], [1], [None], 1])
def test_input_rejects_invalid_port_patterns_before_opening(port: object) -> None:
    with pytest.raises(ValueError, match="port"):
        midi.Input(port=port)  # ty: ignore[invalid-argument-type]


@pytest.mark.parametrize(
    "channel, note_selected, nonchannel",
    [
        (1, True, False),
        ([1, None], True, True),
        ([None], False, True),
        ([], False, False),
    ],
)
def test_channel_selection_applies_to_callbacks_and_recordings(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    tmp_path: Path,
    channel: int | list[int | None],
    note_selected: bool,
    nonchannel: bool,
) -> None:
    observed: list[messages.Message | events.StreamDiagnostic] = []
    client = midi.Input(channel=channel, subprocess=False)
    path = tmp_path / "selected.middy"
    with client.connect(client.ports()[0], observed.append) as receiver:
        receiver.start_recording(path)
        iterable_input[0](packet(b"\x91\x3d\x64\x90\x3e\x64\xf8", 1, 2))
        report = receiver.stop_recording()
    assert report.complete
    expected: list[messages.Message] = (
        [messages.NoteOn(62, 100, 1)] if note_selected else []
    )
    if nonchannel:
        expected.append(messages.TimingClock())
    assert [i for i in observed if isinstance(i, messages.Message)] == (
        ([messages.NoteOn(60, 100, 1)] if note_selected else []) + expected
    )
    reader = archive.Reader(path)
    try:
        assert [i for i in reader if isinstance(i, messages.Message)] == expected
    finally:
        reader.close()


def test_ump_input_selects_channel_addressed_flex_data(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
) -> None:
    from middy import ump

    channel_flex = ump.packetize_flex_text(
        group=1, channel=3, status_bank=1, status=0, text="keys"
    )[0]
    group_flex = ump.packetize_flex_text(
        group=1, channel=None, status_bank=1, status=0, text="band"
    )[0]
    with midi.Input(encoding=midi.Encoding.Ump, channel=3) as client:
        for sequence, message in enumerate([group_flex, channel_flex], start=1):
            iterable_input[0](
                packet(midi.UmpWords(words=ump.encode(message)), sequence, sequence)
            )
        observed = client.receive(timeout=0)
        assert observed == channel_flex
        assert client.receive(timeout=0) is None


@pytest.mark.parametrize("setting", ["best_effort", "descriptor_limit", "overwrite"])
def test_memory_recording_rejects_nondefault_file_options_before_opening(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    setting: str,
) -> None:
    best_effort = setting == "best_effort"
    overwrite = setting == "overwrite"
    descriptor_limit = 1 if setting == "descriptor_limit" else 4_096
    with pytest.raises(ValueError, match=setting):
        archive.Recorder(
            clock=clock(),
            stream="s",
            best_effort=best_effort,
            overwrite=overwrite,
            descriptor_limit=descriptor_limit,
        )
    source = midi.Input()
    with pytest.raises(ValueError, match=setting):
        source.start_recording(
            best_effort=best_effort,
            overwrite=overwrite,
            descriptor_limit=descriptor_limit,
        )
    assert not iterable_input
    assert not source.closed and source.recording_report is None


def test_input_start_recording_sets_the_archive_descriptor_limit(
    iterable_input: list[Callable[[events.ReceivedPacket], object]], tmp_path: Path
) -> None:
    source = midi.Input(subprocess=False)
    path = tmp_path / "capture.middy"
    with source.connect(source.ports()[0]) as receiver:
        with pytest.raises(
            (OSError, ValueError), match=r"descriptor count limit \(1\)"
        ):
            receiver.start_recording(path, descriptor_limit=1)
        assert not path.exists()
        assert not receiver.closed


def test_input_start_recording_requires_overwrite_to_replace_existing_take(
    iterable_input: list[Callable[[events.ReceivedPacket], object]], tmp_path: Path
) -> None:
    source = midi.Input(subprocess=False)
    path = tmp_path / "capture.middy"
    path.write_bytes(b"previous")
    with source.connect(source.ports()[0]) as receiver:
        with pytest.raises(FileExistsError):
            receiver.start_recording(path)
        assert path.read_bytes() == b"previous"
        receiver.start_recording(path, overwrite=True)
        assert receiver.stop_recording().complete
    with archive.Reader(path) as reader:
        assert len(list(reader)) == 2 and reader.complete


def test_syx_write_selects_messages_from_input_recording(
    iterable_input: list[Callable[[events.ReceivedPacket], object]], tmp_path: Path
) -> None:
    client = midi.Input(subprocess=False)
    client.connect(client.ports()[0])
    iterable_input[0](packet(b"\xf0\x7d\x01\xf7\xf8\xf0\x7d\x02\xf7", 1, 2))
    path = tmp_path / "backup.syx"
    files.write(client.record("0 s"), path)
    assert client.closed
    assert path.read_bytes() == b"\xf0\x7d\x01\xf7\xf0\x7d\x02\xf7"
    with files.Reader(path) as reader:
        values = list(events.with_gap(reader, "100 ms"))
        assert values[::2] == [
            messages.SysEx(b"\x7d\x01"),
            messages.SysEx(b"\x7d\x02"),
        ]
        assert [r.duration for r in values if isinstance(r, messages.Rest)] == [
            "100 ms",
            "100 ms",
        ]
        assert reader.complete
    with pytest.raises(OSError, match="no SysEx messages"):
        files.write(midi.Input(subprocess=False).record(0), path, overwrite=True)
    assert path.read_bytes() == b"\xf0\x7d\x01\xf7\xf0\x7d\x02\xf7"


def test_record_returns_memory_capture_and_file_round_trip(
    iterable_input: list[Callable[[events.ReceivedPacket], object]], tmp_path: Path
) -> None:
    path = tmp_path / "rec.middy"
    client = midi.Input(subprocess=False)
    records = client.record(0)
    files.write(records, path)
    assert [r for r in records if isinstance(r, messages.Message)] == [
        messages.NoteOn(60, 100, 1)
    ]
    original = path.read_bytes()
    with pytest.raises(OSError):
        files.write(records, path)
    assert path.read_bytes() == original
    files.write(midi.Input().record("0 seconds"), path, overwrite=True)
    reader = archive.Reader(path)
    try:
        assert [r for r in reader if isinstance(r, messages.Message)] == [
            messages.NoteOn(60, 100, 1)
        ]
        assert reader.complete
    finally:
        reader.close()


@pytest.mark.parametrize("connected", [False, True])
def test_input_is_automatically_collected_after_scope_exit(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    connected: bool,
) -> None:
    class ObservedInput(midi.Input):
        pass

    def open_input() -> weakref.ReferenceType[ObservedInput]:
        client = ObservedInput(subprocess=False)
        if connected:
            client.__enter__()
        return weakref.ref(client)

    reference = open_input()
    # Even externally retained transport callbacks must not keep the owner alive.
    gc.collect()
    assert reference() is None


@pytest.mark.parametrize(
    "duration",
    [True, None, -1, float("inf"), float("nan"), 1e30, "100000000000000000000 s"],
)
def test_record_rejects_invalid_duration_before_opening(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    duration: float | str,
) -> None:
    with pytest.raises(ValueError, match="duration"):
        midi.Input(subprocess=False).record(duration)
    assert not iterable_input


@pytest.mark.parametrize(
    "timeout",
    [True, [], -1, float("inf"), float("nan"), 1e30, "100000000000000000000 s"],
)
def test_receive_rejects_invalid_timeout_before_opening(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    timeout: float | str,
) -> None:
    source = midi.Input()
    with pytest.raises(ValueError, match="timeout"):
        source.receive(timeout=timeout)
    assert not iterable_input
    with source:
        with pytest.raises(ValueError, match="timeout"):
            source.receive(timeout=timeout)
        assert source.receive(timeout="0 ms") is not None
        assert source.receive(timeout="0 ms") is None


def test_record_uses_duration_deadline_and_retains_terminal_failure(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    from middy import _clients

    ticks = iter([100.0, 100.0, 100.0, 110.0])
    monkeypatch.setattr(_clients, "monotonic", lambda: next(ticks, 110.0))
    records = midi.Input(subprocess=False).record(10)
    assert len([r for r in records if isinstance(r, messages.Message)]) == 1

    def failed_receive(self: midi.Input, *, timeout: float) -> None:
        raise midi.ResourceError("capture overflow")

    ticks = iter([100.0, 100.0, 100.0])
    monkeypatch.setattr(midi.Input, "receive", failed_receive)
    capture = midi.Input(subprocess=False).record(10)
    failures = [r for r in capture.records if isinstance(r, archive.Discontinuity)]
    assert len(failures) == 1
    assert failures[0].reason == "capture overflow"
    records = iter(capture)
    assert [next(records) for _ in capture.records] == capture.records
    with pytest.raises(OSError, match="incomplete capture: capture overflow"):
        next(records)
    assert list(records) == []

    path = tmp_path / "capture.middy"
    with pytest.raises(OSError, match="incomplete capture: capture overflow"):
        files.write(capture, path)
    assert not path.exists()
    files.write([archive.Metadata(key="title", data=b"previous")], path)
    previous = path.read_bytes()
    with pytest.raises(OSError, match="incomplete capture: capture overflow"):
        files.write(capture, path, overwrite=True)
    assert path.read_bytes() == previous


@pytest.mark.parametrize("pattern", ["Key", "Key*"])
def test_input_pattern_connects_same_resource_and_close_is_terminal(
    iterable_input: list[Callable[[events.ReceivedPacket], object]], pattern: str
) -> None:
    client = midi.Input(port=pattern)
    with client as receiver:
        assert receiver is client
        assert receiver.receive(timeout=0) == messages.NoteOn(60, 100, 1)
    with pytest.raises(midi.StateError, match="closed"):
        client.__enter__()


def test_closed_input_releases_native_handles_but_retains_final_diagnostics(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    native_type = _native.Input
    original_connect = native_type.connect
    handles: list[weakref.ReferenceType[object]] = []

    def connect(
        client: _native.Input,
        port: midi.Port,
        callback: Callable[[events.ReceivedPacket], object],
        clock_identity: str,
    ) -> _native.InputConnection:
        connection = original_connect(client, port, callback, clock_identity)
        handles.extend([weakref.ref(client), weakref.ref(connection)])
        return connection

    monkeypatch.setattr(native_type, "connect", connect)
    client = midi.Input()
    client.__enter__()
    captured_clock = client.clock
    client.close()
    gc.collect()
    assert all(h() is None for h in handles)
    assert client.clock == captured_clock
    assert client.dropped_packets == 0
    assert client.closed


@pytest.mark.parametrize("endpoint", ["follow", "selected", "virtual"])
def test_cancelled_receive_preserves_data_and_filtered_packets_update_activity(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    endpoint: str,
) -> None:
    source = midi.Input(channel=2)
    assert source.last_packet_time is None
    if endpoint == "virtual":
        source.create_virtual("virtual")
    elif endpoint == "selected":
        source.connect(source.ports()[0])
    else:
        source.__enter__()
    callback = iterable_input[-1]
    before = monotonic()
    callback(packet(b"\x90\x3c\x64", 1, 1))
    activity = source.last_packet_time
    assert activity is not None and before <= activity <= monotonic()
    assert source.receive(timeout=0) is None
    callback(packet(b"\x91\x3e\x64", 2, 2))
    cancel = events.Cancellation()
    cancel.cancel()
    with pytest.raises(ValueError, match="timeout"):
        source.receive(timeout=-1, cancel=cancel)
    with pytest.raises(InterruptedError):
        source.receive(timeout=0, cancel=cancel)
    assert not source.closed and source.failure is None
    value = source.receive(timeout=0)
    assert isinstance(value, messages.NoteOn) and value.note == 62
    source.close()
    final_activity = source.last_packet_time
    callback(packet(b"\x91\x40\x64", 3, 3))
    assert source.last_packet_time == final_activity
    with pytest.raises(midi.StateError, match="closed"):
        source.receive(timeout=0)
    assert list(source.items()) == []


def test_blocked_receive_checks_cancellation_before_taking_the_next_item(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from middy._transport import ReceiveQueue

    waiting = Event()
    wait = ReceiveQueue.wait_for_item

    def signal_wait(queue: ReceiveQueue[object], timeout: float) -> None:
        waiting.set()
        wait(queue, timeout)

    monkeypatch.setattr(ReceiveQueue, "wait_for_item", signal_wait)
    with midi.Input() as source:
        assert source.receive(timeout=0) is not None
        cancel = events.Cancellation()
        outcomes: list[object] = []

        def receive() -> None:
            try:
                outcomes.append(source.receive(timeout=1, cancel=cancel))
            except InterruptedError as error:
                outcomes.append(error)

        thread = Thread(target=receive, daemon=True)
        thread.start()
        assert waiting.wait(1)
        cancel.cancel()
        iterable_input[0](packet(b"\x90\x3e\x64", 1, 2))
        thread.join(1)
        assert len(outcomes) == 1 and isinstance(outcomes[0], InterruptedError)
        assert source.receive(timeout=0) == messages.NoteOn(62, 100, 1)


@pytest.mark.parametrize("timeout", [True, None, -1, float("inf"), 1e30])
def test_invalid_stop_timeout_preserves_recording_admission(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    timeout: float | str,
) -> None:
    with midi.Input() as source:
        assert source.receive(timeout=0) is not None
        recording = source.start_recording()
        with pytest.raises(ValueError, match="timeout"):
            source.stop_recording(timeout=timeout)
        iterable_input[0](packet(b"\x90\x3e\x64", 1, 2))
        assert source.stop_recording().complete
        assert messages.NoteOn(62, 100, 1) in (recording.records or [])


def test_recording_poll_keeps_its_cutoff_and_excludes_later_loss(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from middy import _clients

    capture_clock = clock()
    cutoffs: list[Callable[[int, bool], None]] = []
    callbacks: list[Callable[[events.ReceivedPacket], object]] = []
    entered, resume, stalled = Event(), Event(), Event()
    size = _clients.input_size

    def pause_delivery(item: object) -> int:
        entered.set()
        if not resume.wait(3):
            stalled.set()
        return size(item)

    class Connection:
        closed = False
        worker_failure = None
        dropped_packets = 0
        last_packet_time = None
        clock = capture_clock

        def recording_cutoff(self, complete: Callable[[int, bool], None]) -> None:
            cutoffs.append(complete)

        def close(self) -> None:
            self.closed = True

    connection = Connection()

    class Client:
        def __init__(self, **settings: object) -> None:
            pass

        def create_virtual(
            self,
            name: str,
            callback: Callable[[events.ReceivedPacket], object],
            identity: str,
        ) -> Connection:
            callbacks.append(callback)
            return connection

    monkeypatch.setattr(_native, "Input", Client)
    monkeypatch.setattr(_clients, "input_size", pause_delivery)
    with midi.Input().create_virtual("cutoff") as source:
        recording = source.start_recording()
        delivery = Thread(target=callbacks[0], args=(packet(b"\x90\x3c\x64", 0, 1),))
        delivery.start()
        try:
            assert entered.wait(3)
            for _ in range(2):
                with pytest.raises(TimeoutError):
                    source.stop_recording(timeout=0)
        finally:
            resume.set()
            delivery.join(3)
        assert not stalled.is_set() and not delivery.is_alive()
        assert len(cutoffs) == 1
        assert source.receive(timeout=0) == messages.NoteOn(60, 100, 1)
        connection.dropped_packets = 1
        assert source.receive(timeout=0) is None
        cutoffs[0](0, False)
        callbacks[0](packet(b"\x90\x3e\x64", 2, 2))
        assert source.stop_recording(timeout=0).complete
        assert recording.records is not None
        assert [
            r.note for r in recording.records if isinstance(r, messages.NoteOn)
        ] == [60]
        gap = source.receive(timeout=0)
        assert isinstance(gap, events.StreamDiagnostic) and gap.lost == 1
        assert source.receive(timeout=0) == messages.NoteOn(62, 100, 1)


def test_single_port_close_records_packets_delivered_during_native_teardown(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    capture_clock = clock()

    class Connection:
        closed = False
        worker_failure = None
        dropped_packets = 0
        last_packet_time = None
        clock = capture_clock

        def __init__(self, callback: Callable[[events.ReceivedPacket], object]) -> None:
            self.callback = callback

        def close(self) -> None:
            self.callback(packet(b"\x90\x3e\x64", 0, 0))
            self.closed = True

    class Client:
        def __init__(self, **settings: object) -> None:
            pass

        def create_virtual(
            self,
            name: str,
            callback: Callable[[events.ReceivedPacket], object],
            identity: str,
        ) -> Connection:
            return Connection(callback)

    monkeypatch.setattr(_native, "Input", Client)
    source = midi.Input().create_virtual("recording-close")
    recording = source.start_recording()
    source.close()
    assert source.recording_report is not None and source.recording_report.complete
    assert messages.NoteOn(62, 100, 1) in (recording.records or [])


def test_stopping_recording_can_be_retried_after_timeout_and_input_close(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    original = cast(Callable[..., archive.Recorder], archive.Recorder)
    attempts: list[float] = []

    class Recorder:
        def __init__(self, destination: Path, **settings: object) -> None:
            self.inner = original(destination, **settings)

        @classmethod
        def _for_input(cls, destination: Path, **settings: object) -> "Recorder":
            return cls(destination, **settings)

        def _record_item(self, value: object) -> None:
            self.inner._record_item(value)

        def fail(self, reason: str) -> None:
            self.inner.fail(reason)

        def stop(self, *, timeout: float = 5.0) -> archive.RecordingReport:
            attempts.append(timeout)
            if len(attempts) <= 2:
                raise TimeoutError("writer remains busy")
            return self.inner.stop(timeout=timeout)

    monkeypatch.setattr(archive, "Recorder", Recorder)
    source = midi.Input()
    source.__enter__()
    source.start_recording(tmp_path / "retry.middy")
    with pytest.raises(TimeoutError):
        source.stop_recording(timeout=0.001)
    assert source.recording_report is None
    with pytest.raises(midi.StateError, match="active"):
        source.start_recording(tmp_path / "second.middy")
    with pytest.raises(TimeoutError):
        source.close()
    assert source.closed and source.recording_report is None
    report = source.stop_recording(timeout=1)
    assert report.complete
    assert source.recording_report == report
    assert len(attempts) == 3
    assert 0 <= attempts[0] <= 0.001
    assert attempts[1] == 5.0
    assert 0 <= attempts[2] <= 1


@pytest.mark.parametrize("during_connect", [False, True])
def test_callback_failure_is_retained_stops_delivery_and_closes_transport(
    monkeypatch: pytest.MonkeyPatch,
    during_connect: bool,
    tmp_path: Path,
) -> None:
    import sys
    from threading import Event

    capture_clock = clock()
    closed = Event()
    release = Event()
    completed = Event()
    close_calls: list[int] = []
    callbacks: list[Callable[[events.ReceivedPacket], object]] = []
    reported: list[object] = []
    failure = ValueError("user callback failed")
    seen: list[object] = []

    def callback(value: object) -> None:
        seen.append(value)
        raise failure

    class Connection:
        clock = capture_clock
        closed = False
        dropped_packets = 0
        worker_failure = None
        last_packet_time = None

        def close(self) -> None:
            close_calls.append(1)
            closed.set()
            assert release.wait(2)
            self.closed = True

    class Client:
        def __init__(self, **settings: object) -> None:
            pass

        def create_virtual(
            self,
            name: str,
            deliver: Callable[[events.ReceivedPacket], object],
            identity: str,
        ) -> Connection:
            callbacks.append(deliver)
            if during_connect:
                deliver(packet(b"\x90\x3c\x64", 0, 1))
            return Connection()

    monkeypatch.setattr(_native, "Input", Client)
    monkeypatch.setattr(sys, "unraisablehook", reported.append)
    source = midi.Input().create_virtual("callback-failure", callback)
    if not during_connect:
        source.start_recording(tmp_path / "failed-callback.middy")
        callbacks[0](packet(b"\x90\x3c\x64", 0, 1))
    assert closed.wait(2)

    def close_on_controlling_thread() -> None:
        source.close()
        completed.set()

    closer = Thread(target=close_on_controlling_thread)
    closer.start()
    try:
        assert not completed.wait(0.02)
    finally:
        release.set()
        closer.join(2)
    assert completed.is_set() and close_calls == [1]
    assert source.closed and source.failure is failure
    if not during_connect:
        try:
            report = source.stop_recording(timeout=2)
        except midi.StateError:
            report = source.recording_report
        assert report is not None and not report.complete
        assert source.recording_report == report
    callbacks[0](packet(b"\x90\x3e\x64", 1, 2))
    assert len(seen) == 1 and len(reported) == 1
    with pytest.raises(midi.StateError, match="closed"):
        source.__enter__()
    source.close()


def test_raw_recording_attachment_is_rejected_without_opening_a_port(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    def unexpected(**settings: object) -> None:
        raise AssertionError("raw recording initialized native MIDI")

    monkeypatch.setattr(_native, "Input", unexpected)
    source = midi.Input(raw=True)
    path = tmp_path / "raw.middy"
    with pytest.raises(midi.StateError, match="decoded input"):
        source.start_recording(path)
    assert not source.closed and not path.exists()
    source.close()


def test_callback_cleanup_allows_reentrant_close_from_callable_destruction(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import sys
    from threading import Event

    destroyed = Event()
    entered = Event()
    release = Event()
    callbacks: list[Callable[[events.ReceivedPacket], object]] = []
    capture_clock = clock()

    class Connection:
        clock = capture_clock
        closed = False
        dropped_packets = 0
        worker_failure = None
        last_packet_time = None

        def close(self) -> None:
            entered.set()
            assert release.wait(2)
            self.closed = True

    class Client:
        def __init__(self, **settings: object) -> None:
            pass

        def create_virtual(
            self,
            name: str,
            callback: Callable[[events.ReceivedPacket], object],
            identity: str,
        ) -> Connection:
            callbacks.append(callback)
            return Connection()

    class Callback:
        def __call__(self, value: object) -> Iterator[object]:
            return (v for v in ())

        def __del__(self) -> None:
            source.close()
            destroyed.set()

    monkeypatch.setattr(_native, "Input", Client)
    monkeypatch.setattr(sys, "unraisablehook", lambda error: None)
    source = midi.Input()
    source.create_virtual("reentrant-close", Callback())
    callbacks[0](packet(b"\x90\x3c\x64", 0, 1))
    assert entered.wait(2)
    closer = Thread(target=source.close, daemon=True)
    closer.start()
    try:
        assert not destroyed.wait(0.02)
    finally:
        release.set()
    closer.join(2)
    assert destroyed.wait(2) and not closer.is_alive()
    assert source.closed
    assert isinstance(source.failure, TypeError)
    source.close()


def test_recorded_fragmented_sysex_exports_and_replays_with_timing(
    iterable_input: list[Callable[[events.ReceivedPacket], object]],
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    from middy import files

    client = midi.Input()
    client.connect(client.ports()[0])
    iterable_input[0](packet(b"\xf0\x7d\x01", 1, 10))
    iterable_input[0](packet(b"\xf8\x02\xf7", 2, 20))
    records = client.record(0)
    dump = [r for r in records if isinstance(r, messages.SysEx)]
    assert len(dump) == 1 and dump[0].data == b"\x7d\x01\x02"
    assert dump[0].timestamp is not None and dump[0].timestamp.ticks == 20
    path = tmp_path / "dump.syx"
    with files.Writer(path) as writer:
        for m in dump:
            writer.write(m)
    assert list(files.Reader(path)) == dump
    sent: list[object] = []
    monkeypatch.setattr(midi.Output, "__enter__", lambda self: self)
    monkeypatch.setattr(midi.Output, "_send", lambda self, value: sent.append(value))
    output = midi.Output()
    report = output.send(records)
    assert report.sent_events == 3
    assert b"\xf0\x7d\x01\x02\xf7" in sent
    output.close()

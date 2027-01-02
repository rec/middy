"""Exact clocks, semantic commands and verified-prefix archive recovery."""

import struct
import zlib
from collections.abc import Buffer, Sequence
from io import BytesIO
from pathlib import Path

import pytest

import middy
from middy import archive, controls, events, messages, midi, mpe


def values() -> list[object]:
    clock = events.Clock(
        identity="clock", tick_numerator=1001, tick_denominator=30000, origin="SMPTE"
    )
    time = events.Timestamp(ticks=-(2**63), clock=clock)
    span = events.SourceSpan(
        first_packet=1, last_packet=2, first_timestamp=time, last_timestamp=time
    )
    commands = [
        messages.ControlChange(resolution=14, channel=1, controller=7, value=16383),
        messages.ParameterSet(channel=2, parameter=0, value=8192, resolution=14),
        messages.ParameterSet(
            family=controls.ParameterFamily.Nrpn,
            channel=3,
            parameter=16383,
            value=127,
            resolution=7,
        ),
        messages.ParameterStep(0, channel=1),
        messages.ParameterStep(1, controls.StepDirection.Decrement, channel=1),
        messages.ParameterStep(2, channel=1, family=controls.ParameterFamily.Nrpn),
        messages.ParameterStep(
            3,
            controls.StepDirection.Decrement,
            channel=1,
            family=controls.ParameterFamily.Nrpn,
        ),
        messages.ProgramChange(channel=1, bank_msb=121, bank_lsb=0, program=128),
        mpe.ZoneConfiguration(manager_channel=1, members=15),
    ]
    return [
        clock,
        archive.Stream(id="source", label="keys", clock_identity=clock.identity),
        (messages.NoteOn(channel=16, note=127, velocity=127)).replace(
            stream="source", timestamp=time, span=span
        ),
        (messages.PitchBend(version=2, group=16, channel=16, value=2**31 - 1)).replace(
            stream="source"
        ),
        *[(c).replace(stream="source") for c in commands],
        archive.Metadata(
            key="tempo", data=b"\x07\xa1\x20", stream="source", timestamp=time
        ),
        archive.Gap(stream="source", lost=2, reason="queue overflow"),
        archive.Discontinuity(stream="source", reason="clock reset"),
        archive.Opaque(kind=100, data=b"\x00\xff"),
    ]


def save(records: Sequence[object], complete: bool = True) -> bytes:
    stream = BytesIO()
    writer = archive.Writer(stream)
    for r in records:
        writer.write(r)  # ty: ignore[invalid-argument-type]
    writer.finish(complete=complete, reason="" if complete else "lost input")
    assert not stream.closed
    return stream.getvalue()


def test_archive_roundtrip_preserves_all_commands_exact_ticks_and_absence() -> None:
    records = values()
    data = save(records)
    assert data.startswith(b"MIDDY\0\r\n\x00\x02\x00\x00")
    reader = archive.Reader(BytesIO(data), preserve_unknown=True)
    restored = list(reader)
    assert restored == records and reader.complete and reader.failure is None
    assert isinstance(restored[2], messages.Message)
    assert restored[2].timestamp is not None
    assert restored[2].timestamp.ticks == -(2**63)
    assert save(restored) == data
    for cut in range(12, len(data)):
        recovery = archive.Reader(BytesIO(data[:cut]), preserve_unknown=True)
        prefix = []
        with pytest.raises(OSError):
            prefix.extend(recovery)
        assert prefix == records[: len(prefix)]
        assert not recovery.complete and recovery.failure
    with pytest.raises(OSError, match="unknown record"):
        list(archive.Reader(BytesIO(data)))


def test_rejected_record_allows_only_an_incomplete_trailer() -> None:
    destination = BytesIO()
    writer = archive.Writer(destination)
    stream = archive.Stream(id="keys", label="Keyboard")
    writer.write(stream)
    with pytest.raises(OSError, match="invalid/duplicate stream"):
        writer.write(stream)
    with pytest.raises(OSError, match="writer closed or failed"):
        writer.write(archive.Stream(id="other", label="Other"))
    with pytest.raises(OSError, match="writer closed or failed"):
        writer.finish()
    writer.finish(complete=False, reason="duplicate stream")
    reader = archive.Reader(BytesIO(destination.getvalue()))
    assert next(reader) == stream
    with pytest.raises(OSError, match="incomplete capture"):
        next(reader)
    assert not reader.complete
    assert "incomplete capture: duplicate stream" in str(reader.failure)


def test_archive_writes_parameter_step_at_exact_payload_limit() -> None:
    stream = archive.Stream(id="s", label="")
    step = messages.ParameterStep(7, channel=2).replace(stream="s")
    destination = BytesIO()
    writer = archive.Writer(destination, payload_limit=29)
    writer.write(stream)
    writer.write(step)
    writer.finish()
    assert list(archive.Reader(BytesIO(destination.getvalue()), payload_limit=29)) == [
        stream,
        step,
    ]


def test_archive_validates_trailer_limits_before_opening_or_writing(
    tmp_path: Path,
) -> None:
    path = tmp_path / "existing.middy"
    path.write_bytes(b"keep")
    with pytest.raises(OSError, match="15-byte trailer"):
        archive.Writer(path, overwrite=True, payload_limit=14)
    assert path.read_bytes() == b"keep"

    destination = BytesIO()
    with pytest.raises(OSError, match="15-byte trailer"):
        archive.Writer(destination, payload_limit=14)
    assert destination.getvalue() == b""

    writer = archive.Writer(destination, payload_limit=16)
    magic = destination.getvalue()
    with pytest.raises(OSError, match="trailer exceeds"):
        writer.finish(complete=False, reason="é")
    assert destination.getvalue() == magic
    writer.finish()
    reader = archive.Reader(BytesIO(destination.getvalue()), payload_limit=16)
    assert list(reader) == []
    assert reader.complete


@pytest.mark.parametrize("file", [False, True])
def test_recorder_accepts_events_on_another_declared_stream(
    file: bool, tmp_path: Path
) -> None:
    destination = tmp_path / "capture.middy" if file else None
    clock = events.Clock(identity="clock")
    recorder = archive.Recorder(destination, clock=clock, stream="first")
    second = archive.Stream(id="second", label="", clock_identity=clock.identity)
    event = messages.NoteOn(note=60, channel=1).replace(
        stream="second", timestamp=events.Timestamp(ticks=1, clock=clock)
    )
    assert recorder.record(second)
    assert recorder.record(event)
    assert recorder.stop().complete
    if destination is None:
        captured = recorder.records
        assert captured is not None
        restored = list(archive.Reader(BytesIO(save(captured))))
    else:
        restored = list(archive.Reader(destination))
    assert restored[2:] == [second, event]


@pytest.mark.parametrize(
    ("stream", "clock_id", "error"),
    [
        ("keys/undeclared", "clock", "event stream is undeclared"),
        ("free", "other", "timestamp clock is undeclared"),
        ("keys", "other", "event clock differs from its stream descriptor"),
    ],
)
def test_memory_recorder_keeps_a_writable_prefix_after_invalid_event(
    stream: str, clock_id: str, error: str
) -> None:
    clock = events.Clock(identity="clock")
    recorder = archive.Recorder(clock=clock, stream="keys")
    free = archive.Stream(id="free", label="")
    event = messages.NoteOn(note=60, channel=1).replace(
        stream="keys", timestamp=events.Timestamp(ticks=1, clock=clock)
    )
    assert recorder.record(free)
    assert recorder.record(event)
    assert not recorder.record(
        event.replace(
            stream=stream,
            timestamp=events.Timestamp(ticks=2, clock=events.Clock(identity=clock_id)),
        )
    )
    report = recorder.stop()
    assert not report.complete and error in str(report.failure)
    captured = recorder.records
    assert captured is not None
    assert captured[2:4] == [free, event]
    assert len(captured) == 5 and isinstance(captured[4], archive.Discontinuity)
    assert list(archive.Reader(BytesIO(save(captured)))) == captured


def test_memory_recorder_rejects_an_empty_initial_stream() -> None:
    with pytest.raises(OSError, match="invalid/duplicate stream"):
        archive.Recorder(clock=events.Clock(identity="clock"), stream="")


def test_opaque_records_cannot_replace_known_descriptors() -> None:
    with pytest.raises(ValueError, match="reserved"):
        archive.Opaque(kind=1, data=b"")


def test_descriptor_count_can_exceed_the_old_limit_in_one_file(tmp_path: Path) -> None:
    path = tmp_path / "long.middy"
    records = [archive.Stream(id=str(n), label="Keyboard") for n in range(130)]
    middy.write(records, path)
    with middy.Reader(path) as reader:
        assert list(reader) == records
        assert reader.complete
    with (
        middy.Reader(path, descriptor_limit=129) as reader,
        pytest.raises(OSError, match=r"descriptor count limit \(129\)"),
    ):
        list(reader)
    with pytest.raises(OSError, match=r"descriptor count limit \(129\)"):
        middy.write(records, path, overwrite=True, descriptor_limit=129)
    assert list(archive.Reader(path, descriptor_limit=130)) == records


def test_partial_frame_io_failure_prevents_even_an_incomplete_trailer() -> None:
    class Destination(BytesIO):
        def write(self, data: Buffer, /) -> int:
            remaining = 17 - self.tell()
            if remaining <= 0:
                raise OSError("disk write failed")
            return super().write(memoryview(data)[:remaining])

    destination = Destination()
    writer = archive.Writer(destination)
    with pytest.raises(OSError, match="disk write failed"):
        writer.write(archive.Stream(id="keys", label="Keyboard"))
    with pytest.raises(OSError, match="writer closed or failed"):
        writer.finish(complete=False, reason="disk write failed")
    assert destination.tell() == 17


def test_crc_completion_and_limits_cannot_be_mistaken_for_success() -> None:
    data = save(values()[:3])
    corrupt = bytearray(data)
    corrupt[20] ^= 1
    with pytest.raises(OSError, match="CRC"):
        list(archive.Reader(BytesIO(corrupt)))
    recovery = archive.Reader(BytesIO(save(values()[:3], complete=False)))
    prefix = []
    with pytest.raises(OSError, match="incomplete capture"):
        prefix.extend(recovery)
    assert len(prefix) == 3 and "lost input" in str(recovery.failure)
    with pytest.raises(OSError, match="limit"):
        list(archive.Reader(BytesIO(data[:12] + struct.pack(">I", 2**32 - 1))))
    body = struct.pack(">H", 65535) + struct.pack(">Q", 0) + b"\x01\x00\x00\x00\x00"
    expected = (
        data[:12]
        + struct.pack(">I", len(body))
        + body
        + struct.pack(">I", zlib.crc32(body))
    )
    assert save([]) == expected
    writer = archive.Writer(BytesIO())
    with pytest.raises(OSError, match="undeclared"):
        writer.write(values()[2])  # ty: ignore[invalid-argument-type]
    with pytest.raises(OSError, match="failed"):
        writer.finish()


def test_clock_units_and_checked_values_are_distinct_from_raw_nanoseconds() -> None:
    clock = events.Clock(
        identity="c", tick_numerator=1001, tick_denominator=30000, origin="SMPTE"
    )
    time = events.Timestamp(ticks=30000, clock=clock)
    assert time.seconds == events.Rational(numerator=1001, denominator=1)
    assert time.replace(ticks=-1).seconds == events.Rational(
        numerator=-1001, denominator=30000
    )
    with pytest.raises(TypeError):
        time.replace(ticks=True)
    with pytest.raises(AttributeError):
        time.ticks = 0  # ty: ignore[invalid-assignment]
    half = events.Rational(numerator=3, denominator=2)
    with pytest.raises(ValueError, match="rounding"):
        half.round()
    assert half.round(allow_rounding=True) == (
        2,
        events.Rational(numerator=1, denominator=2),
    )
    with pytest.raises(ValueError, match="nanosecond"):
        events.ReceivedPacket(timestamp_ns=1, clock=clock, packet=b"\xf8")
    off = events.Clock(
        identity="off", backend=midi.Backend.CoreMidi, mode=midi.TimestampMode.Off
    )
    with pytest.raises(ValueError, match="disabled"):
        events.Timestamp(ticks=1, clock=off)


def test_v2_independent_vectors_check_future_headers_and_preserve_exact_bytes() -> None:
    fixture = (
        Path(__file__).resolve().parents[1]
        / "crates/middy/tests/fixtures/archive-v2.txt"
    )
    for line in fixture.read_text().splitlines():
        if line.startswith("#"):
            continue
        name, expected, encoded = line.split("|")
        data = bytes.fromhex(encoded)
        reader = archive.Reader(BytesIO(data), preserve_unknown=True)
        if expected != "valid":
            with pytest.raises(OSError, match=expected):
                list(reader)
            assert not reader.complete
            assert expected in str(reader.failure)
            continue
        restored = list(reader)
        assert reader.complete and reader.failure is None, name
        assert save(restored) == data, name
        if name == "unknown-backend":
            clock, _, note = archive.Reader(BytesIO(data))
            assert isinstance(clock, events.Clock)
            assert isinstance(note, messages.Message) and note.timestamp is not None
            assert note.timestamp.clock == clock
            assert clock.mode == midi.TimestampMode.Absolute
            with pytest.raises(ValueError, match="unknown saved native backend 12345"):
                _ = clock.backend
            continue
        if name.startswith("future-"):
            assert isinstance(restored[-1], archive.Opaque)
            assert restored[-1].kind == 3
            with pytest.raises(OSError):
                archive.Writer(BytesIO()).write(restored[-1])
            with pytest.raises(OSError, match="unknown"):
                list(archive.Reader(BytesIO(data)))
            continue
        assert len(restored) == 19
        clock = restored[0]
        assert isinstance(clock, events.Clock)
        assert clock.tick_numerator == 1001 and clock.tick_denominator == 30000
        assert clock.backend == midi.Backend.CoreMidi
        assert clock.mode == midi.TimestampMode.Absolute and clock.resolution_ticks == 1
        note = restored[2]
        assert isinstance(note, messages.Message) and note.timestamp is not None
        assert note.timestamp.ticks == -(2**63)
        assert note == messages.NoteOn(channel=16, note=127, velocity=127)
        assert note.span is not None and note.span.last_timestamp is not None
        assert note.span.first_packet == 1 and note.span.last_packet == 2
        assert note.span.last_timestamp.ticks == -1
        wide = restored[4]
        assert isinstance(wide, messages.Message)
        assert wide == messages.ControlChange(
            version=2, group=16, channel=16, controller=7, value=0xFEDCBA98
        )
        assert [r for r in restored[5:14] if isinstance(r, messages.Message)] == [
            r for r in values()[4:13] if isinstance(r, messages.Message)
        ]

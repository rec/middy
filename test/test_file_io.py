"""The simple file-editing loop preserves the complete file structure."""

from collections.abc import Iterator
from io import BytesIO
from pathlib import Path

import pytest

import middy as md
from middy import archive


def test_copy_refuses_recovered_prefix_and_preserves_previous_file(
    tmp_path: Path,
) -> None:
    path = tmp_path / "take.middy"
    record = archive.Metadata(key="title", data=b"take")
    md.write([record], path)
    damaged = bytearray(path.read_bytes())
    damaged[-1] ^= 1
    path.write_bytes(damaged)
    with md.Reader(path) as reader:
        with pytest.raises(OSError):
            md.write((record for record in reader), path, overwrite=True)
        failure = reader.failure
        assert failure and not reader.complete
        assert list(reader) == []
        assert reader.failure == failure
    assert path.read_bytes() == damaged
    salvage = tmp_path / "salvage.middy"
    with md.Reader(path) as reader, md.Writer(salvage) as writer:
        with pytest.raises(OSError, match="CRC"):
            for entry in reader:
                writer.write(entry)
        assert reader.failure
        writer.finish(complete=False, reason=reader.failure)
    with md.Reader(salvage) as reader:
        assert next(reader) == record
        with pytest.raises(OSError, match="incomplete capture"):
            next(reader)
        assert reader.failure and not reader.complete


def test_write_streams_midi_reader_results_and_preserves_overwrite_policy(
    tmp_path: Path,
) -> None:
    source = tmp_path / "source.mid"
    header, events = midi_file(source)
    destination = tmp_path / "copy.mid"
    with md.Reader(source) as reader:
        assert md.write(reader, destination) is None
        assert reader.complete
    with md.Reader(destination) as reader:
        assert list(reader) == [header, *events]
        assert reader.complete
    before = destination.read_bytes()
    with pytest.raises(FileExistsError):
        md.write([], destination)
    assert destination.read_bytes() == before
    destination.write_bytes(before + b"trailing bytes")
    with md.Reader(source) as reader:
        md.write(reader, destination, overwrite=True)
    assert destination.read_bytes() == before


def test_write_accepts_sysex_iterators_and_empty_archives(tmp_path: Path) -> None:
    messages = [md.SysEx(b"\x7d\x01"), md.SysEx(b"\x7d\x02")]
    destination = tmp_path / "dump.syx"
    md.write(iter(messages), destination)
    assert destination.read_bytes() == b"\xf0\x7d\x01\xf7\xf0\x7d\x02\xf7"
    archive = tmp_path / "empty.middy"
    md.write([], archive)
    with md.Reader(archive) as reader:
        assert list(reader) == [] and reader.complete


def test_write_preserves_iterator_errors_and_allows_retry(
    tmp_path: Path,
) -> None:
    failure = RuntimeError("source failed")
    record = md.archive.Metadata(key="title", data=b"capture")

    def records() -> Iterator[md.archive.Metadata]:
        yield record
        raise failure

    destination = tmp_path / "partial.middy"
    with pytest.raises(RuntimeError) as error:
        md.write(records(), destination)
    assert error.value is failure
    assert list(tmp_path.iterdir()) == []
    md.write([record], destination)
    with md.Reader(destination) as reader:
        assert list(reader) == [record] and reader.complete


def test_competing_creator_keeps_its_file(tmp_path: Path) -> None:
    destination = tmp_path / "backup.syx"

    with pytest.raises(OSError, match="no SysEx"):
        md.write([], destination)
    assert not destination.exists()

    def source() -> Iterator[md.SysEx]:
        destination.write_bytes(b"concurrent creator")
        yield md.SysEx(b"\x7d")

    with pytest.raises(OSError):
        md.write(source(), destination)
    assert destination.read_bytes() == b"concurrent creator"
    assert list(tmp_path.iterdir()) == [destination]


def test_write_validates_format_before_overwriting(tmp_path: Path) -> None:
    destination = tmp_path / "existing.txt"
    destination.write_bytes(b"keep")
    with pytest.raises(ValueError, match="destination"):
        md.write([], destination, overwrite=True)
    assert destination.read_bytes() == b"keep"


def test_syx_overwrite_preserves_backup_until_a_nonempty_capture_finishes(
    tmp_path: Path,
) -> None:
    destination = tmp_path / "backup.syx"
    original = b"\xf0\x7d\x01\xf7"
    destination.write_bytes(original)
    failure = RuntimeError("source stopped")

    def incomplete() -> Iterator[md.SysEx]:
        yield md.SysEx(b"\x7d\x02")
        raise failure

    with pytest.raises(RuntimeError) as raised:
        md.write(incomplete(), destination, overwrite=True)
    assert raised.value is failure
    with pytest.raises(OSError, match="no SysEx messages"):
        md.write([md.NoteOn(60)], destination, overwrite=True)
    assert destination.read_bytes() == original
    assert list(tmp_path.iterdir()) == [destination]

    md.write([md.NoteOn(60), md.SysEx(b"\x7d\x03")], destination, overwrite=True)
    assert destination.read_bytes() == b"\xf0\x7d\x03\xf7"


@pytest.mark.parametrize("packet_format", range(4))
def test_syx_writers_reject_ump_sysex_packets_and_preserve_backups(
    tmp_path: Path, packet_format: int
) -> None:
    destination = tmp_path / "backup.syx"
    original = b"\xf0\x7d\x01\xf7"
    destination.write_bytes(original)
    stream = BytesIO()
    with md.Writer(stream, format="syx") as writer:
        status = packet_format << 20
        for packet in (
            md.ump.SysEx7Packet(group=1, format=packet_format, data=b"\x7d"),
            md.ump.SysEx8Packet(
                group=1, format=packet_format, stream_id=0, data=b"\x80"
            ),
            md.ump.OpaquePacket(words=[0x30000000 | status, 0]),
            md.ump.OpaquePacket(words=[0x50010000 | status, 0, 0, 0]),
        ):
            with pytest.raises(OSError, match="Explicitly convert"):
                writer.write(packet)
            with pytest.raises(OSError, match="Explicitly convert"):
                md.write([md.SysEx(b"\x7d\x02"), packet], destination, overwrite=True)
            assert destination.read_bytes() == original
        for mixed_data_status in (8, 9):
            writer.write(
                md.ump.OpaquePacket(
                    words=[0x50000000 | mixed_data_status << 20, 0, 0, 0]
                )
            )
    assert stream.getvalue() == b""


def midi_file(path: Path) -> tuple[md.smf.Header, list[md.smf.Event]]:
    header = md.smf.Header(format=1, tracks=2, division=480, extra=b"xy")
    records = [
        md.smf.Event(
            track=0, tick=0, record=md.smf.UnknownChunk(id=b"JUNK", data=b"xy")
        ),
        md.smf.Event(
            track=0, tick=0, record=md.smf.Meta(kind=81, data=b"\x07\xa1\x20")
        ),
        md.smf.Event(track=0, tick=0, record=md.NoteOn(120, channel=1)),
        md.smf.Event(track=0, tick=480, record=md.smf.Meta(kind=47, data=b"")),
        md.smf.Event(track=1, tick=0, record=md.NoteOn(60, channel=10)),
        md.smf.Event(
            track=1, tick=1, record=md.smf.SysExFragment(status=240, data=b"\x7d\x01")
        ),
        md.smf.Event(
            track=1, tick=2, record=md.smf.SysExFragment(status=247, data=b"\x02\xf7")
        ),
        md.smf.Event(track=1, tick=480, record=md.smf.Meta(kind=47, data=b"")),
    ]
    with md.Writer(path) as writer:
        writer.write(header)
        for r in records:
            writer.write(r)
    return header, records


def test_transpose_loop_preserves_header_tracks_tempo_and_fragments(
    tmp_path: Path,
) -> None:
    source = tmp_path / "song.mid"
    header, records = midi_file(source)
    destination = tmp_path / "song-up.mid"
    with md.Writer(destination) as writer:
        for m in md.Reader(source):
            assert isinstance(m, (md.smf.Header, md.smf.Event))
            if isinstance(m, md.smf.Event) and getattr(m, "channel", 10) != 10:
                m = m.transpose(7, overflow="fail")
            writer.write(m)
    with md.Reader(destination) as reader:
        transformed = list(reader)
        assert reader.complete
        assert reader.failure is None
    assert transformed[0] == header
    records[2] = records[2].transpose(7, overflow="fail")
    assert records[2].record == md.NoteOn(127, channel=1)
    assert transformed[1:] == records
    assert source.read_bytes() != destination.read_bytes()
    before = destination.read_bytes()
    with pytest.raises(OSError):
        md.Writer(destination)
    assert destination.read_bytes() == before


def test_detection_uses_contents_and_borrowed_streams_remain_open(
    tmp_path: Path,
) -> None:
    path = tmp_path / "song.mid"
    header, records = midi_file(path)
    renamed = tmp_path / "not-an-archive.middy"
    renamed.write_bytes(path.read_bytes())
    assert list(md.Reader(renamed)) == [header, *records]
    stream = BytesIO(path.read_bytes())
    with md.Reader(stream) as reader:
        assert list(reader) == [header, *records]
    assert not stream.closed
    with pytest.raises(ValueError, match="closed"):
        next(reader)
    output = BytesIO()
    with md.Writer(output) as writer:
        writer.write(md.archive.Metadata(key="title", data=b"song"))
    assert not output.closed
    with md.Reader(BytesIO(output.getvalue())) as archive:
        assert list(archive) == [md.archive.Metadata(key="title", data=b"song")]
        assert archive.complete
    with pytest.raises(ValueError, match="closed"):
        writer.write(md.archive.Metadata(key="title", data=b"song"))
    report = md.Output().send(md.Reader(BytesIO(output.getvalue())))
    assert report.sent_events == 0


def test_invalid_or_incomplete_file_is_reported_without_finalizing(
    tmp_path: Path,
) -> None:
    source = tmp_path / "song.mid"
    header, records = midi_file(source)
    reader = md.Reader(BytesIO(source.read_bytes()[:-1]))
    with pytest.raises(OSError):
        list(reader)
    assert not reader.complete and reader.failure is not None
    with pytest.raises(OSError, match="header"):
        with md.Writer(tmp_path / "missing-header.mid") as writer:
            writer.write(records[0])
    with pytest.raises(OSError, match="track count"):
        with md.Writer(tmp_path / "incomplete.mid") as writer:
            writer.write(header)
    with pytest.raises(ValueError, match="destination"):
        md.Writer(tmp_path / "wrong.txt")
    assert not (tmp_path / "wrong.txt").exists()
    with pytest.raises(RuntimeError, match="editing failed"):
        with md.Writer(tmp_path / "interrupted.mid") as writer:
            raise RuntimeError("editing failed")
    with pytest.raises(ValueError, match="closed"):
        writer.write(header)


@pytest.mark.parametrize(
    ("message", "out_of_range"),
    [
        (md.NoteOn(120, channel=1), True),
        (md.NoteOff(120, channel=1), True),
        (md.PolyPressure(120, 70, channel=1), True),
        (md.ControlChange(1, 70, channel=1), False),
    ],
)
def test_file_event_transpose_matches_message_transform(
    message: md.Message, out_of_range: bool
) -> None:
    event = md.smf.Event(track=2, tick=57, record=message)
    assert event.channel == 1
    assert event.transpose() == event
    assert event.transpose(7) == event.replace(record=message.transpose(7))
    if out_of_range:
        assert event.transpose(max=119) is None
        assert event.transpose(0, max="B4", overflow="clip") == event.replace(
            record=message.transpose(0, max=71, overflow="clip")
        )
        assert event.transpose(12) is None
        assert event.transpose(12, overflow="fold") == event
        with pytest.raises(md.NoteRangeError, match="note must be in"):
            event.transpose(12, overflow="fail")
    else:
        assert event.transpose(12) == event
    assert event.record == message
    with pytest.raises(TypeError):
        event.transpose(True)


def test_syx_writer_accepts_structured_messages_and_reader_detects_short_streams(
    tmp_path: Path,
) -> None:
    path = tmp_path / "identity.syx"
    request = md.universal.IdentityRequest(device_id=127)
    with md.Writer(path) as writer:
        writer.write(request)
        writer.write(md.SysEx(data=b""))
    expected = md.midi1.encode(request) + b"\xf0\xf7"
    assert path.read_bytes() == expected
    with md.Reader(BytesIO(expected)) as reader:
        result = list(reader)
        assert reader.complete and reader.failure is None
    assert all(isinstance(m, md.SysEx) for m in result)
    assert [md.midi1.encode(m) for m in result if isinstance(m, md.SysEx)] == [
        md.midi1.encode(request),
        b"\xf0\xf7",
    ]
    with md.Reader(BytesIO(b"\xf0\xf7")) as reader:
        assert list(reader) == [md.SysEx(data=b"")]
        assert reader.complete
    with md.Reader(BytesIO()) as reader:
        assert list(reader) == [] and reader.complete


def test_syx_stream_writer_preserves_ownership_limits_and_format_errors() -> None:
    stream = BytesIO()
    with md.Writer(stream, format="syx", payload_limit=1) as writer:
        writer.write(md.SysEx(data=b"\x7d"))
        with pytest.raises(OSError, match="limit"):
            writer.write(md.SysEx(data=b"\x7d\x01"))
        writer.write(md.NoteOn(60, channel=1))
        with pytest.raises(OSError, match="archives"):
            writer.finish(complete=False)
    assert not stream.closed and stream.getvalue() == b"\xf0\x7d\xf7"
    with md.Reader(BytesIO(b"\xf0\x7d\xf7\xf0\x01")) as reader:
        assert next(reader) == md.SysEx(data=b"\x7d")
        with pytest.raises(OSError):
            next(reader)
        assert not reader.complete and reader.failure


@pytest.mark.parametrize(
    "diagnostic",
    [
        md.archive.Gap(stream="input", lost=1, reason="overflow"),
        md.archive.Discontinuity(stream="input", reason="disconnected"),
    ],
)
def test_syx_write_rejects_recording_loss(
    tmp_path: Path, diagnostic: md.archive.Gap | md.archive.Discontinuity
) -> None:
    destination = tmp_path / "backup.syx"
    with pytest.raises(OSError, match="gap or discontinuity"):
        md.write([md.SysEx(b"\x7d"), diagnostic, md.SysEx(b"\x01")], destination)
    assert not destination.exists()


def test_tuning_dump_writes_directly_without_opaque_wrapping() -> None:
    values: list[md.tuning.Pitch | md.tuning.NoChange] = [
        md.tuning.NoChange() for _ in range(128)
    ]
    values[69] = md.tuning.Pitch.from_frequency(frequency_hz=440).pitch
    dump = md.tuning.BulkDump(
        device_id=0, program=2, name="A", table=md.tuning.TuningTable(values=values)
    )
    stream = BytesIO()
    with md.Writer(stream, format="syx") as writer:
        writer.write(dump)
    assert stream.getvalue() == md.midi1.encode(dump)

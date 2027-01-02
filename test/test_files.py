"""File record fidelity and bounded streaming independent of MIDI services."""

from collections.abc import Buffer
from errno import EEXIST, ENOENT, ENOSPC
from inspect import signature
from io import BytesIO
from pathlib import Path
from typing import Literal

import pytest

from middy import archive, clip, files, messages, midi, smf, ump

SMF = bytes.fromhex(
    "4d546864000000060000000101e04d54726b0000001300ff510307a12000903c6483603c0000ff2f00"
)


def test_file_payload_default_matches_recording_default() -> None:
    assert (
        signature(midi.Input.start_recording).parameters["payload_limit"].default
        == files.DEFAULT_PAYLOAD_LIMIT
    )
    oversized_header = b"MThd" + (files.DEFAULT_PAYLOAD_LIMIT + 1).to_bytes(4, "big")
    for reader in (files.Reader, smf.Reader):
        with pytest.raises(OSError, match="payload.*limit"):
            list(reader(BytesIO(oversized_header)))


def test_smf_fidelity_tracks_and_borrowed_stream_ownership() -> None:
    with pytest.raises(ValueError):
        smf.Header(format=0, tracks=2, division=480)
    with pytest.raises(ValueError):
        smf.Meta(kind=81, data=b"\x00")
    stream = BytesIO(SMF)
    reader = smf.Reader(stream)
    records = list(reader)
    header = reader.header
    assert header.division == 480
    reader.close()
    assert not stream.closed
    with pytest.raises(ValueError, match="closed"):
        next(reader)
    assert [e.tick for e in records] == [0, 0, 480, 480]
    assert records[1].record == messages.NoteOn(channel=1, note=60, velocity=100)
    assert records[0].record == smf.Meta(kind=81, data=b"\x07\xa1\x20")
    output = BytesIO()
    writer = smf.Writer(output, header=header)
    for e in records:
        writer.write(e)
    writer.finish()
    assert not output.closed and not stream.closed
    assert list(smf.Reader(BytesIO(output.getvalue()))) == records
    for cut in range(len(SMF)):
        with pytest.raises(OSError, match="byte"):
            list(smf.Reader(BytesIO(SMF[:cut])))
    with pytest.raises(TypeError):
        records[0].replace(tick=True)
    with pytest.raises(AttributeError):
        records[0].tick = 8  # ty: ignore[invalid-assignment]
    assert records[0].replace(tick=7).tick == 7
    for division in (0xE728, 0xE328, 0xE228):
        assert smf.Header(format=2, tracks=2, division=division).division == division


def test_ordinary_smf_reads_reject_duplicate_headers() -> None:
    data = SMF + SMF[:14]
    with pytest.raises(OSError, match="duplicate header"):
        list(smf.Reader(BytesIO(data)))

    with files.Reader(BytesIO(data)) as reader:
        with pytest.raises(OSError, match="duplicate header"):
            list(reader)
        assert not reader.complete
        assert reader.failure is not None and "duplicate header" in reader.failure


def test_syx_limits_and_file_records_are_not_implicitly_live_messages() -> None:
    output = BytesIO()
    with files.Writer(output, format="syx") as writer:
        writer.write(messages.SysEx(data=b"\x7d\x01"))
        writer.write(messages.SysEx(data=b""))
    assert output.getvalue() == b"\xf0\x7d\x01\xf7\xf0\xf7"
    assert len(list(files.Reader(BytesIO(output.getvalue())))) == 2
    with pytest.raises(OSError, match="limit"):
        list(files.Reader(BytesIO(output.getvalue()), payload_limit=1))
    with pytest.raises(TypeError):
        files.Writer(BytesIO(), format="syx").write(smf.Meta(kind=47, data=b""))  # ty: ignore[invalid-argument-type]
    fragment = smf.SysExFragment(status=247, data=b"\x90\xff\x00")
    assert fragment.data == b"\x90\xff\x00"
    assert not isinstance(fragment, messages.Message)


def test_clip_preserves_big_endian_words_and_requires_completion() -> None:
    packets = [
        ump.DeltaClockstamp(ticks=0),
        ump.DeltaClockstampTicksPerQuarter(ticks=480),
        ump.DeltaClockstamp(ticks=0),
        ump.start_of_clip(),
        ump.DeltaClockstamp(ticks=1),
        messages.NoteOn(channel=1, note=60, velocity=100).replace(group=1),
        ump.DeltaClockstamp(ticks=0),
        ump.end_of_clip(),
    ]
    stream = BytesIO()
    writer = clip.Writer(stream)
    for p in packets:
        writer.write(p)
    writer.finish()
    with pytest.raises(ValueError, match="closed"):
        writer.finish()
    assert stream.getvalue().startswith(b"SMF2CLIP\x00\x40\x00\x00\x00\x30\x01\xe0")
    entries = list(clip.Reader(BytesIO(stream.getvalue())))
    copy = BytesIO()
    with files.Writer(copy, format="clip") as destination:
        for entry in files.Reader(BytesIO(stream.getvalue())):
            destination.write(entry)
    assert copy.getvalue() == stream.getvalue()
    assert [e.message for e in entries] == packets
    assert entries[5].tick == 1 and entries[5].in_sequence
    with pytest.raises(OSError, match="EndOfClip"):
        list(clip.Reader(BytesIO(stream.getvalue()[:-16])))


class ShortWriter(BytesIO):
    def write(self, data: Buffer, /) -> int:
        return super().write(memoryview(data).cast("B")[:1])


class FullDisk(BytesIO):
    def write(self, data: Buffer, /) -> int:
        raise OSError(ENOSPC, "disk full")


def test_syx_partial_write_prevents_finalization() -> None:
    class FailPayload(BytesIO):
        def write(self, data: Buffer, /) -> int:
            if bytes(data) == b"\x7d":
                raise OSError(ENOSPC, "disk full")
            return super().write(data)

    output = FailPayload()
    writer = files.Writer(output, format="syx")
    with pytest.raises(OSError, match="disk full"):
        writer.write(messages.SysEx(data=b"\x7d"))
    assert output.getvalue() == b"\xf0"
    with pytest.raises(OSError, match="closed or failed"):
        writer.finish()


@pytest.mark.parametrize("unified", [False, True])
def test_missing_smf_track_end_can_be_written_after_failed_finish(
    unified: bool,
) -> None:
    output = BytesIO()
    header = smf.Header(format=0, tracks=1, division=480)
    if unified:
        writer = files.Writer(output, format="mid")
        writer.write(header)
    else:
        writer = smf.Writer(output, header=header)
    note = smf.Event(track=0, tick=0, record=messages.NoteOn(60, channel=1))
    end = smf.Event(track=0, tick=1, record=smf.Meta(kind=47, data=b""))
    writer.write(note)
    for _ in range(2):
        with pytest.raises(OSError, match="missing EndOfTrack"):
            writer.finish()
    writer.write(end)
    writer.finish()
    with pytest.raises(ValueError, match="closed"):
        writer.finish()
    with smf.Reader(BytesIO(output.getvalue())) as reader:
        assert list(reader) == [note, end]


def test_short_writes_are_completed_and_disk_failures_are_reported() -> None:
    output = ShortWriter()
    with files.Writer(output, format="syx") as writer:
        writer.write(messages.SysEx(data=b"\x7d"))
    assert output.getvalue() == b"\xf0\x7d\xf7"
    with pytest.raises(OSError, match="disk full") as raised:
        files.Writer(FullDisk(), format="syx").write(messages.SysEx(data=b"\x7d"))
    assert isinstance(raised.value.__cause__, OSError)
    assert raised.value.__cause__.errno == ENOSPC


def test_stream_read_error_preserves_location_and_original_exception() -> None:
    failure = PermissionError("stream is locked")

    class LockedStream(BytesIO):
        def read(self, size: int | None = -1, /) -> bytes:
            raise failure

    with pytest.raises(OSError, match="byte 0:.*stream is locked") as raised:
        smf.Reader(LockedStream())
    assert raised.value.__cause__ is failure


def test_path_errors_preserve_errno(tmp_path: Path) -> None:
    target = tmp_path / "capture.syx"
    with pytest.raises(FileNotFoundError) as missing:
        files.Reader(target)
    assert missing.value.errno == ENOENT

    target.write_bytes(b"\xf0\xf7")
    with pytest.raises(FileExistsError) as existing:
        files.Writer(target)
    assert existing.value.errno == EEXIST


def test_streaming_writers_only_replace_paths_with_overwrite(tmp_path: Path) -> None:
    target = tmp_path / "capture.middy"
    original = b"previous capture"
    target.write_bytes(original)
    header = smf.Header(format=0, tracks=1, division=480)
    with pytest.raises(FileExistsError):
        files.Writer(target)
    with pytest.raises(FileExistsError):
        archive.Writer(target)
    with pytest.raises(FileExistsError):
        smf.Writer(target, header=header)
    with pytest.raises(FileExistsError):
        clip.Writer(target)
    with pytest.raises(OSError, match="header size"):
        smf.Writer(
            target,
            header=header.replace(extra=b"test"),
            overwrite=True,
            payload_limit=1,
        )
    assert target.read_bytes() == original

    files.Writer(target, overwrite=True).finish()
    assert list(archive.Reader(target)) == []
    archive.Writer(target, overwrite=True).finish()
    assert list(archive.Reader(target)) == []

    writer = smf.Writer(target, header=header, overwrite=True)
    writer.write(smf.Event(track=0, tick=0, record=smf.Meta(kind=47, data=b"")))
    writer.finish()
    assert target.read_bytes().startswith(b"MThd")
    clip.Writer(target, overwrite=True)
    assert target.read_bytes() == b"SMF2CLIP"

    with pytest.raises(ValueError, match="only to path"):
        files.Writer(BytesIO(), overwrite=True)


@pytest.mark.parametrize(
    ("extension", "minimum", "error"),
    [
        ("middy", 15, "15-byte trailer"),
        ("mid", 6, "header size"),
        ("midi", 6, "header size"),
    ],
)
def test_streaming_writer_validates_minimum_payload_before_opening_paths(
    tmp_path: Path, extension: Literal["middy", "mid", "midi"], minimum: int, error: str
) -> None:
    path = tmp_path / f"existing.{extension}"
    with pytest.raises(OSError, match=error):
        files.Writer(path, payload_limit=minimum - 1)
    assert not path.exists()
    path.write_bytes(b"keep")
    with pytest.raises(OSError, match=error):
        files.Writer(path, overwrite=True, payload_limit=minimum - 1)
    assert path.read_bytes() == b"keep"

    stream = BytesIO()
    with pytest.raises(OSError, match=error):
        files.Writer(stream, format=extension, payload_limit=minimum - 1)
    assert stream.getvalue() == b""


@pytest.mark.parametrize("extra", [b"", b"test"])
def test_smf_payload_limit_includes_fixed_header(tmp_path: Path, extra: bytes) -> None:
    target = tmp_path / "capture.mid"
    original = b"previous capture"
    target.write_bytes(original)
    header = smf.Header(format=0, tracks=1, division=480, extra=extra)
    end = smf.Event(track=0, tick=0, record=smf.Meta(kind=47, data=b""))
    limit = 6 + len(extra)

    with pytest.raises(OSError, match="header size"):
        smf.Writer(target, header=header, overwrite=True, payload_limit=limit - 1)
    assert target.read_bytes() == original

    with pytest.raises(OSError, match="header size"):
        files.write([header, end], target, overwrite=True, payload_limit=limit - 1)
    assert target.read_bytes() == original

    writer = smf.Writer(target, header=header, overwrite=True, payload_limit=limit)
    writer.write(end)
    writer.finish()
    with smf.Reader(target, payload_limit=limit) as reader:
        assert reader.header == header
        assert list(reader) == [end]


@pytest.mark.parametrize("view", ["merged", "timed"])
def test_smf_view_construction_failure_is_retained(
    view: Literal["merged", "timed"],
) -> None:
    reader = files.Reader(BytesIO(SMF[:14]))
    with pytest.raises(OSError) as exc_info:
        if view == "merged":
            reader.merged()
        else:
            reader.timed(stream="song")
    assert reader.failure == str(exc_info.value)
    assert not reader.complete


def test_merged_and_timed_views_report_stable_terminal_status() -> None:
    with files.Reader(BytesIO(SMF)) as reader:
        merged = reader.merged()
        assert not merged.complete and merged.failure is None
        assert len(list(merged)) == 4
        assert merged.complete and merged.failure is None
        assert reader.complete and reader.failure is None

    # Keep the header and chunk lengths valid, but corrupt a late note-off event.
    damaged = SMF.replace(b"\x83\x60\x3c\x00", b"\x83\x60\x3c\xff")
    with files.Reader(BytesIO(damaged)) as reader:
        timed = reader.timed(stream="song")
        assert isinstance(next(timed), messages.NoteOn)
        with pytest.raises(OSError):
            next(timed)
        failure = timed.failure
        assert failure is not None and not timed.complete
        assert reader.failure == failure
        assert list(timed) == []
        assert timed.failure == failure and not timed.complete

"""Generate and check the same Standard MIDI File workload for each library."""

from collections.abc import Iterator
from pathlib import Path
from struct import pack
from time import perf_counter_ns
from typing import NamedTuple

SMF_PAIRS_PER_TRACK = 8192
SMF_TRACKS = 4
DIVISION = 480
TEMPO = b"\xff\x51\x03\x07\xa1\x20"
END_OF_TRACK = b"\xff\x2f\x00"
TRANSPOSE = 12


class FileSample(NamedTuple):
    elapsed_ns: int
    before_bytes: int | None
    peak_bytes: int | None


def build_fixture(path: Path, pairs: int = SMF_PAIRS_PER_TRACK) -> None:
    """Use explicit status bytes and one-byte deltas throughout the input."""
    with path.open("wb") as file:
        file.write(pack(">4sIHHH", b"MThd", 6, 1, SMF_TRACKS, DIVISION))
        for track in range(SMF_TRACKS):
            data = bytearray()
            previous = 0
            for tick, record in expected_track(track, pairs):
                data.append(tick - previous)
                data.extend(record)
                previous = tick
            file.write(pack(">4sI", b"MTrk", len(data)))
            file.write(data)


def expected_track(
    track: int, pairs: int, shift: int = 0
) -> Iterator[tuple[int, bytes]]:
    if track == 0:
        yield 0, TEMPO
        yield 0, END_OF_TRACK
        return

    channel = track - 1
    tick = 0
    for i in range(pairs):
        note = 48 + i % 24 + shift
        tick = i * 48
        yield tick, bytes((0x90 | channel, note, 64 + i % 32))
        tick += 24
        yield tick, bytes((0x80 | channel, note, 0))
    yield tick, END_OF_TRACK


def measure_middy(
    workload: str, source: Path, destination: Path, pairs: int
) -> FileSample:
    from middy import Message, midi1, smf

    from cpu_resources import peak_rss_bytes

    header: smf.Header
    records: list[smf.Event]
    if workload == "smf_write":
        with smf.Reader(source) as reader:
            header, records = reader.header, list(reader)

    before = peak_rss_bytes()
    start = perf_counter_ns()
    match workload:
        case "smf_read":
            with smf.Reader(source) as reader:
                header, records = reader.header, list(reader)
        case "smf_write":
            writer = smf.Writer(destination, header=header)
            for record in records:
                writer.write(record)
            writer.finish()
        case "smf_read_transpose_write":
            with smf.Reader(source) as reader:
                writer = smf.Writer(destination, header=reader.header)
                for record in reader:
                    writer.write(record.transpose(TRANSPOSE, overflow="fail"))
                writer.finish()
        case _:
            raise ValueError(f"Unknown SMF workload: {workload}")
    sample = FileSample(perf_counter_ns() - start, before, peak_rss_bytes())

    def verify(header: smf.Header, records: Iterator[smf.Event], shift: int) -> None:
        assert (header.format, header.tracks, header.division) == (
            1,
            SMF_TRACKS,
            DIVISION,
        )
        expected = (
            (track, tick, data)
            for track in range(SMF_TRACKS)
            for tick, data in expected_track(track, pairs, shift)
        )
        for event, value in zip(records, expected, strict=True):
            record = event.record
            if isinstance(record, smf.Meta):
                data = bytes((0xFF, record.kind, len(record.data))) + record.data
            else:
                assert isinstance(record, Message)
                data = midi1.encode(record)
            assert (event.track, event.tick, data) == value

    if workload == "smf_read":
        verify(header, iter(records), 0)
    else:
        shift = TRANSPOSE if workload == "smf_read_transpose_write" else 0
        with smf.Reader(destination) as reader:
            verify(reader.header, iter(reader), shift)
    return sample


def measure_mido(
    workload: str, source: Path, destination: Path, pairs: int
) -> FileSample:
    import mido

    from cpu_resources import peak_rss_bytes

    if workload == "smf_write":
        midi_file = mido.MidiFile(source)

    before = peak_rss_bytes()
    start = perf_counter_ns()
    match workload:
        case "smf_read":
            midi_file = mido.MidiFile(source)
        case "smf_write":
            midi_file.save(destination)
        case "smf_read_transpose_write":
            midi_file = mido.MidiFile(source)
            for track in midi_file.tracks:
                for record in track:
                    if record.type in ("note_on", "note_off"):
                        record.note += TRANSPOSE
            midi_file.save(destination)
        case _:
            raise ValueError(f"Unknown SMF workload: {workload}")
    sample = FileSample(perf_counter_ns() - start, before, peak_rss_bytes())

    if workload != "smf_read":
        midi_file = mido.MidiFile(destination)
    shift = TRANSPOSE if workload == "smf_read_transpose_write" else 0
    assert (midi_file.type, len(midi_file.tracks), midi_file.ticks_per_beat) == (
        1,
        SMF_TRACKS,
        DIVISION,
    )
    for number, track in enumerate(midi_file.tracks):
        tick = 0
        expected = expected_track(number, pairs, shift)
        for event, value in zip(track, expected, strict=True):
            tick += event.time
            assert (tick, bytes(event.bytes())) == value
    return sample

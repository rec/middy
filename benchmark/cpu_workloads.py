"""In-process MIDI 1 CPU workloads and output checks."""

from collections.abc import Callable
from functools import cache, partial
from typing import NamedTuple, Protocol, cast

NOTE_PACKET = b"\x90\x3c\x64"
BATCHES = (1, 8, 128, 1024, 16384)
SYSEX_SIZES = (1024, 65536, 1048576)
LIBRARIES = {"Middy": "middy", "Mido": "mido", "python-rtmidi": "rtmidi"}


class Case(NamedTuple):
    library: str
    workload: str
    batch: int = 1
    payload_bytes: int | None = None
    reason: str | None = None


def cases() -> list[Case]:
    shapes = [
        ("construct_full", 1, None),
        ("construct_defaults", 1, None),
        ("construct_note_name", 1, None),
        ("construct_note_constant", 1, None),
        ("read_attributes", 1, None),
        ("edit_channel", 1, None),
        ("transpose", 1, None),
        ("encode", 1, None),
        ("decode_one", 1, None),
        *(("decode_stream", n, None) for n in BATCHES),
        ("decode_running_status", 1024, None),
        ("decode_interleaved_realtime", 2048, None),
        *(("decode_sysex", 1, n) for n in SYSEX_SIZES),
    ]
    mido_limits = {
        "construct_note_name": "Mido accepts integer MIDI note numbers.",
        "construct_note_constant": "Mido has no named note constant API.",
        "decode_running_status": "Mido Parser drops notes that omit the status byte.",
        "decode_interleaved_realtime": (
            "Mido Parser drops a channel message interrupted by real-time bytes."
        ),
    }
    return [
        Case(library, workload, batch, payload_bytes, reason)
        for workload, batch, payload_bytes in shapes
        for library, reason in (
            ("Middy", None),
            ("Mido", mido_limits.get(workload)),
            (
                "python-rtmidi",
                "python-rtmidi exposes raw packets through MIDI ports; "
                "it has no standalone typed message or stream codec API.",
            ),
        )
    ]


def stream(case: Case) -> tuple[bytes, list[bytes]]:
    match case.workload:
        case "decode_stream":
            return NOTE_PACKET * case.batch, [NOTE_PACKET] * case.batch
        case "decode_running_status":
            return b"\x90" + NOTE_PACKET[1:] * case.batch, [NOTE_PACKET] * case.batch
        case "decode_interleaved_realtime":
            notes = case.batch // 2
            return b"\x90\x3c\xf8\x64" * notes, [b"\xf8", NOTE_PACKET] * notes
        case "decode_sysex":
            assert case.payload_bytes is not None
            packet = b"\xf0" + b"\x7d" * case.payload_bytes + b"\xf7"
            return packet, [packet]
        case _:
            raise ValueError(f"Not a stream case: {case.workload}")


@cache
def prepare(case: Case) -> Callable[[], object]:
    if case.reason is not None:
        raise ValueError(f"Unsupported CPU case: {case}")
    if case.library == "Middy":
        return _prepare_middy(case)
    if case.library == "Mido":
        return _prepare_mido(case)
    raise ValueError(f"Unknown CPU library: {case.library}")


def verify_mido_stream_limit(case: Case) -> None:
    """Detect parser behavior changes that would make a workload comparable."""
    import mido

    packet, expected = stream(case)
    actual = [bytes(m.bytes()) for m in mido.parse_all(packet)]
    if actual == expected:
        raise ValueError(f"Mido now supports {case.workload}; benchmark it")


def _prepare_middy(case: Case) -> Callable[[], object]:
    from middy import Message, NoteOn, midi1, notes

    full = NoteOn(60, 100, channel=1)
    constant = notes.C4
    workload = case.workload
    if workload == "construct_defaults":

        def defaults() -> NoteOn:
            return NoteOn(60)

        result = defaults()
        assert (int(result.note), result.velocity, result.channel) == (60, 90, None)
        return defaults

    if workload == "read_attributes":

        def attributes() -> tuple[notes.Note, int, int | None]:
            return full.note, full.velocity, full.channel

        note, velocity, channel = attributes()
        assert (int(note), velocity, channel) == (60, 100, 1)
        return attributes

    if workload == "encode":

        def encode() -> bytes:
            return midi1.encode(full)

        assert encode() == NOTE_PACKET
        return encode

    if workload.startswith("decode_") and workload != "decode_one":
        packet, expected = stream(case)
        decoder = midi1.Decoder()

        def decode_stream() -> list[Message | midi1.Diagnostic]:
            return decoder.feed(packet)

        actual = decode_stream()
        assert all(isinstance(m, Message) for m in actual)
        encoded = [midi1.encode(m) for m in actual if isinstance(m, Message)]
        assert encoded == expected
        assert decoder.finish() == []
        return decode_stream

    operation: Callable[[], Message | midi1.Diagnostic | None]
    expected = NOTE_PACKET
    match workload:
        case "construct_full":
            operation = partial(NoteOn, 60, 100, channel=1)
        case "construct_note_name":
            operation = partial(NoteOn, "C4", 100, channel=1)
        case "construct_note_constant":
            operation = partial(NoteOn, constant, 100, channel=1)
        case "edit_channel":
            operation = partial(full.replace, channel=5)
            expected = b"\x94\x3c\x64"
        case "transpose":
            operation = partial(full.transpose, 12)
            expected = b"\x90\x48\x64"
        case "decode_one":

            def decode_one() -> Message | midi1.Diagnostic:
                return midi1.Decoder().feed(NOTE_PACKET)[0]

            operation = decode_one
        case _:
            raise ValueError(f"Unknown CPU workload: {workload}")
    result = operation()
    assert isinstance(result, Message) and midi1.encode(result) == expected
    return operation


def _prepare_mido(case: Case) -> Callable[[], object]:
    import mido

    class NoteAttributes(Protocol):
        note: int
        velocity: int
        channel: int

    full = mido.Message("note_on", note=60, velocity=100, channel=0)
    note_attributes = cast(NoteAttributes, full)
    workload = case.workload
    if workload == "read_attributes":

        def attributes() -> tuple[int, int, int]:
            return (
                note_attributes.note,
                note_attributes.velocity,
                note_attributes.channel,
            )

        assert attributes() == (60, 100, 0)
        return attributes

    if workload == "encode":

        def encode() -> bytes:
            return bytes(full.bytes())

        assert encode() == NOTE_PACKET
        return encode

    if workload.startswith("decode_") and workload != "decode_one":
        packet, expected = stream(case)
        parser = mido.Parser()

        def decode_stream() -> list[mido.Message]:
            parser.feed(packet)
            return list(parser)

        assert [bytes(m.bytes()) for m in decode_stream()] == expected
        return decode_stream

    operation: Callable[[], mido.Message]
    expected = NOTE_PACKET
    match workload:
        case "construct_full":
            operation = partial(
                mido.Message, "note_on", note=60, velocity=100, channel=0
            )
        case "construct_defaults":
            operation = partial(mido.Message, "note_on", note=60)
            expected = b"\x90\x3c\x40"
        case "edit_channel":
            operation = partial(full.copy, channel=4)
            expected = b"\x94\x3c\x64"
        case "transpose":

            def transpose() -> mido.Message:
                return full.copy(note=note_attributes.note + 12)

            operation = transpose
            expected = b"\x90\x48\x64"
        case "decode_one":
            operation = partial(mido.Message.from_bytes, NOTE_PACKET)
        case _:
            raise ValueError(f"Unknown CPU workload: {workload}")
    assert bytes(operation().bytes()) == expected
    return operation

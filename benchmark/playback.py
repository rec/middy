"""Measure the timing of a tempo change at the native destination."""

from contextlib import ExitStack
from io import BytesIO
from time import perf_counter

import mido
from middy import Output, Reader

from live_instrument import Arrival, Instrument
from live_metrics import compare, distribution


def song(pairs: int) -> tuple[bytes, list[Arrival]]:
    midi = mido.MidiFile(type=1, ticks_per_beat=500)
    conductor = midi.add_track()
    conductor.append(mido.MetaMessage("set_tempo", tempo=500_000))
    conductor.append(mido.MetaMessage("set_tempo", tempo=250_000, time=pairs * 10))
    tracks = [midi.add_track(), midi.add_track()]
    expected = []
    for i in range(2 * pairs):
        channel = (i // 2) % 2
        note = i // 4 % 128
        velocity = 80 + i // 512
        off = i % 2
        tracks[channel].append(
            mido.Message(
                "note_off" if off else "note_on",
                channel=channel,
                note=note,
                velocity=velocity,
                time=10 if off else (30 if i >= 4 else i * 10),
            )
        )
        offset = min(i, pairs) * 10_000_000 + max(i - pairs, 0) * 5_000_000
        expected.append(
            (offset, bytes([(0x80 if off else 0x90) + channel, note, velocity]))
        )
    data = BytesIO()
    midi.save(file=data)
    return data.getvalue(), expected


def playback_error(expected: list[Arrival], actual: list[Arrival]) -> dict[str, object]:
    counts, matched = compare([m for _, m in expected], actual)
    if (
        len(matched) != len(expected)
        or len(actual) != len(expected)
        or counts["out_of_order"]
    ):
        return {
            **counts,
            "unit": "us",
            "value": None,
            "reason": "arrival sequence differs from score",
        }
    summary = distribution(
        [
            abs(matched[i] - matched[0] - offset)
            for i, (offset, _) in enumerate(expected)
            if i
        ]
    )
    return {**counts, **summary, "unit": "us", "value": summary["p50"]}


def timed_playback(
    library: str, instrument: Instrument, quick: bool
) -> dict[str, object]:
    from live_ports import open_output

    data, expected = song(64 if quick else 512)
    with ExitStack() as stack:
        output = open_output(stack, library, instrument.destination)
        if library == "Middy":
            assert isinstance(output, Output)
            with Reader(BytesIO(data)) as reader:
                output.send(reader.timed(stream="song"))
        elif library == "Mido":
            assert isinstance(output, mido.ports.BaseOutput)
            for message in mido.MidiFile(file=BytesIO(data)).play(now=perf_counter):
                output.send(message)
        else:
            raise ValueError(library)
        instrument.wait(len(expected))
        return playback_error(expected, instrument.drain())

from io import BytesIO

import mido
from middy import NoteOff, NoteOn, Reader, midi1

from playback import playback_error, song


def test_score_offsets_across_tempo_change() -> None:
    data, score = song(64)
    with Reader(BytesIO(data)) as reader:
        events = list(reader.timed(stream="song"))
    for event, (offset, packet) in zip(events, score, strict=True):
        assert isinstance(event, (NoteOn, NoteOff))
        assert midi1.encode(event) == packet
        assert event.timestamp is not None
        seconds = event.timestamp.seconds
        assert seconds.numerator * 10**9 == seconds.denominator * offset
    elapsed = 0.0
    actual = []
    for msg in mido.MidiFile(file=BytesIO(data)):
        elapsed += msg.time
        if not msg.is_meta:
            actual.append((round(elapsed * 1e9), msg.bin()))
    assert actual == score


def test_playback_rejects_missing_notes_and_ignores_startup() -> None:
    _, score = song(8)
    arrivals = [(t + 123456, m) for t, m in score]
    assert playback_error(score, arrivals)["max"] == 0
    assert playback_error(score, arrivals[1:])["value"] is None

"""Note observations retain encoding meaning without claiming device voices."""

import pytest

from middy import (
    MidiError,
    Note,
    NoteNamer,
    NoteOverflow,
    NoteRangeError,
    events,
    messages,
    midi,
    midi1,
    notes,
)


def event(
    message: messages.Message, *, stream: str = "s", clock: str = "c"
) -> messages.Message:
    return (message).replace(
        stream=stream,
        timestamp=events.Timestamp(ticks=0, clock=events.Clock(identity=clock)),
    )


def test_transpose_and_channel_change_preserve_metadata_and_attributes() -> None:
    on = messages.NoteOn(
        "Db4", 1000, channel=2, version=2, group=3, attribute_type=1, attribute_data=23
    )
    source = event(on)
    assert isinstance(source, messages.NoteOn)
    assert source.transpose(0) is source
    shifted = source.transpose(12, overflow="fail").replace(channel=4)
    assert shifted == on.replace(note=73, channel=4)
    assert shifted.timestamp == source.timestamp and shifted.stream == "s"
    assert shifted.note is notes.Cs5
    assert source.note is notes.Db4


def test_repeated_notes_count_releases_without_pairing_instances() -> None:
    tracker = notes.Tracker()
    on = messages.NoteOn(channel=1, note=60, velocity=100)
    tracker.feed(event(on))
    tracker.feed(event(on))
    before = tracker.snapshot()
    tracker.feed(event(on.replace(velocity=0)))
    channel = tracker.snapshot().channels[0]
    assert channel.notes[0].note.name == "C4"
    assert channel.notes[0].held == channel.notes[0].released == 1
    assert before.channels[0].notes[0].held == 2
    tracker.feed(event(messages.NoteOff(channel=1, note=60, velocity=0)))
    tracker.feed(event(messages.NoteOff(channel=1, note=60, velocity=0)))
    channel = tracker.snapshot().channels[0]
    assert channel.notes[0].held == 0 and channel.notes[0].released == 2
    assert channel.unmatched_releases == 1 and channel.uncertain
    before.channels.clear()
    assert len(before.channels) == 1
    with pytest.raises(AttributeError):
        channel.notes[0].held = 2  # ty: ignore[invalid-assignment]
    tracker.feed(event(on, stream="other"))
    other, original = tracker.snapshot().channels
    assert other.source == "other" and other.notes[0].held == 1
    assert tracker.channel_states("other", channel=1)[0].notes[0].held == 1
    assert tracker.channel_states("other", channel=2) == []
    tracker.invalidate(source="other")
    assert tracker.channel_states("other", channel=1)[0].uncertain
    assert original.unmatched_releases == 1
    with pytest.raises(ValueError, match="stream"):
        tracker.feed(on)


def test_ump_groups_and_protocols_preserve_zero_velocity_note_on_meaning() -> None:
    tracker = notes.Tracker()
    on = messages.NoteOn(channel=1, note=60, velocity=0)
    tracker.feed(event(on))
    tracker.feed(event(on.replace(group=16)))
    tracker.feed(
        event(
            messages.NoteOn(
                version=2,
                group=16,
                channel=1,
                note=60,
                velocity=0,
                attribute_type=0,
                attribute_data=0,
            )
        )
    )
    channels = tracker.snapshot().channels
    assert len(channels) == 3
    assert channels[0].group is None and channels[0].unmatched_releases == 1
    assert channels[1].version == 1 and channels[1].unmatched_releases == 1
    assert channels[2].version == 2 and channels[2].notes[0].held == 1
    assert channels[2].group == 16


def test_pedal_values_and_channel_modes_do_not_invent_sounding_voices() -> None:
    tracker = notes.Tracker()
    on = messages.NoteOn(channel=1, note=60, velocity=1)
    tracker.feed(event(on))
    tracker.feed(event(messages.ControlChange(channel=1, controller=64, value=127)))
    tracker.feed(event(messages.ControlChange(channel=1, controller=66, value=64)))
    tracker.feed(event(messages.NoteOff(channel=1, note=60, velocity=0)))
    channel = tracker.snapshot().channels[0]
    assert channel.sustain == 127 and channel.sostenuto == 64
    assert channel.notes[0].held == 0 and channel.notes[0].released == 1
    tracker.feed(event(messages.ControlChange(channel=1, controller=121, value=0)))
    channel = tracker.snapshot().channels[0]
    assert channel.sustain is None and channel.sostenuto is None
    assert channel.notes[0].released == 1
    tracker.feed(event(on))
    tracker.feed(event(messages.ControlChange(channel=1, controller=123, value=0)))
    assert tracker.snapshot().channels[0].notes[0].released == 2
    tracker.feed(event(on))
    tracker.feed(event(messages.ControlChange(channel=1, controller=120, value=0)))
    channel = tracker.snapshot().channels[0]
    assert channel.notes[0].held == 0 and channel.notes[0].released == 2
    tracker.feed(
        event(
            messages.ControlChange(
                version=2, group=1, channel=1, controller=64, value=0xFEDCBA98
            )
        )
    )
    assert tracker.snapshot().channels[1].sustain == 0xFEDCBA98


def test_loss_and_clock_changes_invalidate_only_affected_history() -> None:
    tracker = notes.Tracker()
    on = messages.NoteOn(channel=1, note=60, velocity=1)
    tracker.feed(event(on))
    tracker.feed(event(on, clock="other"))
    channel = tracker.snapshot().channels[0]
    assert channel.uncertain and channel.notes[0].held == 1
    tracker.invalidate("s")
    assert tracker.snapshot().channels[0].notes == []
    decoder = events.PacketDecoder(stream="s", encoding=midi.Encoding.Midi1Bytes)
    tracker.feed(decoder.loss(lost=1, reason="known loss"))
    tracker.feed(event(on.replace(channel=2)))
    assert tracker.snapshot().channels[1].uncertain
    assert tracker.snapshot().boundaries == 3
    tracker.feed(event(messages.SystemReset()))
    assert tracker.snapshot().channels[1].notes == []
    assert tracker.snapshot().boundaries == 4


def test_reset_affects_existing_and_future_channels_only_in_its_group() -> None:
    tracker = notes.Tracker()
    for group in (1, 2):
        tracker.feed(event(messages.NoteOn(60, channel=1, group=group)))
    tracker.feed(event(messages.SystemReset(group=1)))
    for group in (1, 2):
        tracker.feed(event(messages.NoteOn(60, channel=2, group=group)))

    assert tracker.channel_states("s", channel=1, group=1)[0].notes == []
    assert tracker.channel_states("s", channel=1, group=2)[0].notes[0].held == 1
    for channel in (1, 2):
        assert tracker.channel_states("s", channel=channel, group=1)[0].uncertain
        assert not tracker.channel_states("s", channel=channel, group=2)[0].uncertain
    assert tracker.snapshot().boundaries == 1


def test_capacity_retains_admitted_channels_and_counts_omitted_events() -> None:
    tracker = notes.Tracker(detail_limit=1)
    on = messages.NoteOn(channel=1, note=60, velocity=1)
    tracker.feed(event(on))
    tracker.feed(event(on.replace(channel=2)))
    tracker.feed(event(on))
    report = tracker.snapshot()
    assert len(report.channels) == 1 and report.omitted_events == 1
    assert report.channels[0].notes[0].held == 2
    with pytest.raises(ValueError):
        notes.Tracker(detail_limit=0)


@pytest.mark.parametrize("middle_c", [3, 4, 5])
@pytest.mark.parametrize("flats", [False, True])
@pytest.mark.parametrize("unicode", [False, True])
def test_every_pitch_round_trips(middle_c: int, flats: bool, unicode: bool) -> None:
    namer = NoteNamer(middle_c=middle_c, flats=flats, unicode=unicode)
    assert namer(Note(60)) == f"C{middle_c}"
    for i in range(128):
        note = Note(i)
        assert namer.parse(namer(note)) == note


def test_formatting_does_not_change_authored_spelling() -> None:
    note = Note("db4")
    assert note.name == "Db4"
    assert str(note) == notes.namer(note) == NoteNamer()(note) == "C♯4"
    assert NoteNamer(flats=True)(note) == "D♭4"
    assert NoteNamer(unicode=False)(note) == "C#4"
    assert NoteNamer(flats=True, unicode=False)(note) == "Db4"
    assert (note.letter, note.accidental, note.octave, note.pitch_class) == (
        "D",
        -1,
        4,
        1,
    )
    assert repr(note) == "Note('Db4')"
    assert note.unicode().as_sharp() is notes.Cs4
    assert notes.Cs4.as_flat().ascii() is note
    assert Note("F##4").unicode() is Note("F𝄪4")
    assert Note("A𝄫4").ascii() is Note("Abb4")
    assert Note("C###4") == Note("E♭4")
    assert Note("B#3").octave == 3
    assert Note("Cb4").octave == 4
    assert Note("G4").spell("f") is Note("F𝄪4")
    assert NoteNamer(middle_c=3).parse("C3").spell("B").name == "B♯2"
    assert NoteNamer(middle_c=3).parse("C3") is not Note("C3")
    with pytest.raises(AttributeError):
        note.name = "C#4"  # ty: ignore[invalid-assignment]
    with pytest.raises(ValueError):
        notes.namer.flats = True  # ty: ignore[invalid-assignment]


def test_intern_by_spelling_compare_by_pitch() -> None:
    a = notes.Cs4
    b = notes.db4
    assert a is notes.cs4 is Note("C♯4") is Note(a) is Note(61)
    assert a is not b and a == b == 61 and 61 == a
    assert getattr(notes, "C#4") is Note("C#4")
    assert getattr(notes, "D♭4") is Note("D♭4")
    assert notes.C_1 is Note("C-1") is Note(0)
    assert notes.Css4 == notes.D4
    assert len({a, b, 61}) == 1
    assert notes.C4 < b < notes.D4
    assert int(a) == 61 and bytes([a]) == bytes([61])
    assert a + 12 == 12 + a == notes.Cs5
    assert a - 1 == notes.C4 and a - notes.C4 == 1
    with pytest.raises(TypeError):
        a + b
    with pytest.raises(ValueError):
        notes.C_1 - 1
    with pytest.raises(ValueError):
        notes.G9 + 1


@pytest.mark.parametrize("middle_c", [3, 5])
def test_transposition_keeps_middle_c_convention(middle_c: int) -> None:
    key = NoteNamer(middle_c=middle_c).parse(f"Db{middle_c}")
    assert key.transpose(0) is key
    assert key.transpose() is key
    shifted = key + 12
    assert shifted is key.transpose(12) and shifted == 73
    assert shifted.name == f"C♯{middle_c + 1}"
    assert shifted.middle_c == middle_c
    assert (shifted - 12).name == f"C♯{middle_c}"


def test_invalid_note_inputs() -> None:
    for invalid in ("", "H4", "C", "Cb-1", "G#9", "C#b4", "C+4", "C_", "C4.5", -1, 128):
        with pytest.raises(ValueError):
            Note(invalid)
    with pytest.raises(TypeError):
        Note(True)
    with pytest.raises(ValueError):
        NoteNamer(middle_c=2)
    with pytest.raises(AttributeError):
        _ = notes.Gis  # ty: ignore[missing-attribute]


def test_message_spellings_and_wire_round_trip() -> None:
    note = Note("Db4")
    for message in (
        messages.NoteOn("Db4"),
        messages.NoteOff(note),
        messages.PolyPressure(note),
        messages.NoteOn("Db4", version=2),
        messages.PerNotePitchBend(group=1, channel=1, note=note, value=0),
        messages.PerNoteManagement(group=1, channel=1, note=note, flags=0),
        messages.PerNoteController(
            group=1, channel=1, note=note, controller=1, value=0
        ),
    ):
        assert message.note is note
        assert message.replace(channel=2).note is note
        assert message.replace(note="C#4").note is Note("C#4")
        assert message.transpose(0) is message
        assert message.transpose(12, overflow=NoteOverflow.FAIL).note == 73
    assert messages.TimedNote(1, "Db4").note is note
    wire = midi1.encode(messages.NoteOn(note, channel=1))
    assert wire == bytes([0x90, 61, 90])
    (decoded,) = midi1.Decoder().feed(wire)
    assert isinstance(decoded, messages.NoteOn) and decoded.note is notes.Cs4


@pytest.mark.parametrize(
    ("number", "shift", "folded", "clipped"),
    [
        (127, 2, 117, 127),
        (0, -2, 10, 0),
        (60, 68, 116, 127),
        (60, -61, 11, 0),
        (127, 2**63 - 1, 122, 127),
        (0, -(2**63), 4, 0),
    ],
)
def test_transpose_overflow(number: int, shift: int, folded: int, clipped: int) -> None:
    note = Note(number)
    assert note.transpose(shift) is None
    assert note.transpose(shift, overflow=NoteOverflow.DROP) is None
    assert note.transpose(shift, overflow=NoteOverflow.FOLD) == folded
    assert note.transpose(shift, overflow="clip") == clipped
    with pytest.raises(NoteRangeError) as caught:
        note.transpose(shift, overflow="fail")
    assert isinstance(caught.value, MidiError)
    assert isinstance(caught.value, ValueError)
    assert (caught.value.number, caught.value.min, caught.value.max) == (
        number + shift,
        0,
        127,
    )


def test_note_transpose_accepts_interval_units() -> None:
    assert notes.C4.transpose("1 octave") == notes.C5
    assert notes.C4.transpose("-5 semitones") == notes.G3
    with pytest.raises(ValueError):
        notes.C4.transpose("1.5 semitones")


def test_transpose_checks_inclusive_bounds_after_shifting() -> None:
    assert notes.B3.transpose(1, min="C4") == notes.C4
    assert notes.C5.transpose(-1, max=notes.B4) == notes.B4
    assert notes.C4.transpose(-1, min=60) is None
    assert notes.B4.transpose(1, max="B4") is None
    assert notes.Db4.transpose(min=61, max=61) is notes.Db4
    assert notes.E6.transpose(min="C4", max="B4", overflow="fold") == notes.E4
    assert notes.C4.transpose(20, min=61, max=61, overflow="clip") == 61
    with pytest.raises(NoteRangeError, match=r"60\.\.=71, got 72"):
        notes.B4.transpose(1, min=60, max=71, overflow="fail")


@pytest.mark.parametrize("shift", [-(2**63), -35, -1, 0, 11, 12, 50, 2**63 - 1])
def test_fold_inside_one_octave(shift: int) -> None:
    shifted = notes.C4.transpose(shift, min="C4", max=notes.B4, overflow="fold")
    assert shifted.number == 60 + shift % 12


def test_transpose_rejects_invalid_bounds_before_shifting() -> None:
    for value in (notes.C4, messages.TimingClock(), messages.Chord()):
        with pytest.raises(ValueError, match="min"):
            value.transpose(0, min=61, max=60)
        with pytest.raises(ValueError, match="12 consecutive"):
            value.transpose(0, min=60, max=70, overflow="fold")
        with pytest.raises(ValueError):
            value.transpose(0, min=-1)
        with pytest.raises(ValueError):
            value.transpose(0, max=128)
        with pytest.raises(TypeError):
            value.transpose(0, min=True)


def test_overflow_is_validated_even_without_a_pitch_change() -> None:
    for value in (notes.C4, messages.NoteOn(60), messages.TimingClock()):
        with pytest.raises(ValueError, match="overflow"):
            value.transpose(0, overflow="wrap")

"""Exercise the public values using the shared representation contract."""

import sys
from collections.abc import Callable
from pathlib import Path
from struct import calcsize
from subprocess import run

import pytest
from native import middy_messages

import middy
from middy import events, messages


@pytest.mark.parametrize(
    ("constructor", "values", "changes"),
    [
        (middy.NoteOn, {"note": 60}, {"note": 128}),
        (middy.ProgramChange, {"program": 1}, {"program": False}),
        (middy.SysEx, {"data": b"\x01"}, {"data": b"\x80"}),
        (middy.gm.GmMode, {"mode": "gm1", "device_id": 127}, {"mode": 1}),
        (
            messages.ParameterController,
            {"group": 1, "channel": 1, "bank": 0, "index": 0, "value": 0},
            {"family": 1},
        ),
        (
            middy.ci.EndpointInquiry,
            {"header": middy.ci.Header(source_muid=1, destination_muid=2)},
            {"header": None},
        ),
        (middy.tuning.BulkDumpRequest, {"device_id": 0, "program": 0}, {"bank": 128}),
        (
            middy.ump.SysEx8Packet,
            {"group": 1, "format": 0, "stream_id": 0, "data": b""},
            {"aborted": 1},
        ),
        (
            middy.gm.KeyBasedControl,
            {"device_id": 127, "channel": 1, "note": 60, "entries": [(7, 10)]},
            {"max_entries": 0},
        ),
    ],
)
def test_replace_uses_constructor_validation(
    constructor: Callable[..., messages.Message],
    values: dict[str, object],
    changes: dict[str, object],
) -> None:
    original = constructor(**values)
    with pytest.raises((TypeError, ValueError)) as constructed:
        constructor(**(values | changes))
    with pytest.raises(type(constructed.value)) as replaced:
        original.replace(**changes)  # ty: ignore[invalid-argument-type]
    assert str(replaced.value) == str(constructed.value)
    assert getattr(replaced.value, "__notes__", []) == getattr(
        constructed.value, "__notes__", []
    )
    assert original == constructor(**values)


def test_optional_provenance_does_not_inflate_message_objects() -> None:
    assert messages.Message.__basicsize__ == object.__basicsize__ + calcsize("P")
    clock = events.Clock(identity="capture", origin="test")
    timestamp = events.Timestamp(ticks=12, clock=clock)
    port = events.PortInfo(
        name="Keyboard", backend=middy.Backend.CoreMidi, backend_id=1
    )
    span = events.SourceSpan(
        first_packet=1,
        last_packet=1,
        first_timestamp=timestamp,
        last_timestamp=timestamp,
    )
    sizes: dict[str, int] = {}
    for m in [
        messages.NoteOn(60),
        messages.NoteOff(60),
        messages.TimingClock(),
        messages.SysEx(b""),
    ]:
        tagged = m.replace(port=port, timestamp=timestamp, stream="keyboard", span=span)
        assert tagged.port == port and m.port is None
        assert sys.getsizeof(m) <= object.__basicsize__ + 8 * calcsize("P")
        assert sys.getsizeof(tagged) == sys.getsizeof(m)
        assert (tagged.timestamp, tagged.stream, tagged.span) == (
            timestamp,
            "keyboard",
            span,
        )
        assert m.timestamp is None and m.stream is None and m.span is None
        sizes[type(m).__name__] = sys.getsizeof(m)
    print("Python Message base size:", messages.Message.__basicsize__)
    print("Python fixed message sizes:", sizes)


def test_profile_replacements_construct_immutable_metadata() -> None:
    timestamp = events.Timestamp(ticks=12, clock=events.Clock(identity="capture"))
    port = events.PortInfo(
        name="Keyboard", backend=middy.Backend.CoreMidi, backend_id=1
    )
    span = events.SourceSpan(first_packet=1, last_packet=1)
    for m in [
        middy.gm.GmMode("gm1", device_id=127),
        middy.universal.IdentityRequest(device_id=127),
        middy.mpe.ZoneConfiguration(manager_channel=1, members=4),
        middy.timecode.FullFrame(
            device_id=127,
            rate=middy.timecode.FrameRate.Fps24,
            hours=0,
            minutes=0,
            seconds=0,
            frames=0,
        ),
        middy.tuning.BulkDumpRequest(device_id=0, program=0),
        middy.ci.EndpointInquiry(
            header=middy.ci.Header(source_muid=1, destination_muid=2)
        ),
        middy.ump.Noop(),
        messages.PerNotePitchBend(group=1, channel=1, note=60, value=0),
        middy.gm.KeyBasedControl(
            device_id=127, channel=1, note=60, entries=[(7, 10)], max_entries=4
        ),
    ]:
        tagged = m.replace(timestamp=timestamp, stream="keyboard", span=span)
        copied = tagged.replace()
        assert type(copied) is type(m)
        assert copied == m and hash(copied) == hash(m)
        assert (copied.timestamp, copied.stream, copied.span) == (
            timestamp,
            "keyboard",
            span,
        )
        assert m.timestamp is None and m.stream is None and m.span is None
        cleared = tagged.replace(timestamp=None, stream=None, span=None)
        assert (
            cleared.timestamp is None
            and cleared.stream is None
            and cleared.span is None
        )
        assert (tagged.timestamp, tagged.stream, tagged.span) == (
            timestamp,
            "keyboard",
            span,
        )
        assert getattr(copied, "max_entries", None) == getattr(m, "max_entries", None)
        port_only = m.replace(port=port)
        assert port_only.port == port and port_only.replace().port == port
        assert m.port is None and port_only.replace(port=None).port is None


def test_midi2_controller_families_preserve_values_and_per_note_validation() -> None:
    import pytest

    from middy import events, ump

    stamp = events.Timestamp(ticks=3, clock=events.Clock(identity="controller"))
    for registered in [
        messages.ParameterController(
            group=3, channel=2, bank=1, index=2, value=2**32 - 1
        ),
        messages.RelativeParameterController(
            group=3, channel=2, bank=1, index=2, value=-(2**31)
        ),
        messages.PerNoteController(
            group=3, channel=2, note=60, controller=1, value=2**32 - 1
        ),
    ]:
        assignable = registered.replace(family=messages.ControllerFamily.Assignable)
        assert (
            registered.family == messages.ControllerFamily.Registered
            and len({registered, assignable}) == 2
        )
        assert (
            assignable.replace(family=messages.ControllerFamily.Registered)
            == registered
        )
        assert (ump.encode(registered)[0] ^ ump.encode(assignable)[0]) == 0x00100000
        for value in (registered, assignable):
            assert ump.decode(ump.encode(value)) == value
            marked = value.replace(timestamp=stamp, stream="keys")
            assert marked.replace(channel=4).timestamp == stamp
            assert (
                marked.replace(family=messages.ControllerFamily.Assignable).stream
                == "keys"
            )
        with pytest.raises(TypeError):
            registered.replace(family="other")
    per_note = messages.PerNoteController(
        group=1,
        channel=1,
        note=60,
        controller=255,
        value=1,
        family=messages.ControllerFamily.Assignable,
    )
    with pytest.raises(ValueError):
        per_note.replace(family=messages.ControllerFamily.Registered)
    transposed = per_note.transpose(12)
    assert transposed is not None
    assert transposed.family == messages.ControllerFamily.Assignable
    assert transposed.note == 72


def test_program_changes_preserve_bank_pairs_and_derive_midi2_bank_validity() -> None:
    import pytest

    from middy import events, midi1, ump

    plain = messages.ProgramChange(34, 2)
    banked = plain.replace(bank_msb=0, bank_lsb=8)
    assert plain.bank_msb is None and plain.bank_lsb is None
    assert banked != plain and banked.replace(bank_msb=None, bank_lsb=None) == plain
    for version in (1, 2):
        with pytest.raises(ValueError, match="together"):
            messages.ProgramChange(34, version=version, bank_msb=0)
        with pytest.raises(ValueError, match="together"):
            messages.ProgramChange(34, version=version, bank_lsb=8)
    stamp = events.Timestamp(ticks=12, clock=events.Clock(identity="program"))
    marked = banked.replace(timestamp=stamp, stream="keys")
    pair = midi1.expand(marked)
    assert (
        b"".join(midi1.encode(p) for p in pair) == b"\xb1\x00\x00\xb1\x20\x08\xc1\x21"
    )
    assert all(p.timestamp == stamp and p.stream == "keys" for p in pair)
    with pytest.raises(ValueError, match="expansion"):
        midi1.encode(banked)
    native = messages.ProgramChange(34, 2, version=2, bank_msb=0, bank_lsb=8)
    assert ump.decode(ump.encode(native)) == native
    assert ump.encode(native)[0] & 1 == 1
    assert ump.encode(native.replace(bank_msb=None, bank_lsb=None))[0] & 1 == 0
    assert banked.replace(program=35).bank_lsb == 8


def test_midi_versions_share_classes_without_reinterpreting_values() -> None:
    import pytest

    from middy import events, midi1, translation, ump

    pairs = [
        (messages.NoteOn(60, 127, 1), messages.NoteOn(60, 65535, 1, version=2)),
        (messages.NoteOff(60, 127, 1), messages.NoteOff(60, 65535, 1, version=2)),
        (
            messages.PolyPressure(60, 127, 1),
            messages.PolyPressure(60, 2**32 - 1, 1, version=2),
        ),
        (
            messages.ControlChange(7, 127, 1),
            messages.ControlChange(7, 2**32 - 1, 1, version=2),
        ),
        (messages.ProgramChange(128, 1), messages.ProgramChange(128, 1, version=2)),
        (
            messages.ChannelPressure(127, 1),
            messages.ChannelPressure(2**32 - 1, 1, version=2),
        ),
        (messages.PitchBend(8191, 1), messages.PitchBend(2**31 - 1, 1, version=2)),
    ]
    timestamp = events.Timestamp(ticks=12, clock=events.Clock(identity="capture"))
    for a, b in pairs:
        assert type(a) is type(b) and a != b
        assert (a.version, a.group, b.version, b.group) == (1, None, 2, 1)
        assert midi1.encode(a)
        assert ump.decode(ump.encode(b)) == b
        marked = b.replace(timestamp=timestamp, stream="keyboard")
        assert marked == b and hash(marked) == hash(b)
        assert marked.replace(channel=2).timestamp == timestamp
        assert marked.replace(channel=2).stream == "keyboard"
        with pytest.raises(ValueError):
            midi1.encode(b)
        with pytest.raises((ValueError, TypeError)):
            ump.encode(a)
        with pytest.raises(ValueError, match="version"):
            a.replace(version=2)
        with pytest.raises(ValueError, match="version"):
            b.replace(version=1)
        assert a.replace(group=1).group == 1
    note = messages.NoteOn(60, version=2)
    assert note.channel is None and note.velocity == translation.scale_up(
        value=90, source_bits=7, destination_bits=16
    )
    assert messages.NoteOn(60, 90, version=2).velocity == 90
    with pytest.raises(ValueError):
        ump.encode(note)
    attributed = note.replace(channel=2, group=3, attribute_type=3, attribute_data=123)
    shifted = attributed.replace(timestamp=timestamp).transpose(12)
    assert shifted == attributed.replace(note=72)
    assert shifted.timestamp == timestamp
    with pytest.raises(ValueError):
        messages.NoteOn(60, attribute_type=0)
    with pytest.raises(TypeError):
        messages.ProgramChange(1, options=0)  # ty: ignore[unknown-argument]


def test_public_messages_preserve_the_frozen_representation_contract() -> None:
    middy_messages.verify(messages)


def test_message_import_does_not_initialize_midi_runtime() -> None:
    fixture = Path(__file__).parent / "native" / "middy_message_import.py"
    run([sys.executable, str(fixture)], check=True, timeout=10)


def test_unassigned_messages_preserve_identity_until_resolved() -> None:
    import pytest

    from middy import midi1

    note = messages.NoteOn(60)
    assert note.channel is None and note.velocity == 90
    assert note == note.replace() and hash(note) == hash(note.replace())
    assert note != note.replace(channel=1)
    assert note.replace(channel=2).replace(channel=None) == note
    with pytest.raises(ValueError, match="unassigned"):
        midi1.encode(note)
    assert midi1.encode(note.replace(channel=2)) == b"\x91\x3c\x5a"
    command = messages.ParameterSet(0, 256)
    assert command.resolution == 14 and command.channel is None
    with pytest.raises(ValueError, match="unassigned"):
        midi1.expand(command)
    assert midi1.expand(command.replace(channel=3))
    assert midi1.encode(messages.NoteOff(60, channel=1)) == b"\x80\x3c\x00"
    assert midi1.encode(messages.SongPosition(1)) == b"\xf2\x01\x00"


def test_full_notes_delegate_midi_validation_and_keep_authored_duration() -> None:
    import pytest

    note = messages.TimedNote("500 ms", 60)
    assert (note.duration, note.note, note.velocity, note.channel) == (
        "500 ms",
        middy.Note(60),
        90,
        None,
    )
    assert messages.Rest("1 beat").duration == "1 beat"
    expressive = messages.TimedNote(2, 64, start="20 ms").bend(at=1, semitones=2)
    assert repr(expressive) == (
        "TimedNote(duration=2, note=Note('E4'), velocity=90,"
        " channel=None, start='20 ms')"
        ".bend(at=1, semitones=2.0)"
    )
    for duration in [-1, float("inf"), float("nan"), True, "1 Hz", "-1 beat"]:
        with pytest.raises((ValueError, TypeError)):
            messages.TimedNote(duration, 60)
        with pytest.raises((ValueError, TypeError)):
            messages.Rest(duration)
    for fields in [
        {"note": 128},
        {"note": True},
        {"note": 60, "velocity": 128},
        {"note": 60, "channel": 17},
    ]:
        with pytest.raises((ValueError, TypeError)):
            messages.TimedNote(1, **fields)
    with pytest.raises(AttributeError):
        note.duration = 2  # ty: ignore[invalid-assignment]


def test_timed_values_compare_and_hash_by_exact_musical_content() -> None:
    first = messages.TimedNote("500 ms", "Db4", start="1/2 beat").bend("125 ms", 2)
    equal = messages.TimedNote(0.5, "C#4", start="0.5 beat").bend(0.125, 2.00001)
    assert first == equal
    assert hash(first) == hash(equal)
    assert first != first.replace(start=0.5)
    assert first != first.replace(duration="0.5 beat")
    assert first != messages.TimedNote(0.5, "Db4", start="0.5 beat").bend(0.25, 2)
    assert first != messages.TimedNote(0.5, "Db4", start="0.5 beat").bend(0.125, 3)

    second = messages.TimedNote("1/3 beat", "D4")
    assert messages.Chord(first, second) == messages.Chord(equal, second)
    assert hash(messages.Chord(first, second)) == hash(messages.Chord(equal, second))
    assert messages.Chord(first, second) != messages.Chord(second, equal)
    assert messages.Chord(first, second) != messages.Chord(equal, second, second)
    assert messages.Rest("1/3 second") == messages.Rest("1000/3 ms")
    assert hash(messages.Rest("1/3 second")) == hash(messages.Rest("1000/3 ms"))
    assert messages.Rest("1/3 beat") != messages.Rest("1/3 second")


def test_full_note_transposition_preserves_performance() -> None:
    note = messages.TimedNote("1 beat", 120, 71, 3, start="20 ms").bend("5 ms", 2)
    assert note.transpose(0) is note
    assert note.transpose() is note
    assert note.transpose("1 octave") is None
    with pytest.raises(middy.NoteRangeError):
        note.transpose(12, overflow="fail")
    shifted = note.transpose(12, overflow=middy.NoteOverflow.CLIP)
    expected = messages.TimedNote("1 beat", 127, 71, 3, start="20 ms").bend("5 ms", 2)
    assert repr(shifted) == repr(expected)
    assert note.note == 120


def test_authored_replacements_validate_fields_and_keep_pitch_bends() -> None:
    note = messages.TimedNote("1 beat", 60, 71, 3, start="20 ms").bend("5 ms", 2)
    edited = note.replace(duration=0.5, note="D4", channel=None)
    expected = messages.TimedNote(0.5, "D4", 71, start="20 ms").bend("5 ms", 2)
    assert repr(edited) == repr(expected)
    assert (note.duration, note.note, note.channel) == ("1 beat", 60, 3)
    with pytest.raises(ValueError):
        note.replace(note=128)
    with pytest.raises(ValueError):
        note.replace(channel=17)

    chord = messages.Chord(note)
    assert chord.replace(notes=[edited, note]).notes == (edited, note)
    assert chord.notes == (note,)
    with pytest.raises(TypeError):
        chord.replace(notes=[0.5])  # ty: ignore[invalid-argument-type]

    rest = messages.Rest("1 beat")
    assert rest.replace(duration=0.5).duration == 0.5
    assert rest.duration == "1 beat"
    with pytest.raises(ValueError):
        rest.replace(duration=-1)


def test_chord_can_be_folded_into_a_register_without_an_interval() -> None:
    chord = messages.Chord(*(messages.TimedNote(1, n) for n in (35, 60, 71, 84)))
    assert chord.notes[0].transpose(min=60) is None
    assert chord.notes[3].transpose(max=71, overflow="clip").note == 71
    high = chord.transpose(min="C4", max=middy.notes.B4)
    assert high is not None
    assert [n.note for n in high.notes] == [60, 71]
    folded = chord.transpose(min=60, max=71, overflow="fold")
    assert [n.note for n in folded.notes] == [71, 60, 71, 60]
    with pytest.raises(middy.NoteRangeError):
        chord.transpose(max=71, overflow="fail")


def test_chord_transposes_each_voice_in_order() -> None:
    chord = messages.Chord(*(messages.TimedNote(1, n) for n in (110, 115, 120)))
    assert chord.transpose(0) is chord
    assert chord.transpose() is chord
    high = chord.transpose("1 octave")
    assert high is not None
    assert [n.note for n in high.notes] == [122, 127]
    assert chord.transpose(18) is None
    assert messages.Chord().transpose(0) is None
    folded = chord.transpose(12, overflow="fold")
    assert [n.note for n in folded.notes] == [122, 127, 120]
    clipped = chord.transpose(12, overflow="clip")
    assert [n.note for n in clipped.notes] == [122, 127, 127]
    with pytest.raises(middy.NoteRangeError):
        chord.transpose(12, overflow="fail")
    assert [n.note for n in chord.notes] == [110, 115, 120]


def test_note_transposition_checks_range_and_preserves_channel_and_velocity() -> None:
    for constructor in (messages.NoteOn, messages.NoteOff):
        note = constructor(60, 75)
        shifted = note.transpose(12)
        assert shifted is not None
        assert (shifted.note, shifted.velocity, shifted.channel) == (72, 75, None)
        assert note.note == 60
        assert note.transpose(-60).note == 0
        assert note.transpose(67).note == 127
        for semitones in (-61, 68):
            assert note.transpose(semitones) is None
            with pytest.raises(middy.NoteRangeError, match="note must be in"):
                note.transpose(semitones, overflow="fail")
        assert constructor(120, 50, 3).transpose(7).channel == 3


def test_transformations_preserve_metadata_and_payload_identity() -> None:
    from middy import events, midi, midi1

    clock = events.Clock(identity="capture")
    timestamp = events.Timestamp(ticks=12, clock=clock)
    span = events.SourceSpan(first_packet=1, last_packet=1)
    port = events.PortInfo(name="Keyboard", backend=midi.Backend.CoreMidi, backend_id=1)
    for m in [
        messages.NoteOn(60, channel=2),
        messages.SysEx(b"\x7d\x01"),
        messages.TimingClock(),
        messages.ProgramChange(12, channel=2, bank_msb=0, bank_lsb=0),
        messages.NoteOn(60, channel=2).replace(group=1),
    ]:
        tagged = m.replace(timestamp=timestamp, stream="keyboard", span=span, port=port)
        assert tagged == m and hash(tagged) == hash(m)
        copied = tagged.replace()
        assert copied is not tagged and type(copied) is type(tagged)
        assert copied == tagged and hash(copied) == hash(tagged)
        assert copied.timestamp == timestamp
        assert copied.stream == "keyboard"
        assert copied.span == span
        assert copied.port == port
        assert m.timestamp is None and m.stream is None and m.span is None
        assert m.port is None
        assert m.replace(port=port).port == port
        cleared = tagged.replace(timestamp=None, stream=None, span=None, port=None)
        assert cleared.port is None
        assert (
            cleared.timestamp is None
            and cleared.stream is None
            and cleared.span is None
        )
    for m in [messages.NoteOn(120, channel=2), messages.NoteOff(120, channel=2)]:
        tagged = m.replace(timestamp=timestamp, stream="keyboard", span=span, port=port)
        changed = tagged.transpose(7, overflow="fail").replace(velocity=33)
        assert changed.note == 127 and changed.velocity == 33
        assert changed.port == port
        assert (changed.timestamp, changed.stream, changed.span) == (
            timestamp,
            "keyboard",
            span,
        )
        assert midi1.encode(tagged) == midi1.encode(m)
    assert not hasattr(events, "Event")


def test_metadata_rejects_empty_source_and_inconsistent_span() -> None:
    import pytest

    from middy import events

    clock = events.Clock(identity="one")
    other = events.Clock(identity="two")
    span = events.SourceSpan(
        first_packet=0,
        last_packet=0,
        first_timestamp=events.Timestamp(ticks=0, clock=clock),
        last_timestamp=events.Timestamp(ticks=1, clock=clock),
    )
    with pytest.raises(ValueError, match="empty stream"):
        messages.NoteOn(60).replace(stream="")
    with pytest.raises(ValueError):
        messages.NoteOn(60).replace(
            span=span, timestamp=events.Timestamp(ticks=2, clock=other)
        )


def test_transpose_defaults_to_the_same_message_object() -> None:
    from middy import events, ump

    timestamp = events.Timestamp(ticks=12, clock=events.Clock(identity="source"))
    for m in [
        messages.ControlChange(7, 90),
        messages.ChannelPressure(90),
        messages.PitchBend(100),
        messages.TimingClock(),
        messages.SysEx(b"\x7d\x01"),
        ump.Noop(),
        messages.TimingClock().replace(group=2),
    ]:
        tagged = m.replace(timestamp=timestamp, stream="keyboard")
        assert tagged.transpose(semitones=12) is tagged
        assert tagged.transpose() is tagged
        assert tagged.transpose(-12) is tagged


def test_transpose_shifts_all_note_addresses_and_preserves_other_fields() -> None:
    from middy import NoteNamer, events, gm

    timestamp = events.Timestamp(ticks=12, clock=events.Clock(identity="source"))
    span = events.SourceSpan(first_packet=1, last_packet=2)
    note = NoteNamer(middle_c=3).parse("Db3")
    for m in [
        messages.NoteOn(60, 100, 2),
        messages.NoteOff(60, 50, 2),
        messages.PolyPressure(60, 50, 2),
        messages.NoteOn(
            60, 40_000, 2, version=2, group=3, attribute_type=1, attribute_data=123
        ),
        messages.NoteOff(60, 30_000, 2, version=2, group=3),
        messages.PolyPressure(60, 0xFEDCBA98, 2, version=2, group=3),
        messages.PerNoteController(
            group=3, channel=2, note=60, controller=1, value=1234
        ),
        messages.PerNoteController(
            family=messages.ControllerFamily.Assignable,
            group=3,
            channel=2,
            note=60,
            controller=2,
            value=5678,
        ),
        messages.PerNotePitchBend(group=3, channel=2, note=60, value=-1234),
        messages.PerNoteManagement(group=3, channel=2, note=60, flags=3),
        gm.KeyBasedControl(device_id=1, channel=10, note=60, entries=[(7, 64)]),
    ]:
        tagged = m.replace(note=note, timestamp=timestamp, stream="keyboard", span=span)
        assert tagged.transpose(0) is tagged
        assert tagged.transpose() is tagged
        assert tagged.transpose(min="D4") is None
        assert tagged.transpose(0, min=62, max=73, overflow="fold") == tagged.replace(
            note=73
        )
        for semitones in (-(2**63), 2**63 - 1):
            assert tagged.transpose(semitones) is None
            with pytest.raises(middy.NoteRangeError, match="note must be in"):
                tagged.transpose(semitones, overflow="fail")
        assert tagged.transpose(67, overflow="fold") == tagged.replace(note=116)
        assert tagged.transpose(67, overflow="clip") == tagged.replace(note=127)
        shifted = tagged.transpose("1 octave")
        assert shifted == tagged.replace(note=73)
        assert shifted.note.name == "C♯4"
        assert type(shifted) is type(tagged)
        assert (shifted.timestamp, shifted.stream, shifted.span) == (
            timestamp,
            "keyboard",
            span,
        )
        assert tagged.note is note
    wrapped = (
        messages.PolyPressure(60, 50, 2)
        .replace(group=3)
        .replace(timestamp=timestamp, stream="keyboard", span=span)
    )
    shifted = wrapped.transpose(12)
    assert shifted == messages.PolyPressure(72, 50, 2, group=3)
    assert (shifted.timestamp, shifted.stream, shifted.span) == (
        timestamp,
        "keyboard",
        span,
    )

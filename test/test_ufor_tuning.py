"""Source resolution and MTS generation through the public tuning classes."""

from fractions import Fraction

import pytest

pytest.importorskip("ufor", reason="install middy[ufor]")

from ufor import scala
from ufor.tuning import Computed, FrequencyTable, IntervalPattern, RatioTable, Tuning

from middy import (
    messages,
    midi,
    midi1,
    tuning,
)


def test_conversion_returns_a_native_note_tuning() -> None:
    source = Tuning(source=RatioTable(ratios=["1", "3/2"]), root_note=69)
    assert tuning.convert(source, 70) == tuning.NoteTuning(
        note=70, pitch=tuning.Pitch(semitone=76, fraction=320)
    )
    assert tuning.convert(source, 69).pitch == tuning.Pitch(semitone=69, fraction=0)
    assert tuning.convert(source, "Bb4").note.name == "Bb4"
    with pytest.raises(KeyError, match="outside"):
        tuning.convert(source, 71)


@pytest.mark.parametrize(
    "source",
    [
        Tuning(source=FrequencyTable(frequencies=["440", "660"], first_note=69)),
        Tuning(source=IntervalPattern(intervals=["3/2"], repeat=False), root_note=69),
    ],
)
def test_finite_source_coverage_uses_its_actual_note_origin(source: Tuning) -> None:
    for n in [68, 71]:
        with pytest.raises(KeyError):
            tuning.convert(source, n)
    assert tuning.convert(source, 69).pitch == tuning.Pitch(semitone=69, fraction=0)
    assert tuning.convert(source, 70).pitch == tuning.Pitch(semitone=76, fraction=320)


def test_scala_and_computed_tunings_use_existing_ufor_resolution() -> None:
    table = scala.parse_scala("Three steps\n3\n9/8\n3/2\n2/1\n", name="three")
    for source in [Tuning(source=table), Tuning(source=Computed(notes_per_octave=19))]:
        for n in [69, 70, 71, 72]:
            assert (
                tuning.convert(source, n).pitch
                == tuning.Pitch.from_frequency(frequency_hz=float(source(n))).pitch
            )


def test_invalid_frequencies_and_evaluation_errors_raise() -> None:
    source = Tuning(
        source=FrequencyTable(frequencies=["1", "440", "100000"], first_note=60)
    )
    for n in [60, 62]:
        with pytest.raises(ValueError, match="MTS frequency range"):
            tuning.convert(source, n)
    assert isinstance(source.source, FrequencyTable)
    source.source.frequencies[1] = "1/0"
    with pytest.raises((ArithmeticError, ValueError)):
        tuning.convert(source, 61)


@pytest.mark.parametrize(
    "semitone, fraction, direction, denominator",
    [(0, 0, -1, 10**17), (127, 16382, 1, 10**14)],
)
def test_out_of_range_exact_pitch_cannot_round_onto_a_valid_endpoint(
    semitone: int, fraction: int, direction: int, denominator: int
) -> None:
    edge = Fraction(tuning.Pitch(semitone=semitone, fraction=fraction).frequency_hz)
    scaled = edge * denominator
    numerator = (
        (scaled.numerator - 1) // scaled.denominator
        if direction < 0
        else scaled.numerator // scaled.denominator + 1
    )
    outside = Fraction(numerator, denominator)
    assert (outside - edge) * direction > 0
    assert float(outside) == float(edge)
    source = Tuning(source=FrequencyTable(frequencies=[str(outside)], first_note=0))
    with pytest.raises(ValueError, match="MTS frequency range"):
        tuning.convert(source, 0)


def test_bulk_preserves_omitted_keys_and_missing_source_mappings() -> None:
    source = Tuning(source=FrequencyTable(frequencies=["440"], first_note=69))
    for bank in [None, 3]:
        message = tuning.bulk_dump(
            source,
            notes=[68, 69],
            device_id=1,
            program=2,
            name="test",
            bank=bank,
        )
        assert isinstance(message, tuning.BulkDump) and message.bank == bank
        assert message.table.values[69] == tuning.Pitch(semitone=69, fraction=0)
        assert all(
            isinstance(p, tuning.NoChange)
            for i, p in enumerate(message.table.values)
            if i != 69
        )
        encoded = midi1.encode(message)
        decoded = tuning.decode(messages.SysEx(data=encoded[1:-1]))
        assert decoded is not None and decoded.message == message


@pytest.mark.parametrize(
    "notes, exception",
    [
        ([], ValueError),
        ([69, 69], ValueError),
        (list(range(129)), ValueError),
        ([-1], ValueError),
        ([128], ValueError),
        ([True], TypeError),
        ([69.0], TypeError),
        ((69,), TypeError),
    ],
)
def test_bulk_rejects_invalid_key_selections(
    notes: list[int], exception: type[Exception]
) -> None:
    with pytest.raises(exception):
        tuning.bulk_dump(
            Tuning(source=Computed()), notes=notes, device_id=1, program=0, name="test"
        )


def test_bulk_converts_the_example_and_preserves_finite_source_boundaries() -> None:
    source = Tuning(source=RatioTable(ratios=["1", "3/2", "2"]), root_note=69)
    dump = tuning.bulk_dump(
        source, notes=[68, 71, "Bb4", 69, 72], device_id=0, name="Just three"
    )
    assert dump.program == 0
    assert dump.table.values[69:72] == (
        tuning.Pitch(semitone=69, fraction=0),
        tuning.Pitch(semitone=76, fraction=320),
        tuning.Pitch(semitone=81, fraction=0),
    )
    assert sum(isinstance(p, tuning.NoChange) for p in dump.table.values) == 125


def test_bulk_rejects_invalid_frequencies_and_propagates_evaluation_errors() -> None:
    source = Tuning(source=FrequencyTable(frequencies=["1/10"], first_note=69))
    with pytest.raises(ValueError, match="MTS frequency range"):
        tuning.bulk_dump(source, notes=[69], device_id=1, program=0, name="test")
    assert isinstance(source.source, FrequencyTable)
    source.source.frequencies[0] = "1/0"
    with pytest.raises(ValueError, match="division by zero"):
        tuning.bulk_dump(source, notes=[69], device_id=1, program=0, name="test")


def test_partial_bulk_and_note_changes_preserve_unselected_keys() -> None:
    source = Tuning(source=Computed())
    result = [tuning.convert(source, 69)]
    dump = tuning.bulk_dump(source, notes=[69], device_id=1, program=0, name="partial")
    assert dump.table.values[69] == result[0].pitch
    assert sum(isinstance(p, tuning.NoChange) for p in dump.table.values) == 127
    message = tuning.note_changes(result, device_id=1, program=0, realtime=True)[0]
    assert isinstance(message, tuning.NoteChange)
    assert [p.note for p in message.changes] == [69]
    assert midi1.encode(message) == bytes.fromhex("F0 7F 01 08 02 00 01 45 45 00 00 F7")


def test_full_keyboard_builds_both_bulk_formats_and_bounded_note_batches() -> None:
    source = Tuning(source=Computed())
    result = [tuning.convert(source, n) for n in range(128)]
    for bank in [None, 0]:
        message = tuning.bulk_dump(
            source,
            notes=list(range(128)),
            device_id=127,
            program=127,
            name="equal",
            bank=bank,
        )
        assert len(message.table.values) == 128
        assert not any(isinstance(p, tuning.NoChange) for p in message.table.values)
    for bank, realtime in [(None, True), (0, False), (0, True)]:
        outgoing = tuning.note_changes(
            result, device_id=1, program=0, bank=bank, realtime=realtime
        )
        assert [len(m.changes) for m in outgoing] == [127, 1]
        assert [p.note for m in outgoing for p in m.changes] == list(range(128))
        for message in outgoing:
            encoded = midi1.encode(message)
            decoded = tuning.decode(messages.SysEx(data=encoded[1:-1]))
            assert decoded is not None and decoded.message == message


@pytest.mark.parametrize("bank, realtime", [(None, True), (1, True), (1, False)])
def test_note_changes_accept_explicit_no_change_entries(
    bank: int | None, realtime: bool
) -> None:
    result = [
        tuning.convert(Tuning(source=RatioTable(ratios=["1"])), 69),
        tuning.NoteTuning(note=70, pitch=tuning.NoChange()),
    ]
    outgoing = tuning.note_changes(
        result, device_id=1, program=0, realtime=realtime, bank=bank
    )
    assert len(outgoing) == 1 and outgoing[0].changes == tuple(result)
    assert isinstance(outgoing[0].changes[1].pitch, tuning.NoChange)
    with pytest.raises(ValueError, match="real-time"):
        tuning.note_changes(result, device_id=1, program=0, realtime=False)


@pytest.mark.parametrize(
    "note, exception",
    [(-1, ValueError), (128, ValueError), (True, TypeError), (69.0, TypeError)],
)
def test_conversion_requires_a_midi_note(note: int, exception: type[Exception]) -> None:
    with pytest.raises(exception):
        tuning.convert(Tuning(source=Computed()), note)


def test_message_builders_keep_native_validation_and_require_explicit_settings() -> (
    None
):
    source = Tuning(source=Computed())
    result = [tuning.convert(source, 69)]
    with pytest.raises(TypeError):
        tuning.note_changes(result, device_id=True, program=0, realtime=True)
    with pytest.raises(ValueError):
        tuning.note_changes(result, device_id=1, program=128, realtime=True)
    with pytest.raises(ValueError):
        tuning.bulk_dump(source, notes=[69], device_id=1, program=0, name="x" * 17)


def test_detuning_uses_ufor_and_converted_notes_do_not_change_with_source_edits() -> (
    None
):
    source = Tuning(source=RatioTable(ratios=["1"]), detune_cents=100)
    result = [tuning.convert(source, 69)]
    assert result[0].pitch == tuning.Pitch(semitone=70, fraction=0)
    assert isinstance(source.source, RatioTable)
    source.source.ratios[0] = "2"
    assert result[0].pitch == tuning.Pitch(semitone=70, fraction=0)
    dump = tuning.bulk_dump(source, notes=[69], device_id=1, program=0, name="updated")
    assert dump.table.values[69] == tuning.Pitch(semitone=82, fraction=0)


@pytest.mark.parametrize("detune", [1e308, -1e308])
def test_ufor_numeric_overflow_and_underflow_cannot_generate_mts(detune: float) -> None:
    source = Tuning(source=Computed(), detune_cents=detune)
    with pytest.raises((ArithmeticError, ValueError)):
        tuning.convert(source, 69)


@pytest.mark.parametrize("bank", [None, 3])
def test_bulk_dump_can_be_sent_as_sysex_with_library_broadcast(
    bank: int | None,
) -> None:
    from middy.testing import Output

    dump = tuning.bulk_dump(
        Tuning(source=Computed()),
        notes=list(range(128)),
        device_id=127,
        program=2,
        name="dump",
        bank=bank,
    )
    wire = midi1.encode(dump)
    message = messages.SysEx(data=wire[1:-1])
    output = Output(encoding=midi.Encoding.Midi1Bytes)
    output.send(message)
    assert output.take_packet() == wire
    output.close()

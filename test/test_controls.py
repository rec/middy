"""Compound command vectors and conservative observations of primitive streams."""

import inspect
from collections.abc import Iterator
from pathlib import Path

import pytest

from middy import controls, events, messages, midi1, translation, ump


def test_signed_pitch_bend_round_trips_and_rounds_ties_upward() -> None:
    for value in range(-8192, 8192):
        normalized = controls.normalize_pitch_bend(value=value)
        assert controls.pitch_bend_from_normalized(value=normalized) == value
    assert controls.normalize_pitch_bend(value=-8192) == -1.0
    assert controls.normalize_pitch_bend(value=8191) == 1.0
    assert controls.pitch_bend_from_normalized(value=-0.5 / 8192) == 0
    assert controls.pitch_bend_from_ratio(numerator=-1, denominator=16384) == 0
    assert controls.pitch_bend_from_ratio(numerator=1, denominator=16382) == 1
    with pytest.raises(ValueError):
        controls.normalize_pitch_bend(value=8192)
    with pytest.raises(ValueError):
        controls.pitch_bend_from_normalized(value=float("nan"))
    with pytest.raises(ValueError):
        controls.pitch_bend_from_ratio(numerator=1, denominator=0)


def test_tuning_program_defaults_to_zero_and_accepts_an_explicit_program() -> None:
    assert controls.tuning_program(channel=1) == messages.ParameterSet(
        3, 0, resolution=7, channel=1
    )
    assert controls.tuning_program(channel=1, program=2) == messages.ParameterSet(
        3, 2, resolution=7, channel=1
    )
    with pytest.raises(TypeError):
        controls.tuning_program(channel=1, program=True)


def test_controller_resolution_is_explicit_and_preserved() -> None:
    coarse = messages.ControlChange(1, 90, channel=2)
    fine = messages.ControlChange(1, 90, channel=2, resolution=14)
    native = messages.ControlChange(1, 90, channel=2, version=2)
    assert (coarse.resolution, fine.resolution, native.resolution) == (7, 14, 32)
    assert len({coarse, fine, native}) == 3
    assert fine.replace() == fine
    assert fine.replace(value=16383).resolution == 14
    assert fine.replace(resolution=7) == coarse
    assert messages.ControlChange(7, 1).channel is None
    stamp = events.Timestamp(ticks=3, clock=events.Clock(identity="cc"))
    marked = fine.replace(timestamp=stamp, stream="controller")
    assert marked.replace(value=100).timestamp == stamp
    pair = midi1.expand(marked)
    assert pair == [messages.ControlChange(1, 0, 2), messages.ControlChange(33, 90, 2)]
    assert all(p.timestamp == stamp and p.stream == "controller" for p in pair)
    wire = b"".join(midi1.encode(p) for p in pair)
    assert midi1.Decoder().feed(wire) == pair
    with pytest.raises(ValueError, match="expansion"):
        midi1.encode(fine)
    with pytest.raises((TypeError, ValueError)):
        ump.encode(fine)
    assert ump.decode(ump.encode(native)) == native
    converted = translation.to_midi2(fine, group=1)
    assert converted.messages == [
        messages.ControlChange(
            1,
            translation.scale_up(value=90, source_bits=14, destination_bits=32),
            2,
            version=2,
        )
    ]
    for version, resolution in [(1, 8), (1, 32), (2, 7), (2, 14)]:
        with pytest.raises(ValueError):
            messages.ControlChange(1, 0, version=version, resolution=resolution)  # ty: ignore[invalid-argument-type]
    with pytest.raises(TypeError):
        messages.ControlChange(1, 0, resolution=True)  # ty: ignore[invalid-argument-type]
    with pytest.raises(ValueError):
        fine.replace(value=128, resolution=7)
    with pytest.raises(ValueError):
        fine.replace(controller=32)
    with pytest.raises(ValueError, match="unassigned"):
        midi1.expand(messages.ControlChange(1, 128, resolution=14))


def command_vectors() -> Iterator[tuple[object, bytes]]:
    fixture = (
        Path(__file__).resolve().parents[1] / "crates/middy/tests/fixtures/commands.txt"
    )
    for line in fixture.read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        fields, wire = line.split("|")
        name, *values = fields.split()
        constructor = getattr(messages, name)
        if name == "ControlChange":
            channel, controller, value = (int(v) for v in values)
            yield (
                constructor(controller, value, channel, resolution=14),
                bytes.fromhex(wire),
            )
            continue
        if name == "ParameterStep":
            channel, parameter, direction, family = values
            yield (
                constructor(
                    int(parameter),
                    controls.StepDirection.Increment
                    if direction == "1"
                    else controls.StepDirection.Decrement,
                    int(channel),
                    family=controls.ParameterFamily.Rpn
                    if family == "rpn"
                    else controls.ParameterFamily.Nrpn,
                ),
                bytes.fromhex(wire),
            )
            continue
        channel, parameter, value, resolution, family = values
        yield (
            constructor(
                int(parameter),
                int(value),
                int(resolution),
                int(channel),
                family=controls.ParameterFamily.Rpn
                if family == "rpn"
                else controls.ParameterFamily.Nrpn,
            ),
            bytes.fromhex(wire),
        )


def test_commands_expand_to_shared_independent_wire_vectors() -> None:
    for c, b in command_vectors():
        primitives = midi1.expand(c)  # ty: ignore[invalid-argument-type]
        assert all(type(p) is messages.ControlChange for p in primitives)
        assert b"".join(midi1.encode(p) for p in primitives) == b
        # A compound command must not masquerade as one raw transport packet.
        with pytest.raises(
            ValueError if isinstance(c, messages.ControlChange) else TypeError
        ):
            midi1.encode(c)  # ty: ignore[invalid-argument-type]
    message = messages.ControlChange(7, 1, channel=1)
    assert midi1.expand(message) == [message]


def test_commands_are_frozen_positional_values_with_checked_replacement() -> None:
    for c, _ in command_vectors():
        if isinstance(c, (messages.ParameterStep, messages.ControlChange)):
            continue  # These have keyword-only fields covered separately.
        constructor = getattr(messages, type(c).__name__)
        assert isinstance(c, messages.Message)
        fields = constructor.__annotations__
        assert constructor.__module__ == "middy.messages"
        assert not hasattr(c, "__dict__")
        values = {k: getattr(c, k) for k in fields}
        rendered = ", ".join(f"{k}={v!r}" for k, v in values.items())
        assert repr(c) == f"{constructor.__name__}({rendered})"
        assert c == c.replace()
        assert hash(c) == hash(c.replace())
        with pytest.raises(TypeError):
            c.replace(unknown=1)
        assert (
            constructor(
                *(values[k] for k in constructor.__match_args__), family=c.family
            )
            == c
        )
        for f in fields:
            assert fields[f] == (
                controls.ParameterFamily
                if f == "family"
                else int | None
                if f in {"channel", "group"}
                else int
            )
            assert inspect.signature(constructor).parameters[f].kind == (
                inspect.Parameter.KEYWORD_ONLY
                if f in {"family", "group"}
                else inspect.Parameter.POSITIONAL_OR_KEYWORD
            )
            with pytest.raises(AttributeError):
                setattr(c, f, 1)
            for v in (True, 1.0, "1", None):
                if f in {"channel", "group"} and v is None:
                    continue
                with pytest.raises(TypeError):
                    constructor(**(values | {f: v}))
                with pytest.raises(TypeError):
                    c.replace(**{f: v})
    command = messages.ParameterSet(
        family=controls.ParameterFamily.Nrpn,
        channel=1,
        parameter=1234,
        value=10000,
        resolution=14,
    )
    registered = command.replace(family=controls.ParameterFamily.Rpn)
    assert registered == messages.ParameterSet(1234, 10000, channel=1)
    assert len({command, registered}) == 2
    stamp = events.Timestamp(ticks=3, clock=events.Clock(identity="parameter"))
    marked = command.replace(timestamp=stamp, stream="knob")
    assert marked.replace(family=controls.ParameterFamily.Rpn).timestamp == stamp
    assert marked.replace(value=10).stream == "knob"
    assert all(
        p.timestamp == stamp and p.stream == "knob" for p in midi1.expand(marked)
    )
    boundary = command.replace(parameter=16383)
    with pytest.raises(ValueError):
        boundary.replace(family=controls.ParameterFamily.Rpn)
    assert (
        boundary.replace(parameter=0, family=controls.ParameterFamily.Rpn).parameter
        == 0
    )
    with pytest.raises(TypeError):
        command.replace(family="other")  # ty: ignore[invalid-argument-type]
    assert command.replace(value=10001).value == 10001
    assert command.value == 10000
    with pytest.raises(ValueError):
        command.replace(resolution=7)
    assert command.replace(resolution=7, value=127).value == 127
    match command:
        case messages.ParameterSet(
            1234, 10000, 14, 1, family=controls.ParameterFamily.Nrpn
        ):
            pass
        case _:
            pytest.fail("command pattern did not match")


def test_command_ranges_and_null_parameter_are_explicit() -> None:
    for channel in (0, 17, 10**100):
        with pytest.raises(ValueError):
            messages.ControlChange(
                resolution=14, channel=channel, controller=7, value=0
            )
    for controller in (-1, 32):
        with pytest.raises(ValueError):
            messages.ControlChange(
                resolution=14, channel=1, controller=controller, value=0
            )
    for value in (-1, 16384):
        with pytest.raises(ValueError):
            messages.ControlChange(resolution=14, channel=1, controller=0, value=value)
    for family in (controls.ParameterFamily.Rpn, controls.ParameterFamily.Nrpn):
        for resolution in (0, 8, 13, 15):
            with pytest.raises(ValueError):
                messages.ParameterSet(
                    channel=1,
                    parameter=0,
                    value=0,
                    resolution=resolution,
                    family=family,
                )
        with pytest.raises(ValueError):
            messages.ParameterSet(
                channel=1, parameter=0, value=128, resolution=7, family=family
            )
        assert (
            messages.ParameterSet(
                channel=1, parameter=0, value=0, family=family
            ).resolution
            == 14
        )
    for name in ("ParameterSet", "ParameterStep"):
        fields = {"channel": 1, "parameter": 16383}
        if name == "ParameterSet":
            fields |= {"value": 0, "resolution": 7}
        with pytest.raises(ValueError):
            getattr(messages, name)(**fields)
    assert (
        messages.ParameterSet(
            family=controls.ParameterFamily.Nrpn,
            channel=16,
            parameter=16383,
            value=16383,
            resolution=14,
        ).parameter
        == 16383
    )


def test_fine_control_observations_preserve_wire_order_and_source_ranges() -> None:
    interpreter = controls.ControlInterpreter()

    def cc(channel: int, controller: int, value: int) -> object:
        return interpreter.feed(
            messages.ControlChange(channel=channel, controller=controller, value=value)
        )[0].value

    early = cc(1, 39, 7)
    assert isinstance(early, controls.Diagnostic)
    assert early.kind == controls.DiagnosticKind.MissingCoarse
    coarse = cc(1, 7, 2)
    assert isinstance(coarse, controls.ControlObservation)
    assert (coarse.value, coarse.resolution, coarse.first_index, coarse.last_index) == (
        2,
        7,
        1,
        1,
    )
    cc(2, 7, 9)
    assert interpreter.feed(messages.TimingClock()) == []
    fine = cc(1, 39, 1)
    assert isinstance(fine, controls.ControlObservation)
    assert (
        fine.channel,
        fine.controller,
        fine.value,
        fine.resolution,
        fine.first_index,
        fine.last_index,
    ) == (1, 7, 257, 14, 1, 4)
    repeated = cc(1, 39, 2)
    assert isinstance(repeated, controls.ControlObservation) and repeated.value == 258
    cc(1, 7, 3)
    fresh = cc(1, 39, 4)
    assert isinstance(fresh, controls.ControlObservation)
    assert (fresh.value, fresh.first_index, fresh.last_index) == (388, 6, 7)


@pytest.mark.parametrize(
    ("family", "msb", "lsb", "other_msb", "other_lsb"),
    (
        (controls.ParameterFamily.Nrpn, 99, 98, 101, 100),
        (controls.ParameterFamily.Rpn, 101, 100, 99, 98),
    ),
)
def test_selector_edits_retain_the_other_half_but_not_data(
    family: controls.ParameterFamily, msb: int, lsb: int, other_msb: int, other_lsb: int
) -> None:
    interpreter = controls.ControlInterpreter()

    def cc(controller: int, value: int) -> list[object]:
        return [
            i.value
            for i in interpreter.feed(
                messages.ControlChange(channel=1, controller=controller, value=value)
            )
        ]

    assert cc(msb, 1) == []
    partial = cc(6, 2)[0]
    assert (
        isinstance(partial, controls.Diagnostic)
        and partial.kind == controls.DiagnosticKind.IncompleteSelection
    )
    assert cc(lsb, 2) == []
    coarse = cc(6, 3)[0]
    assert isinstance(coarse, controls.ParameterObservation)
    assert (coarse.family, coarse.parameter, coarse.value, coarse.resolution) == (
        family,
        130,
        3,
        7,
    )
    fine = cc(38, 4)[0]
    assert isinstance(fine, controls.ParameterObservation)
    assert (fine.value, fine.resolution, fine.first_index, fine.last_index) == (
        388,
        14,
        0,
        4,
    )
    assert cc(lsb, 3) == []
    missing = cc(38, 4)[0]
    assert (
        isinstance(missing, controls.Diagnostic)
        and missing.kind == controls.DiagnosticKind.MissingCoarse
    )
    edited = cc(6, 7)[0]
    assert isinstance(edited, controls.ParameterObservation)
    assert (edited.family, edited.parameter, edited.value, edited.resolution) == (
        family,
        131,
        7,
        7,
    )
    assert (edited.first_index, edited.last_index) == (0, 7)
    assert cc(msb, 2) == []
    missing = cc(38, 4)[0]
    assert (
        isinstance(missing, controls.Diagnostic)
        and missing.kind == controls.DiagnosticKind.MissingCoarse
    )
    edited = cc(6, 8)[0]
    assert isinstance(edited, controls.ParameterObservation)
    assert (edited.family, edited.parameter, edited.value) == (family, 259, 8)
    assert (edited.first_index, edited.last_index) == (5, 10)
    invalidated = cc(other_lsb, 2)[0]
    assert (
        isinstance(invalidated, controls.Diagnostic)
        and invalidated.kind == controls.DiagnosticKind.SelectionInvalidated
    )
    partial = cc(38, 3)[0]
    assert (
        isinstance(partial, controls.Diagnostic)
        and partial.kind == controls.DiagnosticKind.IncompleteSelection
    )
    cc(other_msb, 0)
    missing = cc(38, 1)[0]
    assert (
        isinstance(missing, controls.Diagnostic)
        and missing.kind == controls.DiagnosticKind.MissingCoarse
    )


@pytest.mark.parametrize(
    ("family", "msb", "lsb"),
    ((controls.ParameterFamily.Nrpn, 99, 98), (controls.ParameterFamily.Rpn, 101, 100)),
)
def test_repeated_selectors_preserve_data_and_its_source_range(
    family: controls.ParameterFamily, msb: int, lsb: int
) -> None:
    interpreter = controls.ControlInterpreter()
    for controller, value in ((msb, 1), (lsb, 2), (6, 10)):
        interpreter.feed(messages.ControlChange(controller, value, channel=1))
    for controller, value, first_index, last_index in ((msb, 1, 1, 4), (lsb, 2, 2, 6)):
        assert (
            interpreter.feed(messages.ControlChange(controller, value, channel=1)) == []
        )
        observation = interpreter.feed(messages.ControlChange(38, 3, channel=1))[
            0
        ].value
        assert isinstance(observation, controls.ParameterObservation)
        assert (
            observation.family,
            observation.parameter,
            observation.value,
            observation.resolution,
        ) == (family, 130, 1283, 14)
        assert (observation.first_index, observation.last_index) == (
            first_index,
            last_index,
        )
    for value in (3, 2):
        interpreter.feed(messages.ControlChange(lsb, value, channel=1))
    restored = interpreter.feed(messages.ControlChange(38, 3, channel=1))[0].value
    assert isinstance(restored, controls.ParameterObservation)
    assert (restored.parameter, restored.value, restored.first_index) == (130, 1283, 2)


@pytest.mark.parametrize(
    ("family", "msb", "lsb", "other_msb", "other_lsb"),
    (
        (controls.ParameterFamily.Nrpn, 99, 98, 101, 100),
        (controls.ParameterFamily.Rpn, 101, 100, 99, 98),
    ),
)
def test_family_switches_retain_complete_and_partial_selectors(
    family: controls.ParameterFamily, msb: int, lsb: int, other_msb: int, other_lsb: int
) -> None:
    interpreter = controls.ControlInterpreter()

    def cc(controller: int, value: int) -> object:
        result = interpreter.feed(messages.ControlChange(controller, value, channel=1))
        return result[-1].value if result else None

    cc(msb, 1)
    cc(lsb, 2)
    cc(6, 10)
    cc(other_msb, 3)
    partial = cc(6, 20)
    assert isinstance(partial, controls.Diagnostic)
    assert partial.kind == controls.DiagnosticKind.IncompleteSelection
    cc(lsb, 3)
    missing = cc(38, 4)
    assert isinstance(missing, controls.Diagnostic)
    assert missing.kind == controls.DiagnosticKind.MissingCoarse
    restored = cc(6, 30)
    assert isinstance(restored, controls.ParameterObservation)
    assert (restored.family, restored.parameter, restored.value) == (family, 131, 30)
    cc(other_lsb, 4)
    other = cc(6, 40)
    assert isinstance(other, controls.ParameterObservation)
    assert other.family != family and other.parameter == 388 and other.value == 40
    cc(msb, 2)
    restored = cc(6, 50)
    assert isinstance(restored, controls.ParameterObservation)
    assert (restored.family, restored.parameter, restored.value) == (family, 259, 50)
    interpreter.reset()
    for controller in (lsb, other_lsb):
        cc(controller, 5)
        partial = cc(6, 60)
        assert isinstance(partial, controls.Diagnostic)
        assert partial.kind == controls.DiagnosticKind.IncompleteSelection


@pytest.mark.parametrize(
    ("msb", "lsb", "other_msb", "other_lsb"), ((99, 98, 101, 100), (101, 100, 99, 98))
)
def test_parameter_caches_are_independent_across_selections_and_families(
    msb: int, lsb: int, other_msb: int, other_lsb: int
) -> None:
    interpreter = controls.ControlInterpreter()

    def cc(controller: int, value: int) -> object:
        result = interpreter.feed(messages.ControlChange(controller, value, channel=1))
        return result[-1].value if result else None

    for controller, value in (
        (msb, 1),
        (lsb, 2),
        (6, 10),
        (other_msb, 1),
        (other_lsb, 2),
        (6, 20),
    ):
        cc(controller, value)
    for controller, value in ((msb, 1), (lsb, 2), (6, 60)):
        interpreter.feed(messages.ControlChange(controller, value, channel=2))
    cc(lsb, 2)
    restored = cc(38, 3)
    assert isinstance(restored, controls.ParameterObservation)
    assert (
        restored.parameter,
        restored.value,
        restored.resolution,
        restored.first_index,
    ) == (130, 1283, 14, 0)
    for parameter_lsb, coarse in ((3, 11), (4, 12)):
        cc(lsb, parameter_lsb)
        cc(6, coarse)
    cc(lsb, 2)
    restored = cc(38, 4)
    assert isinstance(restored, controls.ParameterObservation)
    assert (restored.parameter, restored.value) == (130, 1284)
    cc(96, 0)
    cc(lsb, 3)
    sibling = cc(38, 5)
    assert isinstance(sibling, controls.ParameterObservation)
    assert (sibling.parameter, sibling.value) == (131, 1413)
    cc(other_lsb, 2)
    other = cc(38, 5)
    assert isinstance(other, controls.ParameterObservation)
    assert (other.parameter, other.value) == (130, 2565)
    assert other.family != restored.family
    cc(lsb, 2)
    missing = cc(38, 6)
    assert isinstance(missing, controls.Diagnostic)
    assert missing.kind == controls.DiagnosticKind.MissingCoarse
    cc(6, 30)
    cc(other_msb, 5)
    missing = cc(38, 6)
    assert isinstance(missing, controls.Diagnostic)
    assert missing.kind == controls.DiagnosticKind.MissingCoarse
    cc(6, 40)
    cc(other_msb, 1)
    other = cc(38, 8)
    assert isinstance(other, controls.ParameterObservation)
    assert (other.parameter, other.value) == (130, 2568)
    cc(msb, 1)
    restored = cc(38, 7)
    assert isinstance(restored, controls.ParameterObservation)
    assert (restored.parameter, restored.value) == (130, 3847)
    cc(121, 0)
    other_channel = interpreter.feed(messages.ControlChange(38, 3, channel=2))[0].value
    assert isinstance(other_channel, controls.ParameterObservation)
    assert (other_channel.channel, other_channel.parameter, other_channel.value) == (
        2,
        130,
        7683,
    )
    interpreter.reset()
    for selector_msb, selector_lsb in ((msb, lsb), (other_msb, other_lsb)):
        cc(selector_msb, 1)
        cc(selector_lsb, 2)
        missing = cc(38, 1)
        assert isinstance(missing, controls.Diagnostic)
        assert missing.kind == controls.DiagnosticKind.MissingCoarse


@pytest.mark.parametrize(
    ("family", "msb", "lsb", "other_family", "other_msb", "other_lsb"),
    (
        (controls.ParameterFamily.Nrpn, 99, 98, controls.ParameterFamily.Rpn, 101, 100),
        (controls.ParameterFamily.Rpn, 101, 100, controls.ParameterFamily.Nrpn, 99, 98),
    ),
)
def test_parameter_state_preserves_partial_knowledge_and_returns_frozen_snapshots(
    family: controls.ParameterFamily,
    msb: int,
    lsb: int,
    other_family: controls.ParameterFamily,
    other_msb: int,
    other_lsb: int,
) -> None:
    interpreter = controls.ControlInterpreter()

    def cc(controller: int, value: int) -> object:
        result = interpreter.feed(messages.ControlChange(controller, value, channel=1))
        return result[-1].value if result else None

    assert interpreter.parameter_state(1, family, 0) is None
    cc(msb, 0)
    cc(lsb, 0)
    missing = cc(38, 7)
    assert isinstance(missing, controls.Diagnostic)
    assert missing.kind == controls.DiagnosticKind.MissingCoarse
    fine_only = interpreter.parameter_state(1, family, 0)
    assert fine_only is not None and (fine_only.coarse, fine_only.fine) == (None, 7)
    coarse = cc(6, 10)
    assert isinstance(coarse, controls.ParameterObservation)
    assert (coarse.resolution, coarse.last_index) == (7, 3)
    coarse_only = interpreter.parameter_state(1, family, 0)
    assert coarse_only is not None and (coarse_only.coarse, coarse_only.fine) == (
        10,
        None,
    )
    assert (fine_only.coarse, fine_only.fine) == (None, 7)
    cc(38, 5)
    complete = interpreter.parameter_state(1, family, 0)
    assert complete is not None and (complete.coarse, complete.fine) == (10, 5)
    with pytest.raises(AttributeError):
        complete.fine = 6  # ty: ignore[invalid-assignment]
    cc(6, 10)
    refreshed = interpreter.parameter_state(1, family, 0)
    assert refreshed is not None and (refreshed.coarse, refreshed.fine) == (10, None)
    assert complete.fine == 5
    cc(38, 5)
    cc(lsb, 1)
    cc(38, 9)
    sibling = interpreter.parameter_state(1, family, 1)
    assert sibling is not None and (sibling.coarse, sibling.fine) == (None, 9)
    for controller, value in (
        (other_msb, 0),
        (other_lsb, 0),
        (6, 20),
        (38, 6),
        (101, 127),
        (100, 127),
    ):
        cc(controller, value)
    assert interpreter.parameter_state(1, family, 0) == complete
    other = interpreter.parameter_state(1, other_family, 0)
    assert other is not None and (other.coarse, other.fine) == (20, 6)
    assert interpreter.parameter_state(1, controls.ParameterFamily.Rpn, 16383) is None
    assert interpreter.parameter_state(2, family, 0) is None
    cc(msb, 0)
    cc(lsb, 0)
    cc(96, 0)
    assert interpreter.parameter_state(1, family, 0) is None
    assert interpreter.parameter_state(1, family, 1) == sibling
    assert interpreter.parameter_state(1, other_family, 0) == other
    cc(121, 0)
    assert interpreter.parameter_state(1, family, 1) is None
    assert interpreter.parameter_state(1, other_family, 0) is None
    cc(msb, 0)
    cc(lsb, 0)
    cc(38, 3)
    interpreter.reset()
    assert interpreter.parameter_state(1, family, 0) is None


def test_parameter_state_lookup_validates_ranges() -> None:
    interpreter = controls.ControlInterpreter()
    family = controls.ParameterFamily.Nrpn
    for channel, parameter in ((0, 0), (17, 0), (-1, 0), (1, -1), (1, 16384)):
        with pytest.raises(ValueError):
            interpreter.parameter_state(channel, family, parameter)
    for value in (True, 1.0, "1"):
        with pytest.raises(TypeError):
            interpreter.parameter_state(value, family, 0)  # ty: ignore[invalid-argument-type]
        with pytest.raises(TypeError):
            interpreter.parameter_state(1, family, value)  # ty: ignore[invalid-argument-type]
    with pytest.raises(TypeError):
        interpreter.parameter_state(1, "nrpn", 0)  # ty: ignore[invalid-argument-type]
    assert interpreter.parameter_state(16, family, 16383) is None


def test_relative_steps_do_not_invent_absolute_values_or_increment_magnitudes() -> None:
    interpreter = controls.ControlInterpreter()
    for controller, value in ((101, 0), (100, 1), (6, 2)):
        interpreter.feed(
            messages.ControlChange(channel=1, controller=controller, value=value)
        )
    for controller, value, direction in (
        (96, 127, controls.StepDirection.Increment),
        (97, 99, controls.StepDirection.Decrement),
    ):
        step = interpreter.feed(
            messages.ControlChange(channel=1, controller=controller, value=value)
        )[0].value
        assert isinstance(step, controls.ParameterStepObservation)
        assert (step.family, step.parameter, step.direction, step.first_index) == (
            controls.ParameterFamily.Rpn,
            1,
            direction,
            0,
        )
        assert not hasattr(step, "value")
    missing = interpreter.feed(
        messages.ControlChange(channel=1, controller=38, value=3)
    )[0].value
    assert (
        isinstance(missing, controls.Diagnostic)
        and missing.kind == controls.DiagnosticKind.MissingCoarse
    )


def test_rpn_null_deselects_nrpn_without_reserving_its_maximum_identifier() -> None:
    interpreter = controls.ControlInterpreter()
    for controller, value in ((101, 0), (100, 0), (6, 5)):
        interpreter.feed(messages.ControlChange(controller, value, channel=1))
    for controller in (99, 98):
        interpreter.feed(
            messages.ControlChange(channel=1, controller=controller, value=127)
        )
    observed = interpreter.feed(
        messages.ControlChange(channel=1, controller=6, value=127)
    )[0].value
    assert isinstance(observed, controls.ParameterObservation)
    assert (observed.family, observed.parameter) == (
        controls.ParameterFamily.Nrpn,
        16383,
    )
    for controller in (101, 100):
        interpreter.feed(
            messages.ControlChange(channel=1, controller=controller, value=127)
        )
    missing = interpreter.feed(
        messages.ControlChange(channel=1, controller=6, value=1)
    )[0].value
    assert (
        isinstance(missing, controls.Diagnostic)
        and missing.kind == controls.DiagnosticKind.MissingSelection
    )

    interpreter.feed(messages.ControlChange(98, 127, channel=1))
    retained = interpreter.feed(messages.ControlChange(38, 1, channel=1))[0].value
    assert isinstance(retained, controls.ParameterObservation)
    assert (retained.parameter, retained.value) == (16383, 16257)
    restored = interpreter.feed(messages.ControlChange(6, 2, channel=1))[0].value
    assert isinstance(restored, controls.ParameterObservation)
    assert (restored.family, restored.parameter) == (
        controls.ParameterFamily.Nrpn,
        16383,
    )
    for controller in (101, 100):
        interpreter.feed(messages.ControlChange(controller, 0, channel=1))
    retained = interpreter.feed(messages.ControlChange(38, 3, channel=1))[0].value
    assert isinstance(retained, controls.ParameterObservation)
    assert (retained.family, retained.parameter, retained.value) == (
        controls.ParameterFamily.Rpn,
        0,
        643,
    )


def test_resets_invalidate_channel_source_and_parameter_state() -> None:
    one = controls.ControlInterpreter()
    two = controls.ControlInterpreter()
    for channel in (1, 2):
        one.feed(messages.ControlChange(channel=channel, controller=7, value=2))
    fine = messages.ControlChange(channel=1, controller=39, value=1)
    assert isinstance(two.feed(fine)[0].value, controls.Diagnostic)
    reset = one.feed(messages.ControlChange(channel=1, controller=121, value=0))[
        0
    ].value
    assert isinstance(reset, controls.Diagnostic) and reset.channel == 1
    assert isinstance(one.feed(fine)[0].value, controls.Diagnostic)
    assert isinstance(
        one.feed(fine.replace(channel=2))[0].value, controls.ControlObservation
    )
    reset = one.feed(messages.SystemReset())[0].value
    assert isinstance(reset, controls.Diagnostic) and reset.channel is None
    assert isinstance(one.feed(fine.replace(channel=2))[0].value, controls.Diagnostic)
    one.feed(messages.ControlChange(channel=1, controller=7, value=2))
    assert one.reset() is None
    assert isinstance(one.feed(fine)[0].value, controls.Diagnostic)
    for command in midi1.expand(
        messages.ParameterSet(
            family=controls.ParameterFamily.Nrpn,
            channel=1,
            parameter=0,
            value=1,
            resolution=14,
        )
    )[:2]:
        one.feed(command)
    one.reset()
    missing = one.feed(messages.ControlChange(channel=1, controller=6, value=1))[
        0
    ].value
    assert (
        isinstance(missing, controls.Diagnostic)
        and missing.kind == controls.DiagnosticKind.MissingSelection
    )


def test_observations_are_frozen_owned_values_and_raw_input_is_unchanged() -> None:
    interpreter = controls.ControlInterpreter()
    raw = messages.ControlChange(channel=1, controller=7, value=2)
    first = interpreter.feed(raw)[0].value
    same = controls.ControlInterpreter().feed(raw)[0].value
    assert isinstance(first, controls.ControlObservation)
    assert first == same and hash(first) == hash(same)
    assert first != object()
    assert (
        repr(first)
        == "ControlObservation(channel=1, controller=7, value=2, resolution=7, "
        "first_index=0, last_index=0)"
    )
    assert raw.value == 2
    with pytest.raises(AttributeError):
        first.value = 3  # ty: ignore[invalid-assignment]
    with pytest.raises(TypeError):
        controls.ControlObservation()
    for value in (
        b"\xb0\x07\x01",
        messages.ControlChange(resolution=14, channel=1, controller=7, value=2),
    ):
        with pytest.raises((TypeError, ValueError)):
            interpreter.feed(value)  # ty: ignore[invalid-argument-type]
    fine = interpreter.feed(messages.ControlChange(channel=1, controller=39, value=1))[
        0
    ].value
    assert isinstance(fine, controls.ControlObservation) and fine.last_index == 1
    for controller in (0, 32):
        assert (
            interpreter.feed(
                messages.ControlChange(channel=1, controller=controller, value=127)
            )
            == []
        )
    assert interpreter.feed(messages.SysEx(data=b"\x7d")) == []


def test_parameter_step_defaults_validation_and_metadata_replacement() -> None:
    from middy import events

    default = messages.ParameterStep(7)
    assert (default.parameter, default.direction, default.channel, default.family) == (
        7,
        controls.StepDirection.Increment,
        None,
        controls.ParameterFamily.Rpn,
    )
    clock = events.Clock(identity="source")
    step = default.replace(
        family=controls.ParameterFamily.Nrpn,
        parameter=16383,
        direction=controls.StepDirection.Decrement,
        channel=2,
        stream="keys",
        timestamp=events.Timestamp(ticks=10, clock=clock),
    )
    assert step == messages.ParameterStep(
        16383, controls.StepDirection.Decrement, 2, family=controls.ParameterFamily.Nrpn
    )
    assert hash(step) == hash(step.replace(timestamp=None, stream=None))
    assert step.replace(channel=3).timestamp == step.timestamp
    assert step.replace(direction=controls.StepDirection.Increment).stream == "keys"
    assert repr(default) == (
        f"ParameterStep(parameter=7, direction={default.direction!r}, channel=None, "
        f"family={default.family!r}, group=None)"
    )
    with pytest.raises(AttributeError):
        step.direction = 1  # ty: ignore[invalid-assignment]
    with pytest.raises(ValueError):
        step.replace(family=controls.ParameterFamily.Rpn)
    for direction in (0, 2, -2, True, 1.0, "1"):
        with pytest.raises(TypeError):
            messages.ParameterStep(7, direction)  # ty: ignore[invalid-argument-type]
    with pytest.raises(TypeError, match="family"):
        messages.ParameterStep(7, family="other")  # ty: ignore[invalid-argument-type]
    with pytest.raises(TypeError):
        messages.ParameterStep(
            7,
            controls.StepDirection.Increment,
            1,
            controls.ParameterFamily.Nrpn,  # ty: ignore[too-many-positional-arguments]
        )

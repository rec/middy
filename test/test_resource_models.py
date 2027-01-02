"""Configuration models preserve identity and never copy resource ownership."""

import copy
import pickle
from collections.abc import Callable

import pytest
from pydantic import ValidationError

from middy import TimedNote, discovery, midi, testing
from middy._resource import ResourceModel


@pytest.mark.parametrize(
    "create",
    [
        midi.Input,
        midi.Output,
        lambda: discovery.Poller(encoding=midi.Encoding.Midi1Bytes),
    ],
)
def test_settings_roundtrip_creates_a_distinct_resource_without_runtime_state(
    create: Callable[[], ResourceModel],
) -> None:
    resource = create()
    settings = resource.model_dump()
    assert not any(k.startswith("_") for k in settings)
    other = type(resource)(**settings)
    assert resource != other
    assert len({resource, other}) == 2
    with pytest.raises(ValidationError, match="frozen"):
        resource.encoding = settings["encoding"]  # ty: ignore[invalid-assignment]
    for operation in (copy.copy, copy.deepcopy, pickle.dumps):
        with pytest.raises(TypeError, match="Resource objects cannot"):
            operation(resource)
    with pytest.raises(TypeError, match="Resource objects cannot"):
        resource.model_copy()


def test_only_output_tempo_can_change() -> None:
    output = midi.Output()
    output.bpm = "120 bpm"
    assert output.model_dump()["bpm"] == "120 bpm"
    with pytest.raises(ValidationError, match="bpm"):
        output.bpm = 0
    with pytest.raises(ValidationError, match="bpm"):
        output.bpm = "120 Hz"
    assert output.bpm == 120
    assert output.model_dump()["bpm"] == "120 bpm"
    output.bpm = None
    assert output.bpm_override is None
    assert output.bpm == 120
    assert output.model_dump()["bpm"] is None
    with pytest.raises(ValidationError, match="frozen"):
        output.bpm_override = 60  # ty: ignore[invalid-assignment]
    with pytest.raises(ValidationError, match="frozen"):
        output.channel = 2  # ty: ignore[invalid-assignment]


def test_output_settings_preserve_exact_beat_periods() -> None:
    output = midi.Output(bpm="7 ms / beat")
    settings = output.model_dump()
    assert settings["bpm"] == "7 ms / beat"
    restored = midi.Output(**settings)
    assert restored.bpm == restored.bpm_override == 60_000 / 7
    with testing.Output(bpm=restored.model_dump()["bpm"]) as sink:
        assert sink.send(TimedNote("1 beat", 60)).rounded_events == 0
        assert sink.clock.now_ns == 7_000_000
    output.bpm = "13 ms / beat"
    assert output.model_dump()["bpm"] == "13 ms / beat"
    output.bpm = 90
    assert output.model_dump()["bpm"] == 90


def test_unit_values_and_iterable_channels_become_validated_fields() -> None:
    source = [1, 3, None]
    resource = midi.Input(
        channel=iter(source), timeout="250 ms", receive_byte_limit="1 KiB"
    )
    source.append(5)
    ports = ["first"]
    output = midi.Output(port=ports)
    ports.append("second")
    assert output.port == ("first",)
    assert resource.channel == (1, 3, None)
    assert resource.timeout == 0.25 and resource.receive_byte_limit == 1024
    assert resource.model_dump()["channel"] == (1, 3, None)
    restored = midi.Input(**resource.model_dump())
    assert restored.channel == (1, 3, None)
    output = midi.Output(bpm=2**53 + 1)
    assert output.bpm == 2**53 + 1


@pytest.mark.parametrize(
    "create,field",
    [
        (lambda: midi.Input(raw="yes"), "raw"),  # ty: ignore[no-matching-overload]
        (lambda: midi.Input(channel=[True]), "channel"),
        (lambda: midi.Input(event_limit="128"), "event_limit"),  # ty: ignore[invalid-argument-type]
        (lambda: midi.Output(channel=True), "channel"),
        (lambda: midi.Output(bpm="120 Hz"), "bpm"),
        (
            lambda: discovery.Poller(
                encoding=midi.Encoding.Midi1Bytes, port_limit=True
            ),
            "port_limit",
        ),
    ],
)
def test_invalid_settings_report_the_field_without_coercing_values(
    create: Callable[[], ResourceModel], field: str
) -> None:
    with pytest.raises(ValidationError) as error:
        create()
    assert error.value.errors()[0]["loc"][0] == field

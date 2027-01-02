import sys
from importlib.metadata import version
from importlib.resources import files
from inspect import signature
from pathlib import Path
from subprocess import run

import pytest

from middy import archive, midi, midi1, testing


def test_free_threaded_build_is_rejected_before_runtime_initialization() -> None:
    fixture = Path(__file__).parent / "native" / "middy_import.py"
    run([sys.executable, str(fixture)], check=True, timeout=10)


def test_extension_version_matches_distribution() -> None:
    assert midi.__version__ == version("middy")


def test_playback_and_decoder_defaults_match_public_limits() -> None:
    for output_type in (midi.PlaybackOutput, midi.Output, testing.Output):
        parameters = signature(output_type).parameters
        assert (
            parameters["sequence_event_limit"].default
            == midi.DEFAULT_SEQUENCE_EVENT_LIMIT
        )
        assert (
            parameters["sequence_byte_limit"].default
            == midi.DEFAULT_SEQUENCE_BYTE_LIMIT
        )
    assert midi1.Decoder().sysex_limit == midi1.Decoder.DEFAULT_SYSEX_LIMIT
    recorder = signature(midi.Input.start_recording).parameters
    assert recorder["descriptor_limit"].default == archive.DEFAULT_DESCRIPTOR_LIMIT


def test_installed_package_includes_typing() -> None:
    package = files("middy")
    assert package.joinpath("py.typed").is_file()
    assert package.joinpath("midi.pyi").is_file()


@pytest.mark.parametrize(
    "error", [midi.InitError, midi.PortInfoError, midi.ConnectError, midi.SendError]
)
def test_native_errors_have_a_common_base(error: type[midi.MidiError]) -> None:
    instance = error("native failure")
    assert isinstance(instance, midi.MidiError)
    assert str(instance) == "native failure"
    assert error.__module__ == "middy.midi"


@pytest.mark.parametrize(
    "error, base",
    [
        (midi.StateError, RuntimeError),
        (midi.CallbackThreadError, RuntimeError),
        (midi.NativePanicError, RuntimeError),
        (midi.ResourceError, RuntimeError),
        (midi.WorkerError, RuntimeError),
        (midi.WorkerTimeoutError, TimeoutError),
    ],
)
def test_binding_error_categories_keep_their_builtin_bases(
    error: type[Exception], base: type[Exception]
) -> None:
    instance = error("failure detail")
    assert isinstance(instance, base)
    assert isinstance(instance, midi.MidiError)
    assert str(instance) == "failure detail"
    assert error.__module__ == "middy.midi"


@pytest.mark.parametrize(
    "handle",
    [
        midi.Port,
    ],
)
def test_resource_handles_cannot_be_constructed_directly(handle: type[object]) -> None:
    with pytest.raises(TypeError):
        handle()


@pytest.mark.parametrize("client", [midi.Input, midi.Output])
def test_client_rejects_positional_arguments_before_native_initialization(
    client: type[midi.Input] | type[midi.Output],
) -> None:
    with pytest.raises(TypeError):
        client(37)  # ty: ignore[too-many-positional-arguments, no-matching-overload]


@pytest.mark.parametrize("client_type", [midi.Input, midi.Output])
@pytest.mark.parametrize("run_in_subprocess", [False, True])
def test_client_initialization_is_deferred_until_discovery(
    monkeypatch: pytest.MonkeyPatch,
    client_type: type[midi.Input] | type[midi.Output],
    run_in_subprocess: bool,
) -> None:
    def fail_initialization(*args: object, **kwargs: object) -> None:
        raise midi.InitError("initialization attempted")

    from middy import _native

    monkeypatch.setattr(_native, client_type.__name__, fail_initialization)
    unopened = client_type(subprocess=run_in_subprocess)
    if isinstance(unopened, midi.Input):
        assert unopened.failure is None
    else:
        assert unopened.worker_failure is None
    unopened.close()
    assert unopened.closed
    with pytest.raises(midi.StateError):
        unopened.ports()
    client = client_type(subprocess=run_in_subprocess)
    with pytest.raises(midi.InitError, match="initialization attempted"):
        client.ports()


def test_root_exports_public_modules_curated_classes_functions_and_bpm() -> None:
    from importlib import import_module
    from pkgutil import iter_modules
    from types import ModuleType

    import middy as md

    modules = {m.name for m in iter_modules(md.__path__) if not m.name.startswith("_")}
    exported_modules = {n for n in md.__all__ if isinstance(getattr(md, n), ModuleType)}
    assert exported_modules == modules
    assert md.__all__ == sorted(set(md.__all__))
    assert {n for n in vars(md) if not n.startswith("_")} == set(md.__all__)
    assert md.bpm is None
    for n in set(md.__all__) - modules - {"bpm"}:
        value = getattr(md, n)
        assert isinstance(value, type) or n in {
            "write",
        }
        assert getattr(import_module(value.__module__), value.__name__) is value
    assert md.Input is md.midi.Input
    assert md.Output is md.midi.Output
    assert md.TimedNote is md.messages.TimedNote
    assert md.Reader is md.files.Reader
    assert md.Writer is md.files.Writer
    assert md.write is md.files.write
    assert not hasattr(md, "dump")
    assert callable(md.sysex.dump)
    assert not hasattr(md, "Route") and not hasattr(md, "Tuning")
    assert md.ParameterStep is md.messages.ParameterStep
    assert not hasattr(md, "decode") and not hasattr(md, "run")
    assert not hasattr(md, "Tracker") and not hasattr(md, "Session")

"""Shared Rust IPC exercised with a device-free worker and parent callbacks."""

from __future__ import annotations

import gc
import inspect
import os
import subprocess
import sys
import warnings
import weakref
from collections import Counter
from collections.abc import AsyncIterator, Callable, Iterable, Iterator
from contextlib import ExitStack
from functools import partial
from pathlib import Path
from queue import Empty, Full, Queue
from threading import Event, Thread
from time import monotonic, sleep
from typing import Protocol, cast
from unittest.mock import patch

import pytest

from middy import (
    _clients,
    _native,
    controls,
    events,
    messages,
    midi,
    mpe,
    routing,
    testing,
)
from middy._native import CallbackBridge
from middy._transport import ReceiveQueue
from middy.events import Clock, ReceivedPacket


@pytest.fixture(scope="session")
def worker_binary(tmp_path_factory: pytest.TempPathFactory) -> Path:
    project = Path(__file__).resolve().parents[1]
    path = tmp_path_factory.mktemp("rust-worker") / (
        "worker.exe" if sys.platform == "win32" else "worker"
    )
    subprocess.run(
        [
            "rustc",
            "--edition=2021",
            "-O",
            str(project / "crates/middy/tests/support/subprocess_worker.rs"),
            "-o",
            str(path),
        ],
        check=True,
    )
    return path


@pytest.fixture(autouse=True)
def workers(monkeypatch: pytest.MonkeyPatch, worker_binary: Path) -> Iterator[None]:
    monkeypatch.setattr(
        midi,
        "Input",
        partial(
            midi.Input, subprocess_worker="rust", subprocess_executable=worker_binary
        ),
    )
    monkeypatch.setattr(
        midi,
        "Output",
        partial(
            midi.Output, subprocess_worker="rust", subprocess_executable=worker_binary
        ),
    )
    yield None
    gc.collect()


def test_defaults_select_in_process_transport_and_five_second_deadlines() -> None:
    for c in (midi.Input, midi.Output):
        parameters = inspect.signature(c).parameters
        assert parameters["subprocess"].default is False
        assert "isolated" not in parameters
        assert parameters["timeout"].default == 5.0
    assert (
        inspect.signature(midi.Input).parameters["receive_byte_limit"].default
        == 8388608
    )
    assert inspect.signature(midi.Input).parameters["packet_limit"].default == 128
    assert inspect.signature(midi.Input).parameters["event_limit"].default == 128
    output_parameters = inspect.signature(midi.Output).parameters
    assert output_parameters["recover"].default is True
    assert output_parameters["reconnect_window"].default == 0.5


def test_receive_budget_recovers_after_dequeue_and_rejects_oversized_messages() -> None:
    messages = ReceiveQueue(8, size_of=lambda v: len(v[-1]))
    messages.put_nowait((0, b"12345"))
    with pytest.raises(Full):
        messages.put_nowait((1, b"1234"))
    assert messages.get_nowait() == (0, b"12345")
    with pytest.raises(Full):
        messages.put_nowait((2, b"123456789"))
    messages.put_nowait((3, b"12345678"))
    assert messages.get_nowait() == (3, b"12345678")


@pytest.mark.parametrize("limit", [0, -1, True, 1.0])
def test_invalid_receive_limits_are_rejected_before_startup(limit: object) -> None:
    with pytest.raises((TypeError, ValueError)):
        input_client("test", receive_byte_limit=limit)


@pytest.mark.parametrize("run_in_subprocess", [True, False])
@pytest.mark.parametrize("form", ["bytearray", "view", "strided_view"])
def test_send_snapshots_mutable_and_strided_buffers(
    run_in_subprocess: bool, form: str, workers: None
) -> None:
    expected = b"\xf0}\x00\xff\xf7"
    buffer = bytearray(
        expected if form != "strided_view" else b"\xf0a}b\x00c\xffd\xf7e"
    )
    message = (
        buffer
        if form == "bytearray"
        else memoryview(buffer)
        if form == "view"
        else memoryview(buffer)[::2]
    )

    class LocalConnection:
        worker_failure = None
        clock = Clock(identity="test")
        dropped_packets = 0
        last_packet_time = None
        closed = False

        def send(self, message: bytes) -> None:
            buffer[:] = b"x" * len(buffer)
            assert isinstance(message, bytes)
            assert message == expected

        def close(self) -> None:
            pass

    class LocalClient:
        worker_failure = None

        def __init__(self, **settings: object) -> None:
            pass

        def ports(self) -> list[object]:
            return [local_port()]

        def connect(self, port: object) -> LocalConnection:
            return LocalConnection()

    with patch("middy._native.Output", LocalClient):
        output = output_client("check_bytes", subprocess=run_in_subprocess)
        connection = output.connect(output.ports()[0])
        connection.send(message)
        connection.close()


@pytest.mark.parametrize("form", ["function", "partial", "object", "uninspectable"])
def test_input_callback_can_receive_during_open_without_being_pickled(
    form: str, workers: None
) -> None:
    messages: Queue[tuple[int, bytes]] = Queue()

    def receive(packet: ReceivedPacket) -> None:
        timestamp = packet.timestamp_ns
        assert timestamp is not None
        message = packet.packet
        assert isinstance(message, bytes)
        messages.put((timestamp, message))

    class Receiver:
        __call__ = staticmethod(receive)

    class UninspectableReceiver(Receiver):
        @property
        def __signature__(self) -> inspect.Signature:
            raise ValueError("No signature available")

    callback = {
        "function": receive,
        "partial": partial(receive),
        "object": Receiver(),
        "uninspectable": UninspectableReceiver(),
    }[form]
    source = input_client("early")
    with source.connect(source.ports()[0], callback) as connection:
        assert messages.get(timeout=3) == (17, b"\x90<\x7f")
        assert connection.dropped_packets == 0
        assert connection.last_packet_time is not None


@pytest.mark.parametrize("delivered", [True, False])
def test_last_packet_time_precedes_subprocess_delivery_and_survives_close(
    delivered: bool, monkeypatch: pytest.MonkeyPatch
) -> None:
    delivery_started: Queue[float] = Queue()
    release = Event()
    deliver = _clients._InputState._deliver

    def hold_delivery(
        state: _clients._InputState[events.InputItem],
        packet: events.InputItem | ReceivedPacket,
    ) -> None:
        delivery_started.put(monotonic())
        assert release.wait(5)
        deliver(state, packet)

    monkeypatch.setattr(_clients._InputState, "_deliver", hold_delivery)
    source = input_client("early_absent" if delivered else "quiet")
    assert source.last_packet_time is None
    port = source.ports()[0]
    start = monotonic()
    try:
        source.connect(port)
        if delivered:
            delivery_time = delivery_started.get(timeout=3)
            assert (arrival := source.last_packet_time) is not None
            assert start <= arrival <= delivery_time
        else:
            arrival = None
            assert source.last_packet_time is None
    finally:
        release.set()
        source.close()
    assert source.last_packet_time == arrival
    assert source.failure is None


@pytest.mark.parametrize("run_in_subprocess", [True, False])
def test_incompatible_callback_signatures_do_not_consume_the_client(
    run_in_subprocess: bool, workers: None
) -> None:

    def one_argument(timestamp: int, message: bytes) -> None:
        pass

    def extra_argument(timestamp: int, message: bytes, required: int) -> None:
        pass

    def keyword_only(*, timestamp: int, message: bytes) -> None:
        pass

    class LocalClient:
        worker_failure = None

        def __init__(self, **settings: object) -> None:
            pass

        def ports(self) -> list[object]:
            return [local_port()]

    with patch("middy._native.Input", LocalClient):
        source = input_client("early", subprocess=run_in_subprocess)
        for c in (one_argument, extra_argument, keyword_only):
            with pytest.raises(TypeError, match="one positional input item"):
                source.connect(source.ports()[0], c)  # ty: ignore[invalid-argument-type]
            with pytest.raises(TypeError, match="one positional input item"):
                source.create_virtual("test", c)  # ty: ignore[invalid-argument-type]
            assert source.ports()


@pytest.mark.parametrize("run_in_subprocess", [True, False])
@pytest.mark.parametrize("operation", ["connect", "create_virtual"])
@pytest.mark.parametrize("kind", ["coroutine", "generator", "async_generator"])
def test_deferred_callbacks_are_rejected_without_consuming_the_client(
    run_in_subprocess: bool, operation: str, kind: str, workers: None
) -> None:

    async def coroutine(packet: ReceivedPacket) -> None:
        pass

    def generator(packet: ReceivedPacket) -> Iterator[None]:
        yield None

    async def async_generator(packet: ReceivedPacket) -> AsyncIterator[None]:
        yield None

    callback: Callable[[ReceivedPacket], object] = {
        "coroutine": coroutine,
        "generator": generator,
        "async_generator": async_generator,
    }[kind]

    class Receiver:
        __call__ = staticmethod(callback)

    class LocalClient:
        worker_failure = None

        def __init__(self, **settings: object) -> None:
            pass

        def ports(self) -> list[object]:
            return [local_port()]

    with patch("middy._native.Input", LocalClient):
        source = input_client("early", subprocess=run_in_subprocess)
        for c in (callback, partial(callback), Receiver(), partial(Receiver())):
            with pytest.raises(TypeError, match="synchronous and not a generator"):
                if operation == "connect":
                    source.connect(source.ports()[0], c)
                else:
                    source.create_virtual("test", c)
            assert source.ports()


def test_explicit_close_waits_for_parent_callback_without_cancelling_it(
    workers: None,
) -> None:
    started = Event()
    release = Event()
    closing = Event()
    finished: Queue[object] = Queue()

    def receive(packet: ReceivedPacket) -> None:
        started.set()
        assert release.wait(3)

    source = input_client("early", timeout=1)
    connection = source.connect(source.ports()[0], receive)
    assert started.wait(3)

    def close() -> None:
        closing.set()
        connection.close()
        finished.put(None)

    thread = Thread(target=close)
    thread.start()
    assert closing.wait(3)
    try:
        sleep(0.15)
        assert finished.empty()
    finally:
        release.set()
        thread.join(timeout=3)
    assert finished.get(timeout=3) is None
    assert connection.closed


@pytest.mark.parametrize("run_in_subprocess", [False, True])
@pytest.mark.parametrize(
    "kind", ["coroutine", "generator", "async_generator", "awaitable"]
)
def test_deferred_results_stop_delivery_without_execution(
    run_in_subprocess: bool, kind: str, workers: None
) -> None:
    executed = Event()
    delivered = Event()
    reported = Event()
    errors: list[BaseException] = []
    returned: list[object] = []
    messages: list[bytes] = []

    async def coroutine() -> None:
        executed.set()

    def generator() -> Iterator[None]:
        executed.set()
        yield None

    async def async_generator() -> AsyncIterator[None]:
        executed.set()
        yield None

    class Awaitable:
        def __await__(self) -> Iterator[None]:
            executed.set()
            yield None

    factories: dict[str, Callable[[], object]] = {
        "coroutine": coroutine,
        "generator": generator,
        "async_generator": async_generator,
        "awaitable": Awaitable,
    }

    def receive(packet: ReceivedPacket) -> object:
        message = packet.packet
        assert isinstance(message, bytes)
        messages.append(message)
        if len(messages) == 1:
            result = factories[kind]()
            returned.append(result)
            return result
        delivered.set()
        return 37

    def error_hook(event: UnraisableEvent) -> None:
        assert event.object is receive
        error = event.exc_value
        assert isinstance(error, TypeError)
        errors.append(error)
        reported.set()

    class LocalConnection:
        worker_failure = None
        clock = Clock(identity="test")
        dropped_packets = 0
        last_packet_time = None
        closed = False

        def __init__(self, bridge: CallbackBridge) -> None:
            self.bridge = bridge

        def close(self) -> None:
            self.bridge.retire()
            self.bridge.drain()

    class LocalClient:
        worker_failure = None

        def __init__(self, **settings: object) -> None:
            pass

        def ports(self) -> list[midi.Port]:
            return [local_port()]

        def connect(
            self,
            port: midi.Port,
            callback: Callable[[ReceivedPacket], object],
            clock_identity: str,
        ) -> LocalConnection:
            bridge = CallbackBridge(callback)
            bridge.deliver(packet_value(17, b"\x90<\x7f"))
            bridge.deliver(packet_value(18, b"\xf8"))
            return LocalConnection(bridge)

    with (
        patch("middy._native.Input", LocalClient),
        patch("sys.unraisablehook", error_hook),
        warnings.catch_warnings(record=True) as warning_records,
    ):
        warnings.simplefilter("always")
        source = input_client("twice", subprocess=run_in_subprocess)
        connection = source.connect(source.ports()[0], receive)
        assert reported.wait(3)
        assert not delivered.is_set()
        assert connection.closed
        assert connection.failure is errors[0]
        connection.close()
        assert messages == [b"\x90<\x7f"]
        assert len(errors) == 1 and "deferred work" in str(errors[0])
        assert not executed.is_set()
        if inspect.iscoroutine(returned[0]):
            assert inspect.getcoroutinestate(returned[0]) == inspect.CORO_CLOSED
        returned.clear()
        gc.collect()
        assert not warning_records


def test_reporting_a_suspended_coroutine_does_not_cancel_it() -> None:

    class Pause:
        def __await__(self) -> Iterator[None]:
            yield None

    async def coroutine() -> None:
        await Pause()

    result = coroutine()
    result.send(None)
    errors: list[BaseException] = []

    def receive(packet: ReceivedPacket) -> object:
        return result

    def error_hook(event: UnraisableEvent) -> None:
        assert event.object is receive
        error = event.exc_value
        assert isinstance(error, TypeError)
        errors.append(error)

    bridge = CallbackBridge(receive)
    try:
        with patch("sys.unraisablehook", error_hook):
            bridge.deliver(packet_value(1, b"\xf8"))
        assert len(errors) == 1
        assert inspect.getcoroutinestate(result) == inspect.CORO_SUSPENDED
    finally:
        result.close()
        bridge.retire()
        bridge.drain()


def test_connection_is_the_resource_and_close_is_terminal(
    workers: None,
) -> None:
    output = output_client("output")
    connection = output.connect(output.ports()[0])
    assert connection is output
    del connection
    assert not output.closed
    output.close()
    assert output.closed
    with pytest.raises(midi.StateError):
        output.ports()


@pytest.mark.parametrize("timeout", [0, -1, float("nan"), float("inf")])
def test_invalid_deadlines_are_rejected_before_starting_a_worker(
    timeout: float,
) -> None:
    with pytest.raises(ValueError, match="timeout"):
        output_client("invalid", timeout=timeout)


def input_client(mode: str, **settings: object) -> midi.Input[events.ReceivedPacket]:
    """Discover while the child fixture's selected mode is in the environment."""
    with patch.dict(os.environ, {"MIDDY_TEST_MODE": mode}):
        client = cast("Callable[..., midi.Input[events.ReceivedPacket]]", midi.Input)(
            **(
                {
                    "raw": True,
                    "subprocess": True,
                    "backend": midi.Backend.CoreMidiUmp
                    if settings.get("encoding") == midi.Encoding.Ump
                    else midi.Backend.CoreMidi,
                }
                | settings
            )
        )
        client.ports()
        return client


def output_client(mode: str, **settings: object) -> midi.Output:
    """Discover while the child fixture's selected mode is in the environment."""
    with patch.dict(os.environ, {"MIDDY_TEST_MODE": mode}):
        client = cast(Callable[..., midi.Output], midi.Output)(
            **(
                {
                    "subprocess": True,
                    "backend": midi.Backend.CoreMidiUmp
                    if settings.get("encoding") == midi.Encoding.Ump
                    else midi.Backend.CoreMidi,
                }
                | settings
            )
        )
        client.ports()
        return client


def playback_cause[Error: Exception](
    error: events.PlaybackError, expected_type: type[Error]
) -> Error:
    assert error.report.sent_events == 0
    cause = error.__cause__
    assert isinstance(cause, expected_type)
    return cause


def local_port() -> midi.Port:
    return midi.Port._from_wire("local", 1, 0, "local", midi.Backend.CoreMidi, 0, True)


def packet_value(timestamp: int, payload: bytes) -> ReceivedPacket:
    return ReceivedPacket(
        timestamp_ns=timestamp,
        clock=Clock(
            identity="local",
            backend=midi.Backend.CoreMidi,
            mode=midi.TimestampMode.Absolute,
        ),
        packet=payload,
    )


def test_isolated_snapshots_disambiguate_duplicate_ids_and_do_not_rediscover_on_connect(
    workers: None,
) -> None:
    output = output_client("ambiguous")
    first, second = output.ports()
    assert first.backend_id == second.backend_id == 0
    assert first != second
    assert first.name == "output port"
    with output.connect(second) as connection:
        connection.send(b"\xf8")
    with pytest.raises(midi.StateError, match="closed"):
        output.connect(first)


@pytest.mark.parametrize(
    "timestamps", [midi.TimestampMode.Absolute, midi.TimestampMode.Off]
)
def test_isolated_ump_preserves_words_clock_identity_and_disabled_time(
    timestamps: midi.TimestampMode, workers: None
) -> None:
    packets: Queue[ReceivedPacket] = Queue()
    source = input_client("early", encoding=midi.Encoding.Ump, timestamps=timestamps)
    connection = source.connect(source.ports()[0], packets.put_nowait)
    packet = packets.get(timeout=3)
    assert isinstance(packet.packet, midi.UmpWords)
    assert packet.packet.words == (0x40903C00, 0xC0000000)
    assert packet.timestamp_ns == (
        17 if timestamps == midi.TimestampMode.Absolute else None
    )
    assert packet.clock == connection.clock
    assert packet.clock.backend == midi.Backend.CoreMidiUmp
    old_clock = connection.clock
    connection.close()
    source = input_client("early", encoding=midi.Encoding.Ump, timestamps=timestamps)
    connection = source.connect(source.ports()[0], packets.put_nowait)
    assert connection.clock != old_clock
    connection.close()


class UnraisableEvent(Protocol):
    object: object
    exc_value: BaseException | None


def test_independent_children_have_distinct_clock_identities(
    workers: None,
) -> None:
    first = input_client("early")
    second = input_client("early")
    with (
        first.connect(first.ports()[0], lambda packet: None) as one,
        second.connect(second.ports()[0], lambda packet: None) as two,
    ):
        assert one.clock != two.clock
        assert one.clock.identity != two.clock.identity


def test_packet_limit_reports_loss_without_ending_callback_input(
    workers: None,
) -> None:
    received = Event()
    release = Event()
    observed: list[events.ReceivedPacket | events.StreamDiagnostic] = []

    def callback(item: events.ReceivedPacket | events.StreamDiagnostic) -> None:
        observed.append(item)
        if len(observed) == 1:
            received.set()
            assert release.wait(5)

    source = input_client("burst", packet_limit=1)
    try:
        source.connect(source.ports()[0], callback)
        assert received.wait(3)
        assert source.dropped_packets == 2048
        assert source.failure is None and not source.closed
    finally:
        release.set()
        source.close()
    assert isinstance(observed[0], events.ReceivedPacket)
    assert isinstance(observed[1], events.StreamDiagnostic)
    assert observed[1].lost == 2048


def test_native_drop_count_arrives_with_packets_without_an_extra_request(
    workers: None,
) -> None:
    received = Event()
    source = input_client("native_drop")
    connection = source.connect(source.ports()[0], lambda packet: received.set())
    assert received.wait(3)
    assert connection.dropped_packets == 7
    connection.close()
    assert connection.dropped_packets == 7


def test_native_drop_count_arrives_while_input_stays_silent(
    workers: None,
) -> None:
    received = Event()
    source = input_client("native_drop_idle")
    connection = source.connect(source.ports()[0], lambda packet: received.set())
    deadline = monotonic() + 3
    while connection.dropped_packets != 7 and monotonic() < deadline:
        sleep(0.01)
    assert connection.dropped_packets == 7
    assert not received.is_set()
    # An idle status must not enter the command-reply queue or poison the worker.
    assert source.failure is None
    connection.close()
    assert connection.dropped_packets == 7


@pytest.mark.parametrize("accepted", range(6))
def test_compound_failure_preserves_progress_through_the_worker_pipe(
    accepted: int, workers: None
) -> None:
    source = output_client(f"partial_command_{accepted}")
    connection = source.connect(source.ports()[0])
    command = messages.ParameterSet(
        family=controls.ParameterFamily.Nrpn,
        channel=1,
        parameter=1234,
        value=10000,
        resolution=14,
    )
    with pytest.raises(events.PlaybackError, match="device disconnected") as error:
        connection.send(command)
    cause = playback_cause(error.value, midi.CompoundSendError)
    assert isinstance(cause, midi.SendError)
    assert cause.completed_messages == accepted
    assert cause.total_messages == 6
    assert connection.closed
    failure = source.worker_failure
    assert isinstance(failure, midi.CompoundSendError)
    assert (failure.completed_messages, failure.total_messages) == (accepted, 6)
    assert failure.__traceback__ is None


@pytest.mark.parametrize("mode", ["hang_send", "crash_send"])
def test_compound_worker_loss_reports_unknown_progress(
    mode: str, workers: None
) -> None:
    source = output_client(mode, timeout=1)
    connection = source.connect(source.ports()[0])
    with pytest.raises(events.PlaybackError) as error:
        connection.send(
            messages.ControlChange(resolution=14, channel=1, controller=7, value=10000)
        )
    cause = playback_cause(error.value, midi.CompoundSendError)
    assert cause.completed_messages is None
    assert cause.total_messages == 2
    assert connection.closed


def test_compound_wire_roundtrip_and_validation_precede_worker_operations(
    workers: None,
) -> None:
    source = output_client("check_command")
    connection = source.connect(source.ports()[0])
    with pytest.raises(events.PlaybackError) as error:
        connection.send(object())  # ty: ignore[invalid-argument-type]
    playback_cause(error.value, TypeError)
    connection.send(
        messages.ParameterSet(
            family=controls.ParameterFamily.Nrpn,
            channel=1,
            parameter=1234,
            value=10000,
            resolution=14,
        )
    )
    connection.close()
    assert source.worker_failure is None
    ump = output_client("healthy", encoding=midi.Encoding.Ump)
    with ump.connect(ump.ports()[0]) as connection:
        with pytest.raises(events.PlaybackError, match="group") as error:
            connection.send(
                messages.ControlChange(
                    resolution=14, channel=1, controller=7, value=10000
                )
            )
        playback_cause(error.value, ValueError)
        assert not connection.closed


@pytest.mark.parametrize("mode", ["check_bank", "check_mpe", "partial_command_2"])
def test_profile_commands_preserve_types_bytes_and_progress_across_the_worker_pipe(
    mode: str, workers: None
) -> None:
    source = output_client(mode)
    connection = source.connect(source.ports()[0])
    command = (
        mpe.ZoneConfiguration(manager_channel=16, members=15)
        if mode == "check_mpe"
        else messages.ProgramChange(channel=16, bank_msb=121, bank_lsb=3, program=128)
    )
    if mode == "partial_command_2":
        with pytest.raises(events.PlaybackError) as error:
            connection.send(command)
        cause = playback_cause(error.value, midi.CompoundSendError)
        assert (cause.completed_messages, cause.total_messages) == (2, 3)
        assert connection.closed
    else:
        connection.send(command)
        assert not connection.closed
        connection.close()


@pytest.mark.parametrize("raw", [False, True])
@pytest.mark.parametrize("callback", [False, True])
def test_default_input_tracks_hotplug_duplicate_names_and_new_connection_identity(
    workers: None,
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    raw: bool,
    callback: bool,
) -> None:
    from middy import files

    topology = tmp_path / "ports"
    topology.write_text("")
    monkeypatch.setenv("MIDDY_TEST_MODE", "hotplug")
    monkeypatch.setenv("MIDDY_TEST_PORTS", str(topology))
    incoming: Queue[object] = Queue()
    source = midi.Input(raw=raw, subprocess=True)
    if callback:
        source.open(callback=incoming.put)

    def receive() -> object:
        return incoming.get(timeout=3) if callback else source.receive(timeout=3)

    with source:
        assert incoming.empty()
        if not callback:
            assert source.receive(timeout=0) is None
        recorder = None if raw else source.start_recording()
        write_ports(topology, "Keyboard\nKeyboard B\n")
        first = receive()
        second = receive()
        assert isinstance(first, (messages.Message, events.ReceivedPacket))
        assert isinstance(second, type(first))
        if isinstance(first, messages.Message):
            assert isinstance(second, messages.Message)
            assert first.port is not None and second.port is not None
            assert {first.port.name, second.port.name} == {"Keyboard", "Keyboard B"}
            assert first.port.backend_id == second.port.backend_id == 0
            assert first.port.identity != second.port.identity
            assert first.stream != second.stream
        else:
            assert isinstance(second, events.ReceivedPacket)
            assert first.clock != second.clock
        write_ports(topology, "")
        assert isinstance(receive(), events.StreamDiagnostic)
        assert isinstance(receive(), events.StreamDiagnostic)
        write_ports(topology, "Keyboard\n")
        reconnected = receive()
        if isinstance(first, messages.Message):
            assert isinstance(reconnected, messages.Message)
            assert isinstance(second, messages.Message)
            assert reconnected.port is not None and first.port is not None
            assert reconnected.port.identity != first.port.identity
            source.stop_recording()
            assert recorder is not None and recorder.records is not None
            path = tmp_path / "ports.middy"
            files.write(recorder.records, path)
            with files.Reader(path) as reader:
                saved = [r for r in reader if isinstance(r, messages.Message)]
            assert [r.port for r in saved] == [
                first.port,
                second.port,
                reconnected.port,
            ]
        else:
            assert isinstance(reconnected, events.ReceivedPacket)
            assert reconnected.clock != first.clock
    assert source.closed


@pytest.fixture
def output_topology(
    workers: None, monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> tuple[Path, Path]:
    topology = tmp_path / "output-ports"
    log = tmp_path / "output-log"
    topology.write_text("Synth A\nSynth B\nOther\n", newline="\n")
    log.write_text("")
    log.with_suffix(".scans").write_text("")
    monkeypatch.setenv("MIDDY_TEST_MODE", "broadcast")
    monkeypatch.setenv("MIDDY_TEST_PORTS", str(topology))
    monkeypatch.setenv("MIDDY_TEST_OUTPUT_LOG", str(log))
    monkeypatch.setenv("MIDDY_TEST_SCAN_LOG", str(log.with_suffix(".scans")))
    return topology, log


def write_ports(topology: Path, names: str) -> None:
    pending = topology.with_suffix(".pending")
    pending.write_text(names, newline="\n")
    pending.replace(topology)


def change_outputs(topology: Path, log: Path, names: str) -> None:
    write_ports(topology, names)
    expected = names.replace("\n", "|")
    deadline = monotonic() + 3
    while (
        sum(
            s.split("\t")[2] == expected
            for s in log.with_suffix(".scans").read_text().splitlines()
        )
        < 2
    ):
        assert monotonic() < deadline, "shared scanner did not observe topology"
        sleep(0.005)


def output_packets(log: Path) -> list[tuple[str, str]]:
    return [
        (p[0], p[2])
        for s in log.read_text().splitlines()
        if (p := s.split("\t"))[2] != "close"
    ]


def wait_for_output(predicate: Callable[[], bool], description: str) -> None:
    deadline = monotonic() + 3
    while not predicate():
        assert monotonic() < deadline, description
        sleep(0.005)


@pytest.mark.parametrize("group", [False, True])
def test_cleanup_reaches_sustain_after_recoverable_release_failure(
    output_topology: tuple[Path, Path], group: bool
) -> None:
    topology, log = output_topology
    write_ports(topology, "ReleaseFail\n")
    output = midi.Output(port="ReleaseFail" if group else None, subprocess=True)
    output.send(messages.NoteOn(60), messages.ControlChange(64, 127))
    with pytest.raises(midi.SendError, match="release failed"):
        output.close()
    assert output_packets(log)[-1] == ("ReleaseFail", "b:b04000")


def test_inputs_and_outputs_share_scans_independently_of_send_rate(
    output_topology: tuple[Path, Path],
) -> None:
    _, log = output_topology
    scans = log.with_suffix(".scans")
    with ExitStack() as stack:
        inputs = [
            stack.enter_context(midi.Input(port=[], subprocess=True)) for _ in range(3)
        ]
        outputs = [
            stack.enter_context(midi.Output(port="Synth A", subprocess=True))
            for _ in range(3)
        ]
        before = len(scans.read_text().splitlines())
        start = monotonic()
        for _ in range(100):
            for o in outputs:
                o.send(messages.TimingClock())
        sleep(0.35)
        records = scans.read_text().splitlines()
        budget = 2 * (int((monotonic() - start) / 0.1) + 2)
        assert len(records) - before <= budget
        counts = Counter(tuple(s.split("\t")[:2]) for s in records)
        assert sum(d == "true" for _, d in counts) == 1
        assert sum(d == "false" for _, d in counts) == 4
        assert sum(n > 1 for n in counts.values()) == 2
        inputs[0].close()
        input_scan = next(s for s in records if s.split("\t")[1] == "true")
        prior_input_scans = scans.read_text().splitlines().count(input_scan)
        deadline = monotonic() + 3
        while scans.read_text().splitlines().count(input_scan) == prior_input_scans:
            assert monotonic() < deadline, (
                "shared input scanner stopped after one input closed"
            )
            sleep(0.01)
    sleep(0.15)
    stopped = scans.read_text()
    sleep(0.15)
    assert scans.read_text() == stopped


@pytest.mark.parametrize("port", ["Synth *", ["Synth *", "* A"]])
def test_output_broadcast_follows_new_matches_and_cleans_only_what_each_port_received(
    output_topology: tuple[Path, Path], port: str | list[str]
) -> None:
    topology, log = output_topology
    with midi.Output(port=port, subprocess=True, recover=False) as output:
        assert output.send(messages.NoteOn(60)).sent_events == 1
        change_outputs(topology, log, "Synth A\nSynth B\nSynth C\nOther\n")
        output.send(messages.NoteOn(61))
        change_outputs(topology, log, "Synth A\nSynth C\nOther\n")
        output.send(messages.NoteOn(62))
    packets = output_packets(log)
    assert [v for n, v in packets if n == "Synth A"] == [
        "b:903c5a",
        "b:903d5a",
        "b:903e5a",
        "b:803c00",
        "b:803d00",
        "b:803e00",
    ]
    assert [v for n, v in packets if n == "Synth B"] == [
        "b:903c5a",
        "b:903d5a",
        "b:803c00",
        "b:803d00",
    ]
    assert [v for n, v in packets if n == "Synth C"] == [
        "b:903d5a",
        "b:903e5a",
        "b:803d00",
        "b:803e00",
    ]
    assert all(n != "Other" for n, _ in packets)


@pytest.mark.parametrize(
    "value",
    [0, -1, "0 ms", "-1 ms", float("nan"), float("inf"), True, "0.1 ns", "1e20 s"],
)
def test_scan_interval_rejects_invalid_durations(value: float | str) -> None:
    with pytest.raises((TypeError, ValueError)):
        midi.set_scan_interval(value)


def test_scan_interval_changes_existing_and_future_inputs_and_outputs(
    output_topology: tuple[Path, Path],
) -> None:
    _, log = output_topology
    scans = log.with_suffix(".scans")
    midi.set_scan_interval("30 s")
    try:
        with (
            midi.Input(port=[], subprocess=True),
            midi.Output(port="Synth A", subprocess=True),
        ):
            before = scans.read_text()
            catalogs = midi.scan_status()
            assert {s.input for s in catalogs} == {True, False}
            assert all(
                s.last_success_age is not None and s.error is None for s in catalogs
            )
            with pytest.raises(ValueError):
                midi.set_scan_interval(0)
            sleep(0.2)
            assert scans.read_text() == before
            previous = Counter(s.split("\t")[1] for s in before.splitlines())
            midi.set_scan_interval(0.02)
            deadline = monotonic() + 3
            while True:
                counts = Counter(
                    s.split("\t")[1] for s in scans.read_text().splitlines()
                )
                if all(counts[d] >= previous[d] + 3 for d in ("true", "false")):
                    break
                assert monotonic() < deadline, (
                    "interval update did not wake the scanner"
                )
                sleep(0.005)
    finally:
        midi.set_scan_interval("100 ms")


def test_shared_scan_failure_reaches_each_output_subscriber(
    output_topology: tuple[Path, Path],
) -> None:
    topology, _ = output_topology
    outputs = [midi.Output(port="Synth A", subprocess=True).open() for _ in range(2)]
    write_ports(topology, "!fatal!\n")
    deadline = monotonic() + 3
    with pytest.raises(
        events.PlaybackError, match="device enumeration failed"
    ) as first:
        while monotonic() < deadline:
            outputs[0].send(messages.TimingClock())
            sleep(0.005)
    playback_cause(first.value, midi.ConnectError)
    with pytest.raises(
        events.PlaybackError, match="device enumeration failed"
    ) as second:
        outputs[1].send(messages.TimingClock())
    playback_cause(second.value, midi.ConnectError)
    for o in outputs:
        with pytest.raises(midi.StateError):
            o.close()


def test_routing_resumes_after_a_followed_input_worker_hangs(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    topology = tmp_path / "input-ports"
    fault = tmp_path / "worker-fault"
    write_ports(topology, "Keys\n")
    write_ports(fault, "")
    monkeypatch.setenv("MIDDY_TEST_MODE", "recover_input_fragment")
    monkeypatch.setenv("MIDDY_TEST_PORTS", str(topology))
    monkeypatch.setenv("MIDDY_TEST_WORKER_FAULT", str(fault))
    output = testing.Output()
    with midi.Input(port="Keys", subprocess=True, timeout=0.5) as source:
        write_ports(fault, "hang-once")
        report = source.forward_to(output, to_channel=2, duration=4)
        assert report.confirmed == 2
        assert report.disconnections == 1
        assert report.recovery_sent == 1
        assert report.recovery_dropped == report.recovery_uncertain == 0
        assert source.failure is None
        assert not source.closed
    assert output.drain_packets() == [
        b"\x91\x3c\x7f",
        b"\x81\x3c\x00",
        b"\x91\x3c\x7f",
    ]


def test_output_keeps_open_destinations_after_a_transient_catalog_error(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    with midi.Output(port="Synth *", subprocess=True) as output:
        change_outputs(topology, log, "!fail!\n")
        output.send(messages.TimingClock())
        assert output.worker_failure is None
        change_outputs(topology, log, "Synth A\nSynth B\nSynth C\n")
        output.send(messages.TimingClock())
        assert ("Synth C", "b:f8") in output_packets(log)


@pytest.mark.parametrize("interrupt", [False, True])
@pytest.mark.parametrize("encoding", [midi.Encoding.Midi1Bytes, midi.Encoding.Ump])
def test_mpe_excludes_hotplug_and_releases_the_original_outputs(
    output_topology: tuple[Path, Path],
    monkeypatch: pytest.MonkeyPatch,
    interrupt: bool,
    encoding: midi.Encoding,
) -> None:
    topology, log = output_topology
    write_ports(topology, "Synth A\n")
    cancellation = events.Cancellation()
    play = _native.output_sequence

    def play_and_change_topology(
        send: Callable[[object], None],
        prepare: Callable[[], Iterable[tuple[int, object, bool, int | None]]],
        *,
        cancel: events.Cancellation | None = None,
        metrics: bool = False,
        finish: Callable[[], None] | None = None,
        clock: None = None,
    ) -> events.PlaybackReport:
        def send_and_cancel(value: object) -> None:
            send(value)
            if isinstance(getattr(value, "message", None), messages.NoteOn):
                change_outputs(topology, log, "Synth A\nSynth New\n")
                if interrupt:
                    cancellation.cancel()

        return play(
            send_and_cancel,
            prepare,
            cancel=cancel,
            metrics=metrics,
            finish=finish,
            clock=clock,
        )

    monkeypatch.setattr(_native, "output_sequence", play_and_change_topology)
    with midi.Output(port="Synth *", subprocess=True, encoding=encoding) as output:
        if encoding == midi.Encoding.Midi1Bytes:
            attack, release, disable, clock = "b:913c5a", "b:813c00", "b:b00600", "b:f8"
            tick = messages.TimingClock()
        else:
            attack, release, disable, clock = (
                "u:20913c5a",
                "u:20813c00",
                "u:20b00600",
                "u:10f80000",
            )
            tick = messages.TimingClock().replace(group=1)
        report = output.send(
            messages.TimedNote("20 ms", 60).bend(at="10 ms", semitones=2),
            tick,
            cancel=cancellation,
        )
        assert report.cancelled is interrupt
        packets = output_packets(log)
        assert all(name == "Synth A" for name, wire in packets if wire != clock)
        assert ("Synth A", attack) in packets
        assert ("Synth A", release) in packets
        assert any(name == "Synth A" and disable[2:] in wire for name, wire in packets)
        if interrupt:
            assert all(wire != clock for _, wire in packets)
            assert output.send(tick).sent_events == 1
            packets = output_packets(log)
        assert {name for name, wire in packets if wire == clock} == {
            "Synth A",
            "Synth New",
        }


def test_partial_mpe_setup_cleans_only_destinations_that_were_attempted(
    output_topology: tuple[Path, Path], monkeypatch: pytest.MonkeyPatch
) -> None:
    topology, log = output_topology
    write_ports(topology, "Good\nFail\nLater\n")
    monkeypatch.setenv("MIDDY_TEST_FAIL_AFTER", "1")
    output = midi.Output(port="*", subprocess=True)
    with pytest.raises(events.PlaybackError) as raised:
        output.send(messages.TimedNote("20 ms", 60).bend(at=0, semitones=2))
    playback, cleanup = playback_cause(raised.value, ExceptionGroup).exceptions
    assert isinstance(playback, midi.BroadcastSendError)
    assert [port.name for port in playback.completed_ports] == ["Good"]
    assert isinstance(cleanup, midi.MidiError)
    packets = output_packets(log)
    assert ("Good", "b:b00600") in packets
    assert all(name != "Later" for name, _ in packets)
    assert not output.closed and output.worker_failure is None
    output.close()


def test_default_output_still_selects_the_first_device(
    output_topology: tuple[Path, Path],
) -> None:
    _, log = output_topology
    with midi.Output(subprocess=True) as output:
        output.send(messages.TimingClock())
    assert output_packets(log) == [("Synth A", "b:f8")]


def test_default_output_releases_holds_before_replaying_to_a_returned_device(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    write_ports(topology, "41:Synth\n99:Other\n")
    with midi.Output(subprocess=True, reconnect_window="2 s") as output:
        confirmed = output.send(messages.NoteOn(60))
        assert confirmed.sent_events == 1 and confirmed.buffered_events == 0
        write_ports(topology, "99:Other\n")
        wait_for_output(
            lambda: output.recovery.disconnections == 1, "output did not disconnect"
        )
        for message in (messages.NoteOn(61), messages.NoteOff(61)):
            report = output.send(message)
            assert (
                report.sent_events
                == report.dropped_events
                == report.uncertain_events
                == 0
            )
            assert report.buffered_events == 1
        assert output.recovery.pending == 2
        write_ports(topology, "99:Other\n42:Synth\n")
        wait_for_output(
            lambda: len(output_packets(log)) >= 4, "idle output did not replay"
        )
        wait_for_output(
            lambda: output.recovery.replayed == 2, "replay was not confirmed"
        )
        recovery = output.recovery
        assert recovery.buffered == 2 and recovery.pending == 0
        assert (
            recovery.disconnections
            == recovery.reconnections
            == recovery.recovery_sent
            == 1
        )
        assert recovery.dropped == recovery.uncertain == 0
    assert output_packets(log) == [
        ("Synth", "b:903c5a"),
        ("Synth", "b:803c00"),
        ("Synth", "b:903d5a"),
        ("Synth", "b:803d00"),
    ]


@pytest.mark.parametrize("window", [0, "250 ms"])
def test_default_output_keeps_cleanup_after_the_replay_window(
    output_topology: tuple[Path, Path], window: int | str
) -> None:
    topology, log = output_topology
    write_ports(topology, "41:Synth\n99:Other\n")
    with midi.Output(subprocess=True, reconnect_window=window) as output:
        output.send(messages.NoteOn(60), messages.ControlChange(64, 127))
        write_ports(topology, "99:Other\n")
        wait_for_output(
            lambda: output.recovery.disconnections == 1, "output did not disconnect"
        )
        report = output.send(messages.NoteOn(61))
        assert report.sent_events == 0
        if window == 0:
            assert report.dropped_events == 1 and report.buffered_events == 0
        else:
            assert report.dropped_events == 0 and report.buffered_events == 1
        wait_for_output(
            lambda: output.recovery.dropped == 1, "pending event did not expire"
        )
        assert output.recovery.pending == 0

        change_outputs(topology, log, "99:Other\n42:Synth\n43:Synth\n")
        assert output.recovery.reconnections == 0
        assert len(output_packets(log)) == 2
        write_ports(topology, "99:Other\n42:Synth\n")
        wait_for_output(
            lambda: output.recovery.recovery_sent == 2,
            "confirmed holds were not released",
        )
        assert output.recovery.reconnections == 1 and output.recovery.replayed == 0
    assert output_packets(log) == [
        ("Synth", "b:903c5a"),
        ("Synth", "b:b0407f"),
        ("Synth", "b:803c00"),
        ("Synth", "b:b04000"),
    ]


def test_waiting_default_output_buffers_only_single_immediate_channel_messages(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    write_ports(topology, "")
    with midi.Output(subprocess=True, reconnect_window="2 s") as output:
        for payload in (
            (messages.TimingClock(),),
            (messages.SysEx(b"\x7d"),),
            (b"\x90\x3e",),
            (messages.TimedNote("1 ms", 62),),
            (messages.ControlChange(1, 10000, resolution=14),),
            (messages.NoteOn(62), messages.NoteOff(62)),
        ):
            with pytest.raises(events.PlaybackError) as error:
                output.send(*payload)
            report = error.value.report
            assert (
                report.sent_events
                == report.buffered_events
                == report.uncertain_events
                == 0
            )
        assert output.recovery.pending == 0
        report = output.send(messages.ControlChange(7, 85))
        assert report.sent_events == 0 and report.buffered_events == 1
        write_ports(topology, "42:Synth\n99:Other\n")
        wait_for_output(
            lambda: output.recovery.replayed == 1, "waiting output did not replay"
        )
    assert output_packets(log) == [("Synth", "b:b00755")]


def test_offline_queue_is_bounded_and_close_reports_loss(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    write_ports(topology, "")
    with midi.Output(subprocess=True, reconnect_window=30) as output:
        for index in range(129):
            report = output.send(messages.ControlChange(7, index % 128))
            assert report.buffered_events == 1
        assert output.recovery.pending == 128
        assert output.recovery.dropped == 1
    assert output.recovery.pending == 0
    assert output.recovery.buffered == output.recovery.dropped == 129
    assert output_packets(log) == []


def test_replay_preserves_ump_group_and_effective_channel(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    write_ports(topology, "")
    with midi.Output(
        encoding=midi.Encoding.Ump, channel=3, subprocess=True, reconnect_window=3
    ) as output:
        with pytest.raises(events.PlaybackError):
            output.send(midi.UmpWords(words=[0x20903C64, 0x20803C00]))
        note = messages.NoteOn(60, 65535, version=2, group=5)
        assert output.send(note).buffered_events == 1
        write_ports(topology, "Synth\n")
        wait_for_output(lambda: output.recovery.replayed == 1, "UMP not replayed")
    assert output_packets(log) == [
        ("Synth", "u:44923c00ffff0000"),
        ("Synth", "u:44823c0000000000"),
    ]


def test_disappearing_twin_does_not_release_the_surviving_synth(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    write_ports(topology, "41:Synth\n42:Synth\n")
    with midi.Output(subprocess=True, port="Synth*") as output:
        output.send(messages.NoteOn(60))
        change_outputs(topology, log, "41:Synth\n")
        output.send(messages.TimingClock())
        assert output.recovery.recovery_sent == 0
        write_ports(topology, "41:Synth\n42:Synth\n")
        wait_for_output(lambda: output.recovery.recovery_sent == 1, "missing release")
    assert [packet for _, packet in output_packets(log)] == [
        "b:903c5a",
        "b:903c5a",
        "b:f8",
        "b:803c00",
        "b:803c00",
    ]


def test_uncertain_note_off_is_never_repeated_on_reconnection(
    output_topology: tuple[Path, Path], monkeypatch: pytest.MonkeyPatch
) -> None:
    topology, log = output_topology
    write_ports(topology, "41:Fail\n")
    fault = topology.with_suffix(".fault")
    write_ports(fault, "ready")
    monkeypatch.setenv("MIDDY_TEST_OUTPUT_FAULT_STATE", str(fault))
    with midi.Output(subprocess=True) as output:
        output.send(messages.NoteOn(60))
        write_ports(fault, "accept-crash-once")
        assert output.send(messages.NoteOff(60)).uncertain_events == 1
        wait_for_output(lambda: output.recovery.reconnections == 1, "no reconnection")
        assert output.recovery.recovery_sent == 0
    assert len(output_packets(log)) == 2


def test_default_output_does_not_repeat_a_send_after_worker_loses_its_reply(
    output_topology: tuple[Path, Path], monkeypatch: pytest.MonkeyPatch
) -> None:
    topology, log = output_topology
    write_ports(topology, "41:Fail\n99:Other\n")
    fault = topology.with_suffix(".fault")
    write_ports(fault, "ready")
    monkeypatch.setenv("MIDDY_TEST_OUTPUT_FAULT_STATE", str(fault))
    with midi.Output(subprocess=True, reconnect_window="2 s") as output:
        output.send(messages.NoteOn(60))
        write_ports(fault, "accept-crash-once")
        report = output.send(messages.ControlChange(7, 85))
        assert (
            report.sent_events == report.buffered_events == report.dropped_events == 0
        )
        assert report.uncertain_events == 1
        wait_for_output(
            lambda: output.recovery.reconnections == 1, "worker was not replaced"
        )
        recovery = output.recovery
        assert recovery.pending == recovery.replayed == 0 and recovery.uncertain == 1
    assert output_packets(log) == [
        ("Fail", "b:903c5a"),
        ("Fail", "b:b00755"),
        ("Fail", "b:803c00"),
    ]


def test_routing_to_default_output_selects_one_destination_and_owns_replay(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    write_ports(topology, "41:Synth\n99:Other\n")
    source = testing.Input(stream="keys")
    clock = Clock(identity="keys")
    with midi.Output(subprocess=True) as output:
        source.inject(bytes.fromhex("b0 07 55"), clock=clock)
        report = source.forward_to(output, duration=0.1, reconnect_window=0)
        assert report.confirmed == 1
        write_ports(topology, "99:Other\n")
        wait_for_output(
            lambda: output.recovery.disconnections == 1, "output did not disconnect"
        )
        source.inject(bytes.fromhex("b0 07 56"), clock=clock)
        report = source.forward_to(output, duration=0.1, reconnect_window=0)
        assert report.dropped == 1 and report.confirmed == 0
        assert output.recovery.pending == output.recovery.buffered == 0
        write_ports(topology, "99:Other\n42:Synth\n")
        wait_for_output(
            lambda: output.recovery.reconnections == 1, "output did not reconnect"
        )
        source.inject(bytes.fromhex("b0 07 57"), clock=clock)
        report = source.forward_to(output, duration=0.1, reconnect_window=0)
        assert report.confirmed == 1
    assert output_packets(log) == [("Synth", "b:b00755"), ("Synth", "b:b00757")]


def test_transformed_release_does_not_repeat_output_reconnect_cleanup(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    write_ports(topology, "41:Synth\n99:Other\n")
    source = testing.Input(stream="keys")
    clock = Clock(identity="keys")
    for packet in ("90 3c 5a", "b0 07 55", "80 3c 00"):
        source.inject(bytes.fromhex(packet), clock=clock)

    with midi.Output(subprocess=True) as output:

        def transform(message: messages.Message) -> messages.Message | None:
            if isinstance(message, messages.NoteOn):
                return message.transpose(12)
            assert isinstance(message, messages.ControlChange)
            write_ports(topology, "99:Other\n")
            wait_for_output(
                lambda: output.recovery.disconnections == 1, "output did not disconnect"
            )
            write_ports(topology, "99:Other\n42:Synth\n")
            wait_for_output(
                lambda: output.recovery.recovery_sent == 1,
                "returning output did not release its held note",
            )
            return None

        report = source.forward_to(output, transform=transform, duration=2)
        assert report.confirmed == 1 and report.dropped == 1
        assert report.recovery_sent == 0

    assert output_packets(log) == [("Synth", "b:90485a"), ("Synth", "b:804800")]


@pytest.mark.parametrize("virtual", [False, True])
def test_fixed_output_does_not_replace_a_dead_worker(
    output_topology: tuple[Path, Path], monkeypatch: pytest.MonkeyPatch, virtual: bool
) -> None:
    topology, log = output_topology
    write_ports(topology, "41:Fail\n99:Other\n")
    fault = topology.with_suffix(".fault")
    write_ports(fault, "ready")
    monkeypatch.setenv("MIDDY_TEST_OUTPUT_FAULT_STATE", str(fault))
    output = midi.Output(subprocess=True)
    if virtual:
        output.create_virtual("Fail")
    else:
        output.connect(output.ports()[0])
    write_ports(fault, "accept-crash-once")
    with pytest.raises(events.PlaybackError) as failure:
        output.send(messages.ControlChange(7, 85))
    playback_cause(failure.value, midi.WorkerError)
    assert output.closed and output.recovery.buffered == output.recovery.replayed == 0
    with pytest.raises(events.PlaybackError) as retry:
        output.send(messages.ControlChange(7, 86))
    assert retry.value.report.sent_events == retry.value.report.buffered_events == 0
    assert output_packets(log) == [("Fail", "b:b00755")]


def test_followed_output_survives_dormant_client_failure(
    output_topology: tuple[Path, Path], monkeypatch: pytest.MonkeyPatch
) -> None:
    topology, log = output_topology
    fault = topology.with_suffix(".dormant")
    monkeypatch.setenv("MIDDY_TEST_DORMANT_OUTPUT_FAULT", str(fault))
    output = midi.Output(port="Synth A", subprocess=True)
    assert output.ports()
    dormant = cast(_clients.Output, output)._native_client
    assert dormant is not None
    with output:
        fault.write_text("crash")
        deadline = monotonic() + 3
        while dormant.worker_failure is None:
            assert monotonic() < deadline, "dormant worker did not report failure"
            sleep(0.005)
        assert not output.closed and output.worker_failure is None
        assert output.send(messages.TimingClock()).sent_events == 1
    assert output.closed and output.worker_failure is None
    assert output_packets(log) == [("Synth A", "b:f8")]


def test_output_can_open_before_any_selected_device_is_connected(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    with midi.Output(port=("Future *",), subprocess=True) as output:
        change_outputs(topology, log, "Synth A\nFuture Synth\n")
        output.send(messages.TimingClock())
    assert output_packets(log) == [("Future Synth", "b:f8")]


def test_selected_ump_outputs_release_held_notes_in_ump(
    output_topology: tuple[Path, Path],
) -> None:
    _, log = output_topology
    with midi.Output(
        port="Synth *", encoding=midi.Encoding.Ump, channel=3, subprocess=True
    ) as output:
        output.send(messages.NoteOn(60, 65535, version=2))
    assert output_packets(log) == [
        ("Synth A", "u:40923c00ffff0000"),
        ("Synth B", "u:40923c00ffff0000"),
        ("Synth A", "u:40823c0000000000"),
        ("Synth B", "u:40823c0000000000"),
    ]


@pytest.mark.parametrize("compound", [False, True])
def test_broadcast_recovers_after_reporting_device_and_command_progress(
    output_topology: tuple[Path, Path],
    monkeypatch: pytest.MonkeyPatch,
    compound: bool,
) -> None:
    topology, log = output_topology
    topology.write_text("Good\nFail\nLater\n")
    monkeypatch.setenv("MIDDY_TEST_FAIL_AFTER", "1" if compound else "0")
    fault = topology.with_suffix(".fault")
    monkeypatch.setenv("MIDDY_TEST_OUTPUT_FAULT_STATE", str(fault))
    output = midi.Output(port="*", subprocess=True, recover=False)
    with pytest.raises(events.PlaybackError) as caught:
        output.send(
            messages.ControlChange(1, 10000, resolution=14)
            if compound
            else messages.NoteOn(60)
        )
    error = playback_cause(caught.value, midi.BroadcastSendError)
    assert [p.name for p in error.completed_ports] == ["Good"]
    assert error.failed_port.name == "Fail" and error.total_ports == 3
    assert not hasattr(error, "completed_events")
    assert not output.closed and output.worker_failure is None
    if compound:
        assert isinstance(error.__cause__, midi.CompoundSendError)
        assert error.__cause__.completed_messages == 1
    assert all(n != "Later" for n, _ in output_packets(log))
    failed_port_packets = [v for n, v in output_packets(log) if n == "Fail"]
    with pytest.raises(events.PlaybackError) as retry:
        output.send(messages.TimingClock())
    progress = playback_cause(retry.value, midi.BroadcastSendError)
    assert [p.name for p in progress.completed_ports] == ["Good", "Later"]
    assert [v for n, v in output_packets(log) if n == "Later"] == ["b:f8"]
    assert [v for n, v in output_packets(log) if n == "Fail"] == failed_port_packets

    fault.write_text("ready")
    sleep(0.22)
    assert output.send(messages.TimingClock()).sent_events == 1
    output.close()
    packets = output_packets(log)
    assert ("Good", "b:b00100" if compound else "b:803c00") in packets
    assert [v for n, v in packets if n == "Later"] == ["b:f8", "b:f8"]
    assert [v for n, v in packets if n == "Fail"] == [*failed_port_packets, "b:f8"]


def test_recovering_broadcast_never_replays_a_partially_delivered_message(
    output_topology: tuple[Path, Path], monkeypatch: pytest.MonkeyPatch
) -> None:
    topology, log = output_topology
    write_ports(topology, "Good\nFail\nLater\n")
    fault = topology.with_suffix(".fault")
    write_ports(fault, "blocked")
    monkeypatch.setenv("MIDDY_TEST_OUTPUT_FAULT_STATE", str(fault))
    with midi.Output(port="*", subprocess=True) as output:
        report = output.send(messages.ControlChange(7, 85))
        assert report.sent_events == report.buffered_events == 0
        assert report.uncertain_events == 1
        assert output_packets(log) == [("Good", "b:b00755")]

        write_ports(fault, "ready")
        wait_for_output(
            lambda: output.recovery.reconnections == 1,
            "broadcast did not restore its failed destination",
        )
        recovery = output.recovery
        assert recovery.pending == recovery.replayed == 0 and recovery.uncertain == 1
        assert output.send(messages.ControlChange(7, 86)).sent_events == 1
    assert Counter(output_packets(log)) == {
        ("Good", "b:b00755"): 1,
        ("Good", "b:b00756"): 1,
        ("Fail", "b:b00756"): 1,
        ("Later", "b:b00756"): 1,
    }


def test_exact_output_name_ignores_similar_names_on_rescan(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    topology.write_text("Keys[1]?\nKeys1A\n")
    with midi.Output(port="Keys[1]?", subprocess=True) as output:
        output.send(messages.TimingClock())
        change_outputs(topology, log, "Keys[1]?\nKeys[1]? Backup\nKeys1A\n")
        output.send(messages.TimingClock())
    assert output_packets(log) == [("Keys[1]?", "b:f8")] * 2


def test_output_selection_rejects_duplicates_and_rejects_sending_to_no_ports(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    topology.write_text("Synth\nSynth\nOther\n")
    with pytest.raises(ValueError, match="ambiguous MIDI port"):
        with midi.Output(port=["Synth", "Synth*"], subprocess=True) as output:
            output.send(messages.TimingClock())
    assert output_packets(log) == []
    empty = midi.Output(port=[], subprocess=True)
    with pytest.raises(events.PlaybackError, match="no matching") as error:
        empty.send(messages.TimingClock())
    playback_cause(error.value, ValueError)
    empty.close()


@pytest.mark.parametrize("encoding", [midi.Encoding.Midi1Bytes, midi.Encoding.Ump])
def test_routing_replays_only_channel_messages_when_an_output_returns(
    output_topology: tuple[Path, Path],
    encoding: midi.Encoding,
) -> None:
    topology, log = output_topology
    source = testing.Input(stream="keys", encoding=encoding)
    clock = Clock(identity="keys")
    if encoding == midi.Encoding.Ump:
        for words in (
            [0x40903C00, 0xFFFF0000],
            [0x10F80000],
            [0x30027D01, 0],
            [0x40803C00, 0],
        ):
            source.inject(midi.UmpWords(words=words), clock=clock)
        expected = ["u:40903c00ffff0000", "u:40803c0000000000"]
    else:
        source.inject(bytes.fromhex("90 3c 5a f8 f0 7d 01 f7 80 3c 00"), clock=clock)
        expected = ["b:903c5a", "b:803c00"]
    router = routing.Router(
        routes=[
            routing.Route(name=n, source="keys", destination=n, encoding=encoding)
            for n in ("Missing", "Other")
        ],
        reconnect_window="2 s",
    )
    cancel = events.Cancellation()

    def reconnect() -> None:
        deadline = monotonic() + 3
        while monotonic() < deadline:
            if expected[-1] in log.read_text():
                write_ports(topology, "Other\nMissing\n")
                break
            sleep(0.005)
        while monotonic() < deadline:
            if log.read_text().count(expected[-1]) >= 2:
                cancel.cancel()
                break
            sleep(0.005)

    with (
        midi.Output(port="Missing", encoding=encoding, subprocess=True) as missing,
        midi.Output(port="Other", encoding=encoding, subprocess=True) as other,
    ):
        thread = Thread(target=reconnect)
        thread.start()
        try:
            report = routing.run(
                router,
                source,
                {"Missing": missing, "Other": other},
                duration=4,
                cancel=cancel,
            )
        finally:
            thread.join()
    assert report.confirmed == 6 and report.replayed == 2 and report.dropped == 2
    assert report.routes["Other"].confirmed == 4
    assert report.routes["Missing"].replayed == report.routes["Missing"].confirmed == 2
    assert report.routes["Missing"].dropped == 2
    assert [v for n, v in output_packets(log) if n == "Missing"] == expected


def test_forward_to_does_not_repeat_a_partial_broadcast(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    write_ports(topology, "Good\nFail\n")
    source = testing.Input(stream="keys")
    source.inject(bytes.fromhex("b0 07 55"), clock=Clock(identity="keys"))
    with midi.Output(port="*", subprocess=True) as output:
        report = source.forward_to(output, duration=0.25)
    assert report.dropped == 1 and not report.stopped
    assert report.uncertain_delivery is not None
    assert report.replayed == report.confirmed == 0
    assert output_packets(log) == [("Good", "b:b00755")]


def test_forward_to_can_disable_replay(output_topology: tuple[Path, Path]) -> None:
    source = testing.Input(stream="keys")
    source.inject(bytes.fromhex("90 3c 5a 80 3c 00"), clock=Clock(identity="keys"))
    with midi.Output(port="Missing", subprocess=True) as output:
        report = source.forward_to(output, duration=0.1, reconnect_window=0)
    assert report.dropped == 2 and report.pending == 0 and not report.stopped
    assert report.confirmed == report.replayed == 0


def test_output_recovers_from_no_matches_and_reports_partial_attachment(
    output_topology: tuple[Path, Path],
) -> None:
    topology, log = output_topology
    write_ports(topology, "Other\n")
    with midi.Output(port=["Synth *", "OpenFail"], subprocess=True) as output:
        with pytest.raises(events.PlaybackError, match="no matching") as error:
            output.send(messages.TimingClock())
        playback_cause(error.value, ValueError)
        assert output.worker_failure is None

        change_outputs(topology, log, "Synth A\nOpenFail\n")
        with pytest.raises(events.PlaybackError) as partial:
            output.send(messages.TimingClock())
        cause = playback_cause(partial.value, midi.BroadcastSendError)
        assert [p.name for p in cause.completed_ports] == ["Synth A"]
        assert cause.failed_port.name == "OpenFail"
        assert output.worker_failure is None

        change_outputs(topology, log, "Synth A\nSynth B\n")
        assert output.send(messages.TimingClock()).sent_events == 1
    assert output_packets(log) == [
        ("Synth A", "b:f8"),
        ("Synth A", "b:f8"),
        ("Synth B", "b:f8"),
    ]


@pytest.mark.parametrize("raw", [False, True])
@pytest.mark.parametrize("callback", [False, True])
def test_port_collection_follows_only_matching_devices_and_opens_overlaps_once(
    workers: None,
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    raw: bool,
    callback: bool,
) -> None:
    topology = tmp_path / "selected-ports"
    names = "Ignored\nKeyboard A\nKeyboard B\nPad1\nPad2\nkeyboard C\n"
    topology.write_text(names)
    monkeypatch.setenv("MIDDY_TEST_MODE", "hotplug")
    monkeypatch.setenv("MIDDY_TEST_PORTS", str(topology))
    incoming: Queue[object] = Queue()
    source = midi.Input(
        port=("Keyboard *", "* A", "Pad1", "Future*"),
        raw=raw,
        subprocess=True,
    )
    if callback:
        source.open(callback=incoming.put)

    def receive(timeout: float = 3) -> object:
        if not callback:
            return source.receive(timeout=timeout)
        try:
            return incoming.get(timeout=timeout)
        except Empty:
            return None

    with source:
        initial = [receive() for _ in range(3)]
        if raw:
            assert all(isinstance(m, events.ReceivedPacket) for m in initial)
        else:
            assert {
                m.port.name
                for m in initial
                if isinstance(m, messages.Message) and m.port is not None
            } == {"Keyboard A", "Keyboard B", "Pad1"}
        assert receive(0.2) is None
        write_ports(topology, names + "Unselected new device\nFuture1\n")
        added = receive()
        if raw:
            assert isinstance(added, events.ReceivedPacket)
        else:
            assert isinstance(added, messages.Message) and added.port is not None
            assert added.port.name == "Future1"
        assert receive(0.2) is None


@pytest.mark.parametrize("port", ["Keyboard *", ["Keyboard *"]])
def test_string_and_singleton_collection_follow_all_current_and_future_matches(
    workers: None,
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    port: str | list[str],
) -> None:
    topology = tmp_path / "one-pattern"
    topology.write_text("Pad\n")
    monkeypatch.setenv("MIDDY_TEST_MODE", "hotplug")
    monkeypatch.setenv("MIDDY_TEST_PORTS", str(topology))
    with midi.Input(port=port, subprocess=True) as source:
        assert source.receive(timeout=0.2) is None
        write_ports(topology, "Pad\nKeyboard A\nKeyboard B\n")
        received = [source.receive(timeout=3) for _ in range(2)]
        assert {
            m.port.name
            for m in received
            if isinstance(m, messages.Message) and m.port is not None
        } == {"Keyboard A", "Keyboard B"}
        assert source.receive(timeout=0.2) is None


def test_empty_port_collection_stays_empty_when_devices_appear(
    workers: None, monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    topology = tmp_path / "no-ports"
    topology.write_text("Keyboard\n")
    monkeypatch.setenv("MIDDY_TEST_MODE", "hotplug")
    monkeypatch.setenv("MIDDY_TEST_PORTS", str(topology))
    with midi.Input(port=[], subprocess=True) as source:
        assert source.receive(timeout=0.2) is None
        write_ports(topology, "Keyboard\nPad\n")
        assert source.receive(timeout=0.2) is None


@pytest.mark.parametrize("callback", [False, True])
def test_default_input_accepts_a_message_before_initial_attachment_returns(
    workers: None, monkeypatch: pytest.MonkeyPatch, callback: bool
) -> None:
    monkeypatch.setenv("MIDDY_TEST_MODE", "early")
    incoming: Queue[object] = Queue()
    source = midi.Input(subprocess=True)
    source.open(callback=incoming.put if callback else None)
    with source:
        message = incoming.get(timeout=3) if callback else source.receive(timeout=3)
        assert isinstance(message, messages.NoteOn)
        assert message.port is not None and message.port.name == "input port"


def test_all_port_recording_detects_a_pending_sysex(
    workers: None, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("MIDDY_TEST_MODE", "fragment")
    with midi.Input(subprocess=True) as source:
        assert isinstance(source.receive(timeout=3), messages.TimingClock)
        assert source.last_packet_time is not None
        assert source.receive(timeout=0) is None
        source.start_recording()
        report = source.stop_recording()
        assert not report.complete
        assert report.failure is not None and "unfinished" in report.failure


def test_following_callback_delivers_every_message_in_an_admitted_packet(
    workers: None, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("MIDDY_TEST_MODE", "combined")
    incoming: Queue[int] = Queue()
    release = Event()

    def callback(item: events.InputItem) -> None:
        if isinstance(item, messages.NoteOn):
            incoming.put(item.note.number)
            assert release.wait(3)

    with midi.Input(subprocess=True, event_limit=1).open(callback):
        try:
            assert incoming.get(timeout=3) == 60
        finally:
            release.set()
        assert [incoming.get(timeout=3) for _ in range(2)] == [61, 62]


def test_following_recording_preserves_events_after_receive_overflow(
    workers: None, monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    path = tmp_path / "recording-overflow-ports"
    path.write_text("")
    monkeypatch.setenv("MIDDY_TEST_MODE", "hotplug")
    monkeypatch.setenv("MIDDY_TEST_PORTS", str(path))
    with midi.Input(subprocess=True, event_limit=1) as source:
        recorder = source.start_recording()
        write_ports(path, "Keys\nPad\n")
        deadline = monotonic() + 3
        while source.failure is None and monotonic() < deadline:
            sleep(0.005)
        assert isinstance(source.failure, midi.ResourceError)
        assert source.stop_recording().complete
        assert (
            sum(isinstance(item, messages.NoteOn) for item in recorder.records or [])
            == 2
        )
        assert isinstance(source.receive(timeout=0), messages.NoteOn)
        with pytest.raises(midi.ResourceError):
            source.receive(timeout=0)


@pytest.mark.parametrize("all_ports", [False, True])
def test_typed_input_exposes_receive_drops_without_another_packet(
    workers: None, monkeypatch: pytest.MonkeyPatch, all_ports: bool
) -> None:
    monkeypatch.setenv("MIDDY_TEST_MODE", "native_drop_idle")
    source = midi.Input(subprocess=True, timeout=1)
    with (
        source.open() if all_ports else source.connect(source.ports()[0])
    ) as connection:
        deadline = monotonic() + 3
        while connection.dropped_packets != 7 and monotonic() < deadline:
            sleep(0.01)
        assert connection.dropped_packets == 7
        assert connection.last_packet_time is None
        assert connection.failure is None
        item = connection.receive(timeout=0)
        if all_ports:
            assert item is None
        else:
            assert isinstance(item, events.StreamDiagnostic)
            assert item.kind == "loss" and item.lost == 7
            assert connection.receive(timeout=0) is None
        with pytest.raises(ValueError, match="frozen"):
            connection.dropped_packets = 0  # ty: ignore[invalid-assignment]
    assert connection.dropped_packets == 7


def test_typed_queue_reports_overflow_and_retains_primitive_events(
    workers: None, monkeypatch: pytest.MonkeyPatch
) -> None:

    monkeypatch.setenv("MIDDY_TEST_MODE", "twice")
    source = midi.Input(subprocess=True, timeout=1, event_limit=1)
    with source.connect(source.ports()[0]) as connection:
        deadline = monotonic() + 2
        while connection.failure is None and monotonic() < deadline:
            sleep(0.01)
        assert isinstance(connection.failure, midi.ResourceError)
        value = connection.receive(timeout=0)
        assert isinstance(value, messages.Message)
        assert isinstance(value, messages.NoteOn)
        with pytest.raises(midi.ResourceError, match="overflow"):
            connection.receive(timeout=0)


def test_typed_receive_wakes_on_cancellation_and_close(
    workers: None, monkeypatch: pytest.MonkeyPatch
) -> None:
    from middy.events import Cancellation

    monkeypatch.setenv("MIDDY_TEST_MODE", "input")
    source = midi.Input(subprocess=True, timeout=1)
    connection = source.connect(source.ports()[0])
    cancel = Cancellation()
    errors: Queue[BaseException] = Queue()

    def receive() -> None:
        try:
            connection.receive(cancel=cancel)
        except (InterruptedError, midi.StateError) as error:
            errors.put(error)

    thread = Thread(target=receive)
    thread.start()
    cancel.cancel()
    thread.join(2)
    assert not thread.is_alive() and isinstance(errors.get_nowait(), InterruptedError)
    cancel = Cancellation()
    thread = Thread(target=receive)
    thread.start()
    connection.close()
    thread.join(2)
    assert not thread.is_alive() and isinstance(errors.get_nowait(), midi.StateError)


def test_typed_callback_retains_the_blocking_operation_guard(
    workers: None, monkeypatch: pytest.MonkeyPatch
) -> None:

    monkeypatch.setenv("MIDDY_TEST_MODE", "early")
    called = Event()

    def callback(value: messages.Message | events.StreamDiagnostic) -> None:
        with pytest.raises(midi.CallbackThreadError):
            midi.Output(subprocess=True, timeout=1)
        called.set()

    source = midi.Input(subprocess=True, timeout=1)
    with source.connect(source.ports()[0], callback):
        assert called.wait(2)


def test_output_mixes_packets_messages_commands_and_playback_on_one_connection(
    workers: None,
) -> None:
    client = output_client("check_note", timeout="5 s")
    note = messages.NoteOn(channel=1, note=60, velocity=100)
    clock = events.Clock(identity="output-test")
    origin = events.Timestamp(ticks=0, clock=clock)
    with client.connect(client.ports()[0]) as output:
        output.send(b"\x90\x3c\x64")
        output.send(note)
        output.send(
            messages.ControlChange(resolution=14, channel=1, controller=7, value=128)
        )
        report = output.send(
            [
                (note).replace(stream="test", timestamp=origin),
                (
                    messages.ControlChange(
                        resolution=14, channel=1, controller=7, value=128
                    )
                ).replace(stream="test", timestamp=origin),
            ],
            origin=origin,
            metrics=True,
        )
        assert report.sent_events == 2 and not report.cancelled
        assert report.lateness is not None and report.lateness.count == 2
        with pytest.raises(events.PlaybackError, match="encodings differ") as error:
            output.send(note.replace(group=1))
        playback_cause(error.value, midi.CapabilityError)
        assert not output.closed and output.worker_failure is None
    assert output.closed


def test_python_bootstrap_runs_the_rust_worker_without_native_initialization(
    tmp_path: Path,
) -> None:
    def string(value: str) -> bytes:
        data = value.encode()
        return b"\x03" + len(data).to_bytes(8) + data

    magic = b"MDWORK\x00\x02"
    request = b"\x06" + (2).to_bytes(8) + string("shutdown") + b"\x05" + bytes(8)
    shadow = tmp_path / "middy"
    shadow.mkdir()
    (shadow / "__init__.py").touch()
    with subprocess.Popen(
        [sys.executable, "-P", "-m", "middy._worker"],
        cwd=tmp_path,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    ) as process:
        assert process.stdin is not None
        request_pipe = process.stdin
        request_pipe.write(magic + request)
        request_pipe.flush()
        process.stdin = None
        try:
            output, errors = process.communicate(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate()
            raise
        finally:
            request_pipe.close()
        assert process.returncode == 0, errors
    expected = (
        magic
        + b"\x06"
        + (2).to_bytes(8)
        + string("shutdown")
        + b"\x06"
        + (2).to_bytes(8)
        + b"\x00\x02"
        + bytes(16)
    )
    assert output == expected


@pytest.mark.parametrize("worker", ["python", "rust"])
@pytest.mark.parametrize("direction", ["Input", "Output"])
def test_launcher_selection_is_lazy_and_reaches_the_shared_rust_binding(
    worker: str, direction: str, monkeypatch: pytest.MonkeyPatch
) -> None:
    from middy import _native

    seen: dict[str, object] = {}

    class NativeClient:
        worker_failure = None

        def __init__(self, **settings: object) -> None:
            seen.update(settings)

        def ports(self) -> list[midi.Port]:
            return []

    monkeypatch.setattr(_native, direction, NativeClient)
    client = getattr(midi, direction)(
        subprocess=True,
        subprocess_worker=worker,
        subprocess_executable="chosen-worker",
    )
    assert not seen
    assert client.ports() == []
    assert seen["worker_program"] == "chosen-worker"
    assert seen["worker_args"] == (
        ["-P", "-m", "middy._worker"] if worker == "python" else []
    )
    assert seen["worker_timeout"] == 5
    client.close()


@pytest.mark.parametrize(
    "mode,operation,error",
    [
        ("hang_init", "ports", midi.WorkerTimeoutError),
        ("hang_send", "send", midi.WorkerTimeoutError),
        ("crash_send", "send", midi.WorkerError),
        ("native_error", "send", midi.SendError),
        ("hang_close", "close", midi.WorkerTimeoutError),
    ],
)
def test_terminal_subprocess_failures_preserve_categories_and_prevent_reuse(
    mode: str, operation: str, error: type[Exception], workers: None
) -> None:
    started = monotonic()
    if operation == "ports":
        with pytest.raises(error):
            output_client(mode, timeout=1)
    else:
        client = output_client(mode, timeout=1)
        client.connect(client.ports()[0])
        if operation == "send":
            with pytest.raises(events.PlaybackError) as playback:
                client.send(b"\xf8")
            playback_cause(playback.value, error)
        else:
            with pytest.raises(error):
                client.close()
        assert client.closed
        assert isinstance(client.worker_failure, error)
        with pytest.raises(midi.StateError):
            client.ports()
    assert monotonic() - started < 5


def test_implicit_open_retains_the_terminal_worker_failure() -> None:
    output = output_client("failed_open", recover=False)
    with pytest.raises(
        events.PlaybackError, match="device vanished during connect"
    ) as failure:
        output.send(messages.TimingClock())
    playback_cause(failure.value, midi.ConnectError)
    assert output.closed
    with pytest.raises(events.PlaybackError) as next_failure:
        output.send(messages.TimingClock())
    playback_cause(next_failure.value, midi.StateError)
    output.close()
    assert str(output.worker_failure) == "device vanished during connect"


@pytest.mark.parametrize(
    "mode,timestamp", [("early_negative", -(2**63)), ("early_absent", None)]
)
def test_subprocess_preserves_negative_and_missing_timestamps(
    mode: str, timestamp: int | None, workers: None
) -> None:
    received: Queue[ReceivedPacket] = Queue()
    source = input_client(mode)
    with source.connect(source.ports()[0], received.put):
        assert received.get(timeout=2).timestamp_ns == timestamp


@pytest.mark.parametrize("input_mode", [True, False])
@pytest.mark.parametrize("connected", [True, False])
def test_subprocess_clients_leaving_scope_remain_collectible(
    input_mode: bool, connected: bool, workers: None
) -> None:
    if input_mode:
        source = input_client("quiet")
        if connected:
            source.connect(source.ports()[0], lambda packet: None)
    else:
        source = output_client("healthy")
        if connected:
            source.connect(source.ports()[0])
    reference = weakref.ref(source)
    del source
    for _ in range(10):
        gc.collect()
        if reference() is None:
            break
        sleep(0.01)
    assert reference() is None


@pytest.mark.parametrize("foreign", [True, False])
def test_expired_or_foreign_port_snapshots_fail_terminally_before_remote_open(
    foreign: bool, workers: None
) -> None:
    first = output_client("healthy")
    port = first.ports()[0]
    second = output_client("healthy") if foreign else first
    if not foreign:
        second.ports()
    with pytest.raises(midi.ConnectError, match="snapshot"):
        second.connect(port)
    assert second.closed
    assert isinstance(second.worker_failure, midi.ConnectError)
    with pytest.raises(midi.StateError):
        second.ports()


@pytest.mark.parametrize(
    "payload",
    [
        b"\xf0}\x00\xff\xf7",
        bytearray(b"\xf0}\x00\xff\xf7"),
        memoryview(b"\xf0a}b\x00c\xffd\xf7e")[::2],
    ],
)
def test_worker_preserves_bytes_and_strided_buffers(
    payload: bytes | bytearray | memoryview, workers: None
) -> None:
    source = output_client("check_bytes")
    with source.connect(source.ports()[0]):
        source.send(payload)


def test_worker_preserves_all_ump_word_bits_on_send(workers: None) -> None:
    source = output_client("check_ump", encoding=midi.Encoding.Ump)
    with source.connect(source.ports()[0]):
        source.send(midi.UmpWords(words=[0x40903C00, 0xFFFFFFFF]))

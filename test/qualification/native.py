"""Opt-in MIDI 1.0 loopback; never select a pre-existing endpoint."""

import faulthandler
import os
import subprocess
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from pathlib import Path
from statistics import median, quantiles
from sys import argv, executable, platform
from threading import Event, get_ident
from time import perf_counter_ns, process_time_ns, sleep
from typing import cast
from uuid import uuid4

import pytest
from measure import emit, measure

from middy import _clients, _native, archive, events, messages, midi, routing


def _connect(name: str, *, channel: int | None = None) -> midi.Output:
    output = midi.Output(subprocess=False, channel=channel)
    (port,) = (p for p in output.ports() if p.name == name)
    return output.connect(port)


def _router(source: midi.Input) -> routing.Router:
    return routing.Router(
        routes=[
            routing.Route(
                name="notes",
                source=source.stream,
                destination="out",
                encoding=midi.Encoding.Midi1Bytes,
                channel=2,
                to_channel=4,
            )
        ]
    )


def _wait_for_routing(source: midi.Input, *, inline: bool = False) -> None:
    # Synchronize injection with the native handoff, even on a busy test host.
    deadline = perf_counter_ns() + 2_000_000_000
    connection = cast(_clients.Input, source)._input.connection
    assert connection is not None
    while (session := connection._routing) is None or (
        inline and not session._inline_active
    ):
        assert perf_counter_ns() < deadline
        sleep(0.001)


@pytest.mark.parametrize("follow", [False, True])
@pytest.mark.parametrize("channel", [None, 5])
def test_routing_remaps_tracks_cleanup_and_returns_the_input(
    follow: bool, channel: int | None
) -> None:
    origin, destination = (f"middy-route-{uuid4().hex}" for _ in range(2))
    with (
        midi.Input(channel=[1, 2]).create_virtual(origin) as source,
        midi.Input().create_virtual(destination) as sink,
        _connect(origin) as sender,
        midi.Output(port=destination, channel=channel).open()
        if follow
        else _connect(destination, channel=channel) as output,
        ThreadPoolExecutor(max_workers=1) as pool,
    ):
        cancel = events.Cancellation()
        run = pool.submit(
            source.forward_to,
            output,
            channel=2,
            to_channel=4,
            duration=4,
            cancel=cancel,
        )
        _wait_for_routing(source)
        sender.send(*(messages.NoteOn(60, channel=c) for c in (3, 1, 2)))
        expected_channel = channel or 4
        assert sink.receive(timeout=1) == messages.NoteOn(60, channel=expected_channel)
        cancel.cancel()
        report = run.result(timeout=2)
        assert report.confirmed == report.filtered == 1
        assert report.reason == "cancelled by caller"
        output.close()
        release = sink.receive(timeout=1)
        assert isinstance(release, messages.NoteOff)
        assert release.channel == expected_channel and release.note == 60
        sender.send(messages.NoteOff(60, channel=2))
        assert source.receive(timeout=1) == messages.NoteOff(60, channel=2)


@pytest.mark.parametrize("direct", [False, True])
def test_routing_batch_tracks_the_effective_output_channel(
    direct: bool, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("MIDDY_DISABLE_INLINE_FORWARD", "1")
    if direct:
        monkeypatch.setenv("MIDDY_EXPERIMENTAL_DIRECT_SEND", "1")
    else:
        monkeypatch.delenv("MIDDY_EXPERIMENTAL_DIRECT_SEND", raising=False)
    origin, destination = (f"middy-route-{uuid4().hex}" for _ in range(2))
    with (
        midi.Input(subprocess=False).create_virtual(origin) as source,
        midi.Input(subprocess=False).create_virtual(destination) as sink,
        _connect(origin) as sender,
        _connect(destination, channel=5) as output,
    ):
        # Queue both notes before the routing handoff to guarantee a batch.
        sender.send(messages.NoteOn(60, channel=2), messages.NoteOn(62, channel=3))
        connection = cast(_clients.Input, source)._input.connection
        assert connection is not None
        deadline = perf_counter_ns() + 2_000_000_000
        while connection._queue.qsize() != 2:
            assert perf_counter_ns() < deadline
            sleep(0.001)
        report = source.forward_to(output, to_channel=4, duration=0.25)
        assert report._batch_stats[1] == report.confirmed == 2
        assert report._inline_count == 0
        for note in (60, 62):
            assert sink.receive(timeout=1) == messages.NoteOn(note, channel=5)
        output.close()
        for note in (60, 62):
            assert sink.receive(timeout=1) == messages.NoteOff(note, channel=5)
        assert sink.receive(timeout=0) is None


@pytest.mark.skipif(platform != "darwin", reason="requires CoreMIDI virtual sources")
def test_native_routing_releases_only_notes_from_the_disconnected_source() -> None:
    first, second, destination = (f"middy-route-{uuid4().hex}" for _ in range(3))
    # Send through the raw connections so closing a keyboard cannot send its
    # own Note Off before the input sees the disconnect.
    with (
        closing(_native.Output(identity=first).create_virtual(first)) as first_keyboard,
        closing(
            _native.Output(identity=second).create_virtual(second)
        ) as second_keyboard,
        midi.Input(port=(first, second), subprocess=False).open() as source,
        midi.Input(subprocess=False).create_virtual(destination) as sink,
        _connect(destination, channel=5) as output,
        ThreadPoolExecutor(max_workers=1) as pool,
    ):
        cancel = events.Cancellation()
        run = pool.submit(
            source.forward_to, output, to_channel=4, duration=6, cancel=cancel
        )
        try:
            _wait_for_routing(source)
            first_keyboard.send(bytes.fromhex("91 3c 5a"))
            assert sink.receive(timeout=1) == messages.NoteOn(60, channel=5)
            second_keyboard.send(bytes.fromhex("91 3d 5a"))
            assert sink.receive(timeout=1) == messages.NoteOn(61, channel=5)

            first_keyboard.close()
            assert sink.receive(timeout=2) == messages.NoteOff(60, channel=5)

            second_keyboard.send(bytes.fromhex("81 3d 20"))
            assert sink.receive(timeout=1) == messages.NoteOff(
                61, velocity=32, channel=5
            )
        finally:
            cancel.cancel()

        report = run.result(timeout=2)
        assert report.confirmed == 3
        assert report.disconnections == report.recovery_sent == 1
        assert report.recovery_dropped == report.recovery_uncertain == 0
        assert sink.receive(timeout=0) is None


def test_routing_hands_back_admission_when_recording_starts(tmp_path: Path) -> None:
    origin, destination = (f"middy-route-{uuid4().hex}" for _ in range(2))
    with (
        midi.Input().create_virtual(origin) as source,
        midi.Input().create_virtual(destination) as sink,
        _connect(origin) as sender,
        _connect(destination) as output,
        ThreadPoolExecutor(max_workers=1) as pool,
    ):
        cancel = events.Cancellation()
        run = pool.submit(
            routing.run,
            _router(source),
            source,
            {"out": output},
            duration=4,
            cancel=cancel,
        )
        _wait_for_routing(source)
        sender.send(messages.NoteOn(60, channel=2))
        assert sink.receive(timeout=1) == messages.NoteOn(60, channel=4)
        source.start_recording(tmp_path / "routed.middy")
        sender.send(messages.NoteOff(60, channel=2))
        assert sink.receive(timeout=1) == messages.NoteOff(60, channel=4)
        cancel.cancel()
        assert run.result(timeout=2).confirmed == 2
        assert source.stop_recording().complete
        with archive.Reader(tmp_path / "routed.middy") as reader:
            assert [i for i in reader if isinstance(i, messages.Message)] == [
                messages.NoteOff(60, channel=2)
            ]


@pytest.mark.parametrize("native_handoff", [False, True])
def test_recording_uses_the_same_routing_batches_after_native_handoff(
    native_handoff: bool, monkeypatch: pytest.MonkeyPatch
) -> None:
    origin = f"middy-route-{uuid4().hex}"
    first = messages.ControlChange(channel=1, controller=7, value=1)
    short = messages.ControlChange(channel=1, controller=7, value=2)
    sysex = messages.SysEx(bytes.fromhex("7d 01 02"))
    tail = [short, short, sysex, short, short]
    batches: list[tuple[messages.Message, ...]] = []
    started = Event()
    resume = Event()
    sent = Event()

    def send(_output: midi.Output, *batch: messages.Message) -> None:
        batches.append(batch)
        if not started.is_set():
            started.set()
            assert resume.wait(2)
        if sum(map(len, batches)) == 1 + len(tail):
            sent.set()

    with (
        midi.Input().create_virtual(origin) as source,
        _connect(origin) as sender,
        ThreadPoolExecutor(max_workers=1) as pool,
    ):
        send_input = sender.send
        monkeypatch.setattr(_clients.Output, "send", send)
        monkeypatch.setattr(_clients.Output, "_send_strict", send)
        monkeypatch.setattr(
            _clients.Output, "open", lambda self: pytest.fail("unexpected output open")
        )
        output = midi.Output(subprocess=False, recover=False)
        connection = cast(_clients.Input, source)._input.connection
        assert connection is not None
        if not native_handoff:
            source.start_recording()
        # A cancellation token deliberately limits routing to one item at a time.
        run = pool.submit(source.forward_to, output, duration=1.5)
        try:
            if native_handoff:
                _wait_for_routing(source)
            # Keep the first delivery in flight until the recorded tail is
            # queued, so batching depends only on the handoff and message sizes.
            send_input(first)
            assert started.wait(2)
            if native_handoff:
                source.start_recording()
                assert connection._routing is None
            send_input(*tail)
            deadline = perf_counter_ns() + 2_000_000_000
            while connection._queue.qsize() != len(tail):
                assert perf_counter_ns() < deadline
                sleep(0.001)
            resume.set()
            assert sent.wait(2)
        finally:
            resume.set()
        assert run.result(timeout=2).confirmed == 1 + len(tail)
        assert batches == [(first,), (short, short), (sysex,), (short, short)]
        assert source.stop_recording().complete


def test_native_routing_does_not_start_while_public_input_is_closing() -> None:
    origin = f"middy-route-{uuid4().hex}"
    with (
        midi.Input().create_virtual(origin) as source,
        ThreadPoolExecutor(max_workers=1) as pool,
    ):
        client = cast(_clients.Input, source)
        connection = client._input.connection
        assert connection is not None
        with connection._close_lock:
            closing = pool.submit(source.close)
            deadline = perf_counter_ns() + 2_000_000_000
            while not source.closed:
                assert perf_counter_ns() < deadline
                sleep(0.001)
            assert not connection.closed
            assert client._start_routing() is None
        closing.result(timeout=2)


@pytest.mark.parametrize("channel", [None, 5])
def test_routing_preserves_clock_and_sysex_between_channel_messages(
    channel: int | None,
) -> None:
    origin, destination = (f"middy-route-{uuid4().hex}" for _ in range(2))
    with (
        midi.Input().create_virtual(origin) as source,
        midi.Input().create_virtual(destination) as sink,
        _connect(origin) as sender,
        _connect(destination, channel=channel) as output,
    ):
        clock = messages.TimingClock()
        sysex = messages.SysEx(bytes.fromhex("7d 01 02"))
        sender.send(messages.NoteOn(60), clock, sysex, messages.NoteOff(60))
        report = source.forward_to(output, to_channel=4, duration=0.5)
        assert report.confirmed == 4
        assert [sink.receive(timeout=1) for _ in range(4)] == [
            messages.NoteOn(60, channel=channel or 4),
            clock,
            sysex,
            messages.NoteOff(60, channel=channel or 4),
        ]


def _select_forwarding(inline: bool, monkeypatch: pytest.MonkeyPatch) -> None:
    if platform != "darwin" and not (
        platform == "linux" and os.getenv("MIDDY_TEST_ALSA_INLINE") == "1"
    ):
        pytest.skip("requires CoreMIDI or an inline-enabled ALSA build")
    monkeypatch.delenv("MIDDY_EXPERIMENTAL_DIRECT_SEND", raising=False)
    if inline:
        monkeypatch.delenv("MIDDY_DISABLE_INLINE_FORWARD", raising=False)
    else:
        monkeypatch.setenv("MIDDY_DISABLE_INLINE_FORWARD", "1")


@pytest.mark.parametrize("native", [False, True])
def test_forward_to_transform_runs_on_caller_and_cleans_up_after_failure(
    native: bool, monkeypatch: pytest.MonkeyPatch
) -> None:
    origin, destination = (f"middy-transform-{uuid4().hex}" for _ in range(2))
    if not native:
        monkeypatch.setattr(_clients.Input, "_start_routing", lambda self: None)
    with (
        midi.Input(subprocess=False).create_virtual(origin) as source,
        midi.Input().create_virtual(destination) as sink,
        _connect(origin) as sender,
        _connect(destination, channel=5) as output,
        ThreadPoolExecutor(max_workers=1) as pool,
    ):
        caller = get_ident()
        connection = cast(_clients.Input, source)._input.connection
        assert connection is not None
        failure = RuntimeError("transform failed")
        calls = []

        def transform(message: messages.Message) -> messages.Message | None:
            assert get_ident() == caller
            assert (connection._routing is not None) == native
            calls.append(message)
            if isinstance(message, messages.TimingClock):
                raise failure
            return message.transpose(7)

        def inject() -> None:
            if native:
                _wait_for_routing(source)
            sender.send(
                messages.NoteOn(60),
                messages.NoteOff(60, velocity=42),
                messages.NoteOn(62),
                messages.TimingClock(),
                messages.NoteOff(62),
            )

        sending = pool.submit(inject)
        with pytest.raises(routing.RoutingError) as caught:
            source.forward_to(output, transform=transform, duration=4, to_channel=4)
        sending.result()
        assert caught.value.__cause__ is failure
        assert len(calls) == 3
        report = caught.value.report
        assert report._inline_count == 0
        assert report.confirmed == 3 and report.recovery_sent == 1
        assert [sink.receive(timeout=1) for _ in range(4)] == [
            messages.NoteOn(67, channel=5),
            messages.NoteOff(67, velocity=42, channel=5),
            messages.NoteOn(69, channel=5),
            messages.NoteOff(69, channel=5),
        ]
        assert source.receive(timeout=1) == messages.NoteOff(62, channel=1)
        assert connection._routing is None


@pytest.mark.parametrize("inline", [False, True])
def test_forward_to_matches_ordinary_delivery_and_cleanup(
    inline: bool, monkeypatch: pytest.MonkeyPatch
) -> None:
    _select_forwarding(inline, monkeypatch)
    origin, destination = (f"middy-forward-{uuid4().hex}" for _ in range(2))
    origin_input = midi.Input(subprocess=False)
    with (
        midi.Output(subprocess=False).create_virtual(origin) as sender,
        midi.Input(subprocess=False).create_virtual(destination) as sink,
        origin_input.connect(
            next(p for p in origin_input.ports() if p.name == origin)
        ) as source,
        _connect(destination, channel=5) as output,
        ThreadPoolExecutor(max_workers=1) as pool,
    ):
        cancel = events.Cancellation()
        run = pool.submit(
            source.forward_to, output, to_channel=4, duration=5, cancel=cancel
        )
        _wait_for_routing(source, inline=inline)
        first = messages.NoteOn(60, channel=2)
        dump = messages.SysEx(bytes.fromhex("7d 01 02"))
        last = messages.NoteOn(61, channel=2)
        for sent, expected in (
            (first, messages.NoteOn(60, channel=5)),
            (dump, dump),
            (last, messages.NoteOn(61, channel=5)),
        ):
            sender.send(sent)
            assert sink.receive(timeout=1) == expected

        cancel.cancel()
        report = run.result(timeout=2)
        assert report._inline_count == int(inline)
        assert report.received == report.admitted == report.confirmed == 3
        assert report.reason == "cancelled by caller"
        assert report.pending == report.dropped == 0
        assert report.uncertain_delivery is None

        output.close()
        for note in (60, 61):
            release = sink.receive(timeout=1)
            assert isinstance(release, messages.NoteOff)
            assert release.note == note and release.channel == 5
        assert sink.receive(timeout=0) is None
        sender.send(messages.NoteOff(61, channel=2))
        assert source.receive(timeout=1) == messages.NoteOff(61, channel=2)


@pytest.mark.parametrize("inline", [False, True, True, False])
def test_forward_to_midi_clock(inline: bool, monkeypatch: pytest.MonkeyPatch) -> None:
    """Measure send through receive, including both virtual hops, at 120 BPM."""
    _select_forwarding(inline, monkeypatch)
    origin, destination = (f"middy-clock-{uuid4().hex}" for _ in range(2))
    client = midi.Input(subprocess=False)
    tick = messages.TimingClock()
    latencies = []
    with (
        midi.Output(subprocess=False).create_virtual(origin) as sender,
        midi.Input(subprocess=False).create_virtual(destination) as sink,
        client.connect(next(p for p in client.ports() if p.name == origin)) as source,
        _connect(destination) as output,
        ThreadPoolExecutor(max_workers=1) as pool,
    ):
        cancel = events.Cancellation()
        run = pool.submit(source.forward_to, output, duration=20, cancel=cancel)
        try:
            _wait_for_routing(source, inline=inline)
            start = perf_counter_ns()
            for i in range(480):
                due = start + i * 1_000_000_000 // 48
                sleep(max(0, due - perf_counter_ns()) / 1e9)
                sent = perf_counter_ns()
                sender.send(tick)
                received = sink.receive(timeout=1)
                latencies.append((perf_counter_ns() - sent) / 1000)
                assert received == tick
        finally:
            cancel.cancel()
        report = run.result(timeout=2)
        assert report.confirmed == report.received == len(latencies)
        assert report._inline_count == (len(latencies) if inline else 0)
        assert report.dropped == report.pending == 0
        assert report.uncertain_delivery is None
        assert sink.receive(timeout=0) is None
    percentiles = quantiles(latencies, n=100, method="inclusive")
    emit(
        "forward_to_clock",
        inline=inline,
        ticks=len(latencies),
        median_us=median(latencies),
        p95_us=percentiles[94],
        p99_us=percentiles[98],
        max_us=max(latencies),
    )


@pytest.mark.parametrize("mode", ["ordinary", "inline"])
@pytest.mark.parametrize(
    "stop", ["cancel", "input-close", "output-close", "disconnect"]
)
def test_forward_to_lifecycle_stress(
    mode: str, stop: str, monkeypatch: pytest.MonkeyPatch
) -> None:
    _select_forwarding(mode == "inline", monkeypatch)
    # Driver disposal or Python thread teardown can block indefinitely.
    try:
        result = subprocess.run(
            [executable, str(Path(__file__).resolve()), mode, stop],
            capture_output=True,
            text=True,
            timeout=30,
        )
    except subprocess.TimeoutExpired as error:
        pytest.fail(
            f"{stop} ({mode}) exceeded 30 seconds\n{error.stdout}\n{error.stderr}"
        )
    assert result.returncode == 0, result.stdout + result.stderr


def _forward_to_lifecycle_worker(inline: bool, stop: str) -> None:
    origin, destination = (f"middy-lifecycle-{uuid4().hex}" for _ in range(2))
    note = messages.NoteOn(60, channel=2)
    probe = messages.ControlChange(channel=2, controller=7, value=127)

    with midi.Input(subprocess=False).create_virtual(destination) as sink:
        for iteration in range(12):
            print(f"{stop}: iteration {iteration + 1}", flush=True)
            origin_input = midi.Input(subprocess=False)
            with (
                midi.Output(subprocess=False).create_virtual(origin) as sender,
                origin_input.connect(
                    next(p for p in origin_input.ports() if p.name == origin)
                ) as source,
                _connect(destination) as output,
                ThreadPoolExecutor(max_workers=1) as pool,
            ):
                cancel = events.Cancellation()
                run = pool.submit(
                    source.forward_to,
                    output,
                    to_channel=4,
                    duration=4,
                    cancel=cancel,
                )
                _wait_for_routing(source, inline=inline)
                first = probe if stop == "disconnect" else note
                sender.send(first)
                assert sink.receive(timeout=1) == first.replace(channel=4)

                if stop == "input-close":
                    source.close()
                    with pytest.raises(
                        routing.RoutingError, match="input is closed"
                    ) as caught:
                        run.result(timeout=2)
                    assert isinstance(caught.value.__cause__, midi.StateError)
                    assert caught.value.report.confirmed == 1
                elif stop == "output-close":
                    output.close()
                    sender.send(probe)
                    with pytest.raises(
                        routing.RoutingError, match="output is closed"
                    ) as caught:
                        run.result(timeout=2)
                    assert isinstance(
                        caught.value.__cause__, (events.PlaybackError, midi.StateError)
                    )
                    assert caught.value.report.confirmed == 1
                elif stop == "disconnect":
                    sender.close()
                    assert not any(
                        p.name == origin for p in midi.Input(subprocess=False).ports()
                    )
                    cancel.cancel()
                    report = run.result(timeout=2)
                    assert report.reason == "cancelled by caller"
                    assert report.confirmed == 1
                    assert report._inline_count == int(inline)
                else:
                    burst = [
                        messages.ControlChange(channel=2, controller=7, value=n)
                        for n in range(8)
                    ]
                    sender.send(*burst)
                    cancel.cancel()
                    report = run.result(timeout=2)
                    assert report.reason == "cancelled by caller"
                    assert report.dropped == 0 and report.uncertain_delivery is None
                    assert 1 <= report.confirmed <= 1 + len(burst)
                    assert report._inline_count == (report.confirmed if inline else 0)
                    for item in burst[: report.confirmed - 1]:
                        assert sink.receive(timeout=1) == item.replace(channel=4)

                output.close()
                if stop != "disconnect":
                    release = sink.receive(timeout=1)
                    assert isinstance(release, messages.NoteOff)
                    assert release.note == note.note and release.channel == 4
                assert sink.receive(timeout=0) is None

                if stop in ("cancel", "output-close"):
                    sender.send(probe)
                    for _ in range(9):
                        if source.receive(timeout=1) == probe:
                            break
                    else:
                        pytest.fail(
                            "the input did not receive after forwarding stopped"
                        )
                    assert sink.receive(timeout=0) is None


def test_routing_leaves_the_unread_tail_when_output_is_closed() -> None:
    origin, destination = (f"middy-route-{uuid4().hex}" for _ in range(2))
    with (
        midi.Input().create_virtual(origin) as source,
        midi.Input().create_virtual(destination) as sink,
        _connect(origin) as sender,
        _connect(destination) as output,
    ):
        router = _router(source)
        sender.send(messages.NoteOn(60, channel=2), messages.NoteOff(60, channel=2))
        connection = cast(_clients.Input, source)._input.connection
        assert connection is not None
        deadline = perf_counter_ns() + 2_000_000_000
        while connection._queue.qsize() != 2:
            assert perf_counter_ns() < deadline
            sleep(0.001)
        output.close()
        with pytest.raises(routing.RoutingError) as caught:
            routing.run(
                router,
                source,
                {"out": output},
                duration=1,
                cancel=events.Cancellation(),
            )
        assert isinstance(caught.value.__cause__, events.PlaybackError)
        report = router.snapshot()
        assert report.stopped and report.pending == 1
        assert report.confirmed == 0 and report.uncertain_delivery is None
        assert sink.receive(timeout=0) is None
        assert source.receive(timeout=0) == messages.NoteOff(60, channel=2)


def test_routing_stops_on_native_packet_loss() -> None:
    origin, destination = (f"middy-route-{uuid4().hex}" for _ in range(2))
    with (
        midi.Input(receive_byte_limit=2).create_virtual(origin) as source,
        midi.Input().create_virtual(destination) as sink,
        _connect(origin) as sender,
        _connect(destination) as output,
        ThreadPoolExecutor(max_workers=1) as pool,
    ):
        router = _router(source)
        run = pool.submit(routing.run, router, source, {"out": output}, duration=4)
        _wait_for_routing(source)
        sender.send(messages.NoteOn(60, channel=2))
        report = run.result(timeout=2)
        assert report.stopped and report.confirmed == 0
        assert source.dropped_packets == 1
        assert sink.receive(timeout=0) is None
        loss = source.receive(timeout=0)
        assert isinstance(loss, events.StreamDiagnostic) and loss.lost == 1


def test_callback_throughput() -> None:
    name = f"middy-callback-{uuid4().hex}"
    batch = [
        messages.ControlChange(channel=1, controller=7, value=i) for i in range(128)
    ]
    received: list[object] = []
    done = Event()

    def collect(item: object) -> None:
        received.append(item)
        if len(received) == len(batch):
            done.set()

    with midi.Input(subprocess=False).create_virtual(name, collect):
        sender = midi.Output(subprocess=False)
        (port,) = (p for p in sender.ports() if p.name == name)
        with sender.connect(port) as output:

            def roundtrip() -> None:
                received.clear()
                done.clear()
                output.send(batch)
                assert done.wait(2)
                assert received == batch

            measure("python_callback_loopback", len(batch), roundtrip)


@pytest.mark.parametrize(
    "run_in_subprocess", [False, True], ids=["in_process", "isolated"]
)
def test_roundtrip(run_in_subprocess: bool, tmp_path: Path) -> None:
    name = f"middy-qualification-{uuid4().hex}"
    start = perf_counter_ns()
    with midi.Input(subprocess=run_in_subprocess).create_virtual(name) as receiver:
        sender = midi.Output(subprocess=run_in_subprocess)
        matches = [p for p in sender.ports() if p.name == name]
        assert len(matches) == 1, "test-owned endpoint was not discovered uniquely"
        with sender.connect(matches[0]) as output:
            opened_ns = perf_counter_ns() - start
            cpu = process_time_ns()
            idle = perf_counter_ns()
            sleep(0.5)
            emit(
                "native_idle",
                subprocess=run_in_subprocess,
                open_wall_ns=opened_ns,
                wall_ns=perf_counter_ns() - idle,
                parent_cpu_ns=process_time_ns() - cpu,
                child_cpu_measured=False,
            )
            samples = []
            receiver.start_recording(tmp_path / "loopback.middy")
            for n in range(256):
                value = messages.ControlChange(channel=1, controller=7, value=n % 128)
                start = perf_counter_ns()
                output.send(value)
                received = receiver.receive(timeout=2)
                assert isinstance(received, messages.Message), received
                assert received == value
                samples.append(perf_counter_ns() - start)
            report = receiver.stop_recording()
            assert report.complete and report.gap_records == 0, report.failure
            reader = archive.Reader(tmp_path / "loopback.middy")
            try:
                assert sum(isinstance(e, messages.Message) for e in reader) == 256
                assert reader.complete
            finally:
                reader.close()
            emit(
                "native_roundtrip",
                subprocess=run_in_subprocess,
                count=256,
                median_ns=median(samples),
                p95_ns=quantiles(samples, n=100)[94],
                max_ns=max(samples),
                samples_ns=samples,
                timing=(
                    "host send entry to typed receive return; "
                    "includes recording admission"
                ),
            )


if __name__ == "__main__":
    faulthandler.enable()
    faulthandler.dump_traceback_later(25)
    _forward_to_lifecycle_worker(argv[1] == "inline", argv[2])

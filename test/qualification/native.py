"""Opt-in MIDI 1.0 loopback; never select a pre-existing endpoint."""

from pathlib import Path
from statistics import median, quantiles
from threading import Event
from time import perf_counter_ns, process_time_ns, sleep
from uuid import uuid4

import pytest
from measure import emit, measure

from middy import archive, messages, midi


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

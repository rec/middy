"""Separate stream allocation costs and time each layer of a live send."""

import sys
from contextlib import ExitStack
from statistics import median
from time import perf_counter_ns

from middy import NoteOn, Output, midi1

from live_instrument import Instrument
from live_ports import open_output
from live_workloads import _cpu_load


def measure_stream() -> None:
    # Time list destruction separately from materialization.
    for batch, parts in ((1024, 1), (2048, 1), (16384, 1), (16384, 16)):
        data = b"\x90\x3c\x64" * (batch // parts)
        decoder = midi1.Decoder()
        build = []
        release = []
        for _ in range(100):
            start = perf_counter_ns()
            items = [decoder.feed(data) for _ in range(parts)]
            end = perf_counter_ns()
            assert len(items[-1]) == batch // parts
            del items
            release.append((perf_counter_ns() - end) / batch)
            build.append((end - start) / batch)
        print(
            batch,
            "notes in",
            parts,
            "lists",
            round(median(build), 1),
            "ns to decode per note",
            round(median(release), 1),
            "ns to release per note",
        )


def measure() -> None:
    with ExitStack() as stack:
        sink = stack.enter_context(Instrument())
        output = open_output(stack, "Middy", sink.destination)
        assert isinstance(output, Output)
        # This diagnostic intentionally times layers outside the public stubs.
        connection = output._session.connection  # ty: ignore[missing-attribute]
        assert connection is not None
        native = connection._native
        assert native is not None
        note = NoteOn(60, 100, channel=1)
        packet = b"\x90\x3c\x64"
        for condition, interval in (
            (None, 0.005),
            ("python_cpu", 0.005),
            ("python_cpu", 0.001),
        ):
            sys.setswitchinterval(interval)
            for name, send in (
                ("native", lambda: native.send(packet)),
                ("connection", lambda: connection._send(packet)),
                ("raw", lambda: output.send(packet)),
                ("typed", lambda: output.send(note)),
            ):
                samples = []
                with _cpu_load(condition):
                    for _ in range(128):
                        start = perf_counter_ns()
                        send()
                        samples.append((perf_counter_ns() - start) / 1000)
                sink.wait(len(samples))
                assert [p for _, p in sink.drain()] == [packet] * len(samples)
                print(
                    condition,
                    interval,
                    name,
                    round(median(samples), 1),
                    "us median",
                    round(sum(samples) / len(samples), 1),
                    "us mean",
                    flush=True,
                )


if __name__ == "__main__":
    original = sys.getswitchinterval()
    try:
        measure_stream()
        measure()
    finally:
        sys.setswitchinterval(original)

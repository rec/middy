"""Compare Middy's public forwarding paths on disposable CoreMIDI ports."""

import json
import os
import platform
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from importlib.metadata import version
from itertools import islice
from pathlib import Path
from time import monotonic_ns
from typing import Literal

import tyro
from middy import midi, routing
from pydantic import BaseModel, Field

from compare_send import DIRECT_ENV, sequence_error
from live_instrument import INSTRUMENT, ROOT, Arrival, Instrument, Transmission
from live_metrics import payload, timing_row
from live_ports import open_output


class Options(BaseModel, frozen=True):
    trials: int = Field(default=1, gt=0)
    workload: Literal["all", "low", "sustained"] = "all"
    output_directory: Path = ROOT / "target/benchmark"


def main(options: Options) -> None:
    if sys.platform != "darwin":
        sys.exit("The forwarding comparison requires macOS and CoreMIDI")
    if not INSTRUMENT.is_file():
        sys.exit(f"Build the native benchmark instrument at {INSTRUMENT} first")

    metadata = {
        "platform": platform.platform(),
        "python": platform.python_version(),
        "middy": version("middy"),
    }
    rows = []
    failures = 0
    print(
        "Workload     Path          Offered/s Delivered/s   p50 µs   p95 µs"
        "   p99 µs   Max µs  By source end  Drain ms"
    )
    for trial in range(1, options.trials + 1):
        for index, (workload, (count, interval_ns)) in enumerate(WORKLOADS.items()):
            if options.workload not in ("all", workload):
                continue
            paths = PATHS if (trial + index) % 2 else PATHS[::-1]
            for path in paths:
                row = _trial(path, count, interval_ns)
                error = sequence_error(row, count)
                failures += error is not None
                rows.append(
                    {
                        **metadata,
                        **row,
                        "trial": trial,
                        "workload": workload,
                        "path": path,
                        "sequence_valid": error is None,
                    }
                )
                if error is not None:
                    print(f"{workload} {path}: {error}", file=sys.stderr, flush=True)
                else:
                    _print_row(workload, path, row)

    options.output_directory.mkdir(parents=True, exist_ok=True)
    destination = options.output_directory / "forwarding-python.json"
    destination.write_text(json.dumps(rows, indent=2, allow_nan=False) + "\n")
    print(destination)
    if failures:
        sys.exit(f"{failures} forwarding trials failed")


def _trial(path: str, count: int, interval_ns: int) -> dict[str, object]:
    env = os.environ.copy()
    env.pop(DIRECT_ENV, None)
    if path == "direct":
        env[DIRECT_ENV] = "1"
    try:
        child = subprocess.run(
            [sys.executable, __file__, "--child", path, str(count), str(interval_ns)],
            cwd=ROOT,
            env=env,
            capture_output=True,
            text=True,
            timeout=20,
            check=True,
        )
        return json.loads(child.stdout)
    except subprocess.CalledProcessError as error:
        return {"error": error.stderr.strip() or str(error)}
    except (subprocess.TimeoutExpired, json.JSONDecodeError) as error:
        return {"error": str(error)}


def _measure(path: str, count: int, interval_ns: int) -> dict[str, object]:
    with ExitStack() as stack:
        instrument = stack.enter_context(Instrument())
        source = midi.Input(
            backend=midi.Backend.CoreMidi, packet_limit=262_144, event_limit=262_144
        )
        [port] = [p for p in source.ports() if p.name == instrument.source]
        stack.enter_context(source.connect(port))
        output = open_output(stack, "Middy", instrument.destination)
        assert isinstance(output, midi.Output)
        executor = stack.enter_context(ThreadPoolExecutor(max_workers=1))
        capture = executor.submit(_capture, instrument, count, interval_ns)

        details: dict[str, object] = {}
        if path == "routing":
            route = routing.Route(
                name="forward",
                source=source.stream,
                destination="sink",
                encoding=midi.Encoding.Midi1Bytes,
            )
            report = routing.run(
                routing.Router(routes=[route]),
                source,
                {"sink": output},
                duration=1 if interval_ns == 2_000_000 else 6,
            )
            if report.confirmed != count or report.uncertain_delivery is not None:
                details["error"] = (
                    f"Routing confirmed {report.confirmed}/{count}: {report.reason}"
                )
        elif path.startswith("batch-"):
            forwarded = batches = max_batch = 0
            for group in source.batches(int(path.removeprefix("batch-"))):
                output.send(*group)
                forwarded += len(group)
                batches += 1
                max_batch = max(max_batch, len(group))
                if forwarded >= count:
                    break
            details.update(batch_count=batches, max_batch=max_batch)
        else:
            for message in islice(source, count):
                output.send(message)

        sent, arrivals = capture.result()
        if source.dropped_packets:
            details["error"] = f"Input dropped {source.dropped_packets} packets"
    expected = [payload(n, "mixed") for n in range(count)]
    return {**timing_row(expected, arrivals, sent, throughput=True), **details}


def _capture(
    instrument: Instrument,
    count: int,
    interval_ns: int,
) -> tuple[list[Transmission], list[Arrival]]:
    instrument.schedule(
        count,
        interval_ns,
        monotonic_ns() + 25_000_000,
        "mixed",
        defer_trace=True,
    )
    instrument.wait(count, timeout=8)
    return instrument.sent(deferred=True), instrument.drain()


def _print_row(workload: str, path: str, row: dict[str, object]) -> None:
    def metric(key: str, width: int, digits: int = 0) -> str:
        value = row.get(key)
        if isinstance(value, (float, int)):
            return f"{value:{width},.{digits}f}"
        return "-".rjust(width)

    print(
        f"{workload:12} {path:12} {metric('offered_events_s', 10)}"
        f" {metric('delivered_events_s', 11)} {metric('p50', 8, 1)}"
        f" {metric('p95', 8, 1)} {metric('p99', 8, 1)} {metric('max', 8, 1)}"
        f" {metric('delivered_by_source_end', 14)} {metric('drain_ms', 9, 2)}",
        flush=True,
    )


WORKLOADS = {"low": (256, 2_000_000), "sustained": (200_000, 10_000)}
PATHS = (
    "individual",
    "batch-8",
    "batch-16",
    "batch-32",
    "batch-64",
    "batch-128",
    "routing",
    "direct",
)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--child"]:
        _, _, path, count, interval = sys.argv
        print(json.dumps(_measure(path, int(count), int(interval)), allow_nan=False))
    else:
        main(tyro.cli(Options))

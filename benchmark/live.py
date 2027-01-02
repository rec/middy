"""Compare live Python MIDI workloads with an independent CoreMIDI instrument."""

import json
import os
import platform
import random
import subprocess
import sys
from fnmatch import fnmatchcase
from importlib.metadata import version
from pathlib import Path
from time import monotonic_ns, process_time_ns

from pydantic import BaseModel

from live_instrument import INSTRUMENT, ROOT
from live_workloads import Case, run

PYTHON_PATHS = (("Middy", "typed"), ("Mido", "typed"), ("python-rtmidi", "raw"))
RAW_PATHS = (("Middy", "raw"), ("python-rtmidi", "raw"), ("CoreMIDI", "raw"))
ALL_PATHS = (*PYTHON_PATHS, ("Middy", "raw"), ("CoreMIDI", "raw"))
DESTINATION = ROOT / "target/benchmark/live.json"


class Options(BaseModel, frozen=True):
    follow_output: bool = False  # Exercise Middy's named output and reconnection.
    quick: bool = False  # Use shorter trials for the same set of workloads.
    seed: int = 20261222  # Seed for the randomized trial order.
    only: str = "*"  # Match library/workload/mode/condition with a shell glob.


def cases(quick: bool) -> list[Case]:
    sample_count = 64 if quick else 256
    cases = []
    for library, mode in (*PYTHON_PATHS, ("Middy", "raw")):
        for workload, interval in (("input_rate", 10_000), ("output_rate", 0)):
            cases.append(
                Case(
                    library=library,
                    mode=mode,
                    workload=workload,
                    count=16_384,
                    interval_ns=interval,
                )
            )
        if mode == "typed":
            for condition in ("individual", "drain"):
                cases.append(
                    Case(
                        library=library,
                        mode=mode,
                        workload="sustained",
                        condition=condition,
                        count=200_000,
                        interval_ns=10_000,
                        rate_hz=100_000,
                    )
                )
            for interval in (10_000, 0):
                cases.append(
                    Case(
                        library=library,
                        mode=mode,
                        workload="batch_forward",
                        count=16_384,
                        interval_ns=interval,
                        rate_hz=100_000 if interval else None,
                    )
                )
        for workload in ("input_callback", "output_latency"):
            cases.append(
                Case(
                    library=library,
                    mode=mode,
                    workload=workload,
                    count=sample_count,
                    interval_ns=2_000_000,
                )
            )
    for library, mode in RAW_PATHS:
        cases.append(
            Case(
                library=library,
                mode=mode,
                workload="passthrough_raw",
                count=sample_count,
                interval_ns=2_000_000,
            )
        )
    for library, mode in PYTHON_PATHS:
        if mode == "typed":
            cases.append(
                Case(
                    library=library,
                    mode=mode,
                    workload="passthrough_typed",
                    count=sample_count,
                    interval_ns=2_000_000,
                )
            )
        cases.extend(
            [
                Case(
                    library=library,
                    mode=mode,
                    workload="transpose",
                    count=min(sample_count, 112),
                    interval_ns=2_000_000,
                ),
                Case(
                    library=library,
                    mode=mode,
                    workload="controller_processing",
                    count=sample_count,
                    interval_ns=2_000_000,
                ),
            ]
        )
    for library, mode in ALL_PATHS:
        for rate in (10, 100, 1_000, 10_000, 30_000, 40_000, 60_000, 100_000, None):
            if rate is None:
                count = 8_000 if quick else 16_384
            elif rate == 10:
                count = 5 if quick else 25
            else:
                count = min(16_384, max(24, int(rate * (0.25 if quick else 2))))
            cases.append(
                Case(
                    library=library,
                    mode=mode,
                    workload="rate_sweep",
                    count=count,
                    rate_hz=rate,
                    interval_ns=round(1e9 / rate) if rate else 0,
                )
            )
        for delay in (1, 5, 10, 20):
            cases.append(
                Case(
                    library=library,
                    mode=mode,
                    workload="interval_jitter",
                    count=24 if quick else 120,
                    interval_ms=delay,
                    interval_ns=delay * 1_000_000,
                )
            )
        for tempo in (60, 120, 180, 240):
            cases.append(
                Case(
                    library=library,
                    mode=mode,
                    workload="midi_clock",
                    count=24 if quick else 120,
                    bpm=tempo,
                    interval_ns=round(60e9 / (tempo * 24)),
                )
            )
    for library, mode in PYTHON_PATHS:
        for size in (2, 4, 8, 16, 32, 64):
            for chord_mode in (
                ("scalar", "splat", "list", "chord")
                if library == "Middy"
                else ("scalar",)
            ):
                cases.append(
                    Case(
                        library=library,
                        mode=chord_mode,
                        workload="chord_spread",
                        count=6 if quick else 36,
                        chord_size=size,
                    )
                )
        for condition in (
            "idle",
            "python_cpu",
            "allocation",
            "native_cpu",
            "multi_input",
            "multi_output",
        ):
            cases.append(
                Case(
                    library=library,
                    mode=mode,
                    workload="load",
                    count=sample_count,
                    condition=condition,
                    interval_ns=2_000_000,
                )
            )
        for stall in (10, 100, 1000):
            cases.append(
                Case(
                    library=library,
                    mode=mode,
                    workload="load",
                    count=stall + (100 if quick else 350),
                    condition="consumer_stall",
                    stall_ms=stall,
                    interval_ns=1_000_000,
                )
            )
    for condition in ("recording", "subprocess"):
        cases.append(
            Case(
                library="Middy",
                workload="load",
                count=sample_count,
                condition=condition,
                interval_ns=2_000_000,
            )
        )
    for library in ("Middy", "Mido"):
        cases.append(Case(library=library, workload="timed_smf_playback", count=0))
    return cases


def main(options: Options) -> None:
    if sys.platform != "darwin":
        sys.exit("The live benchmark requires macOS and CoreMIDI")
    if not INSTRUMENT.is_file():
        sys.exit(f"Build the native benchmark instrument at {INSTRUMENT} first")
    DESTINATION.parent.mkdir(parents=True, exist_ok=True)
    selected = [c for c in cases(options.quick) if fnmatchcase(_name(c), options.only)]
    if not selected:
        sys.exit(f"No live benchmark cases match {options.only!r}")
    trials = [
        (case, n) for case in selected for n in range(1, 2 if options.quick else 4)
    ]
    random.Random(options.seed).shuffle(trials)
    rows = []
    failures = 0
    preset = "quick" if options.quick else "full"
    metadata = {
        "follow_output": options.follow_output,
        "platform": platform.platform(),
        "python": platform.python_version(),
        "versions": {
            name: version(name) for name in ("middy", "mido", "python-rtmidi")
        },
    }
    for number, (case, trial) in enumerate(trials, 1):
        print(f"[{number}/{len(trials)}] {_name(case)}", file=sys.stderr, flush=True)
        details = case.model_dump(exclude_none=True, exclude={"count"})
        if case.workload == "rate_sweep":
            details["rate_hz"] = case.rate_hz
        try:
            child = subprocess.run(
                [
                    sys.executable,
                    str(Path(__file__).resolve()),
                    "--child",
                    case.model_dump_json(),
                    preset,
                ],
                cwd=ROOT,
                env={
                    **os.environ,
                    "MIDDY_BENCH_FOLLOW_OUTPUT": str(int(options.follow_output)),
                },
                capture_output=True,
                text=True,
                timeout=40,
                check=True,
            )
            row = json.loads(child.stdout)
        except (subprocess.SubprocessError, json.JSONDecodeError) as error:
            if isinstance(error, subprocess.CalledProcessError):
                print(error.stderr.strip(), file=sys.stderr)
                reason = next(
                    (
                        line.strip(" |")
                        for line in reversed(error.stderr.splitlines())
                        if ": " in line
                    ),
                    str(error),
                )
            else:
                reason = str(error)
            row = {"error": reason, "unit": None, "value": None}
            failures += 1
        rows.append(
            {
                **details,
                **row,
                **metadata,
                "preset": preset,
                "trial": trial,
                "seed": options.seed,
            }
        )
    destination = (
        DESTINATION
        if options.only == "*"
        else DESTINATION.with_name("live-selected.json")
    )
    pending = destination.with_suffix(".json.tmp")
    pending.write_text(json.dumps(rows, indent=2, allow_nan=False) + "\n")
    pending.replace(destination)
    print(destination)
    if failures:
        sys.exit(f"{failures} live benchmark trials failed")


def _name(case: Case) -> str:
    return f"{case.library}/{case.workload}/{case.mode}/{case.condition or '-'}"


def _child(case_json: str, preset: str) -> None:
    case = Case.model_validate_json(case_json)
    start = monotonic_ns()
    cpu = process_time_ns()
    row = run(case, quick=preset == "quick")
    print(
        json.dumps(
            {
                **row,
                "cpu_ns": process_time_ns() - cpu,
                "wall_ns": monotonic_ns() - start,
            }
        )
    )


if __name__ == "__main__":
    if sys.argv[1:2] == ["--child"]:
        _child(sys.argv[2], sys.argv[3])
    else:
        import tyro

        main(tyro.cli(Options))

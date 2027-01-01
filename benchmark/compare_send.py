"""Compare worker and experimental direct sends using the same installed build."""

import json
import os
import platform
import subprocess
import sys
from collections.abc import Iterator
from importlib.metadata import version
from pathlib import Path
from statistics import median

import tyro
from pydantic import BaseModel

from live import cases
from live_instrument import INSTRUMENT, ROOT
from live_workloads import Case


class Options(BaseModel, frozen=True):
    output_directory: Path = ROOT / "target/benchmark"


def comparison_cases() -> list[Case]:
    available = {
        (c.workload, c.mode, c.condition, c.rate_hz): c
        for c in cases(quick=False)
        if c.library == "Middy"
    }
    return [available[key] for key in WORKLOADS]


def trials(selected: list[Case]) -> Iterator[tuple[Case, int, int, str]]:
    for index, case in enumerate(selected):
        for trial in range(1, TRIAL_COUNT + 1):
            order = PATHS if (index + trial) % 2 else PATHS[::-1]
            for position, path in enumerate(order, 1):
                yield case, trial, position, path


def run_trial(case: Case, path: str) -> dict[str, object]:
    env = os.environ.copy()
    env.pop(DIRECT_ENV, None)
    if path == "direct":
        env[DIRECT_ENV] = "1"
    try:
        child = subprocess.run(
            [
                sys.executable,
                str(Path(__file__).with_name("live.py")),
                "--child",
                case.model_dump_json(),
                "full",
            ],
            cwd=ROOT,
            env=env,
            capture_output=True,
            text=True,
            timeout=40,
            check=True,
        )
        return json.loads(child.stdout)
    except subprocess.CalledProcessError as error:
        return {"error": error.stderr.strip() or str(error)}
    except (subprocess.TimeoutExpired, json.JSONDecodeError) as error:
        return {"error": str(error)}


def sequence_error(
    row: dict[str, object], count: int, *, repeated: bool = False
) -> str | None:
    if "error" in row:
        return str(row["error"])
    if (
        row.get("sequence_verified") is (not repeated)
        and row.get("expected") == count
        and row.get("received") == count
        and all(row.get(key) == 0 for key in SEQUENCE_ERRORS)
    ):
        return None
    counts = ("expected", "received", *SEQUENCE_ERRORS, "sequence_verified")
    return f"Expected {count} ordered events, " + ", ".join(
        f"{key}={row.get(key)}" for key in counts
    )


def main(options: Options) -> None:
    if sys.platform != "darwin":
        sys.exit("The send comparison requires macOS and CoreMIDI")
    if not INSTRUMENT.is_file():
        sys.exit(f"Build the native benchmark instrument at {INSTRUMENT} first")

    selected = comparison_cases()
    outputs = options.output_directory
    outputs.mkdir(parents=True, exist_ok=True)
    metadata = {
        "platform": platform.platform(),
        "python": platform.python_version(),
        "versions": {"middy": version("middy")},
        "preset": "full",
    }
    results: dict[str, list[dict[str, object]]] = {path: [] for path in PATHS}
    total = len(selected) * TRIAL_COUNT * len(PATHS)
    failures = 0
    for number, (case, trial, position, path) in enumerate(trials(selected), 1):
        label = f"{_name(case)} {path} trial {trial}"
        print(f"[{number}/{total}] {label}", file=sys.stderr, flush=True)
        row = run_trial(case, path)
        error = sequence_error(row, case.count)
        if error is not None:
            failures += 1
            print(f"{label}: {error}", file=sys.stderr, flush=True)
        results[path].append(
            {
                **case.model_dump(),
                **row,
                **metadata,
                "send_path": path,
                "trial": trial,
                "pair_position": position,
                "sequence_valid": error is None,
            }
        )

    for path, rows in results.items():
        destination = outputs / f"send-{path}.json"
        pending = destination.with_suffix(".json.tmp")
        pending.write_text(json.dumps(rows, indent=2, allow_nan=False) + "\n")
        pending.replace(destination)
        print(destination)
    _print_summary(selected, results)
    if failures:
        sys.exit(f"{failures} send comparison trials failed")


def _name(case: Case) -> str:
    rate = f"{case.rate_hz}/s" if case.rate_hz is not None else "unpaced"
    detail = rate if case.workload == "rate_sweep" else case.condition
    return "/".join(part for part in (case.workload, case.mode, detail) if part)


def _print_summary(
    selected: list[Case], results: dict[str, list[dict[str, object]]]
) -> None:
    print("Medians across valid trials. Latencies are in µs.")
    print("By end counts events delivered by the last source event.")
    print(
        f"{'Workload':29} {'Path':>6} {'Offered/s':>10} {'Delivered/s':>12}"
        f" {'p50':>10} {'p95':>10} {'p99':>10} {'Max':>10}"
        f" {'By end':>9} {'Drain ms':>9} {'CPU ms':>9} {'Valid':>5}"
    )
    for index, case in enumerate(selected):
        for path, rows in results.items():
            start = index * TRIAL_COUNT
            trials = rows[start : start + TRIAL_COUNT]
            group = [r for r in trials if r["sequence_valid"] is True]
            latencies = [
                _median(group, metric) for metric in ("p50", "p95", "p99", "max")
            ]
            print(
                f"{_name(case):29} {path:>6} "
                f"{_median(group, 'offered_events_s', digits=0):>10} "
                f"{_median(group, 'delivered_events_s', digits=0):>12}"
                f"{''.join(f' {n:>10}' for n in latencies)} "
                f"{_median(group, 'delivered_by_source_end', digits=0):>9} "
                f"{_median(group, 'drain_ms'):>9} "
                f"{_median(group, 'cpu_ns', scale=1e6):>9} "
                f"{f'{len(group)}/{len(trials)}':>5}"
            )


def _median(
    rows: list[dict[str, object]],
    key: str,
    *,
    scale: float = 1,
    digits: int = 1,
) -> str:
    values = [v for r in rows if isinstance(v := r.get(key), (int, float))]
    return f"{median(values) / scale:,.{digits}f}" if values else "-"


DIRECT_ENV = "MIDDY_EXPERIMENTAL_DIRECT_SEND"
PATHS = ("worker", "direct")
TRIAL_COUNT = 3
SEQUENCE_ERRORS = ("lost", "duplicates", "out_of_order", "unexpected")
WORKLOADS = (
    ("output_rate", "typed", None, None),
    ("output_rate", "raw", None, None),
    ("output_latency", "typed", None, None),
    ("passthrough_typed", "typed", None, None),
    ("rate_sweep", "typed", None, 100_000),
    ("rate_sweep", "typed", None, None),
    ("sustained", "typed", "individual", 100_000),
    ("sustained", "typed", "drain", 100_000),
    ("load", "typed", "python_cpu", None),
)


if __name__ == "__main__":
    main(tyro.cli(Options))

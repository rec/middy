"""Benchmark the installed libraries without opening MIDI ports."""

import json
import platform
import subprocess
import sys
from argparse import Namespace
from importlib.metadata import version
from pathlib import Path
from random import Random
from statistics import median
from tempfile import TemporaryDirectory
from time import perf_counter
from typing import TypedDict

import pyperf

from cpu_files import SMF_PAIRS_PER_TRACK, SMF_TRACKS, TRANSPOSE, build_fixture
from cpu_workloads import LIBRARIES, Case, cases, prepare, verify_mido_stream_limit

ROOT = Path(__file__).resolve().parents[1]
RESULTS = ROOT / "target/benchmark"
ORDER_SEED = 673467
RETAIN_COUNT = 1_000_000
FILE_WORKLOADS = ("smf_read", "smf_write", "smf_read_transpose_write")
FRESH_WORKLOADS = ("cold_import", "retain_million", *FILE_WORKLOADS)
RSS_UNIT = "bytes peak RSS"

type Row = dict[str, object]


class FreshSample(TypedDict, total=False):
    elapsed_ns: int
    before_bytes: int | None
    peak_bytes: int | None
    module_path: str


def main() -> None:
    quick = "--quick" in sys.argv[1:]
    runner = pyperf.Runner(
        processes=3 if quick else 7,
        values=3 if quick else 5,
        min_time=0.015 if quick else 0.075,
        add_cmdline_args=worker_args,
        program_args=(str(Path(__file__).resolve()),),
    )
    runner.argparser.add_argument(
        "--quick", action="store_true", help="Use fewer samples"
    )
    runner.argparser.add_argument(
        "--case",
        action="append",
        choices=sorted({c.workload for c in cases()} | set(FRESH_WORKLOADS)),
        help="Run only the named workload. Repeat to select more than one.",
    )
    args = runner.parse_args()
    selected = args.case or []
    source = RESULTS / "smf-input.mid"
    if not args.worker:
        RESULTS.mkdir(parents=True, exist_ok=True)
        with TemporaryDirectory(dir=RESULTS) as temp_dir:
            generated = Path(temp_dir) / source.name
            build_fixture(generated)
            generated.replace(source)

    cpu_cases = [c for c in cases() if not selected or c.workload in selected]
    Random(ORDER_SEED).shuffle(cpu_cases)
    rows = []
    for case in cpu_cases:
        if case.reason is not None:
            if not args.worker:
                if case.library == "Mido" and case.workload.startswith("decode_"):
                    verify_mido_stream_limit(case)
                rows.append(cpu_row(case, None, reason=case.reason))
            continue

        parts = (case.library, case.workload, str(case.batch), str(case.payload_bytes))
        result = runner.bench_time_func(
            " ".join(parts), time_case, case, inner_loops=case.batch
        )
        if result is not None and not args.worker:
            if result.get_unit() != "second":
                raise ValueError(f"Expected pyperf duration, got {result.get_unit()}")
            samples = [v * 1e9 for v in result.get_values()]
            runs = [r for r in result.get_runs() if r.values]
            rows.append(
                cpu_row(
                    case,
                    median(samples),
                    samples=samples,
                    pyperf_processes=len(runs),
                    pyperf_loops=[r.get_loops() for r in runs],
                )
            )

    if args.worker:
        return

    fresh_workloads = [w for w in FRESH_WORKLOADS if not selected or w in selected]
    if fresh_workloads:
        rows.extend(collect_fresh(fresh_workloads, source, quick=args.quick))

    versions = {library: version(library) for library in LIBRARIES}
    for row in rows:
        row.update(
            preset="quick" if args.quick else "full",
            version=versions[str(row["library"])],
            python=platform.python_version(),
            system=platform.platform(),
            order_seed=ORDER_SEED,
        )
    destination = RESULTS / ("cpu-selected.json" if selected else "cpu.json")
    destination.write_text(
        json.dumps(rows, indent=2, allow_nan=False) + "\n", encoding="utf-8"
    )
    print(destination)


def worker_args(cmd: list[str], args: Namespace) -> None:
    if args.quick:
        cmd.append("--quick")
    for workload in args.case or []:
        cmd.extend(("--case", workload))


def time_case(loops: int, case: Case) -> float:
    action = prepare(case)
    start = perf_counter()
    for _ in range(loops):
        action()
    return perf_counter() - start


def cpu_row(case: Case, value: float | None, **extra: object) -> Row:
    row: Row = {
        "library": case.library,
        "workload": case.workload,
        "unit": "ns/message",
        "value": value,
        "batch": case.batch,
        **extra,
    }
    if case.payload_bytes is not None:
        row["payload_bytes"] = case.payload_bytes
    if case.workload == "construct_defaults":
        if case.library == "Middy":
            row.update(default_velocity=90, default_channel=None)
        elif case.library == "Mido":
            row.update(default_velocity=64, default_channel=0)
    return row


def process_sample(workload: str, library: str, *detail: str) -> FreshSample:
    script = Path(__file__).with_name("cpu_resources.py")
    process = subprocess.run(
        [sys.executable, "-E", "-s", str(script), workload, library, *detail],
        capture_output=True,
        text=True,
        timeout=120,
        check=False,
    )
    if process.returncode:
        raise RuntimeError(f"{library} {workload} failed:\n{process.stderr.strip()}")
    return json.loads(process.stdout)


def collect_fresh(workloads: list[str], source: Path, *, quick: bool) -> list[Row]:
    repetitions = 3 if quick else 7
    import_repetitions = 7 if quick else 15

    samples: dict[tuple[str, str], list[FreshSample]] = {
        (w, lib): [] for w in workloads for lib in LIBRARIES
    }
    order = Random(ORDER_SEED)
    print("Collecting fresh-process import, memory and file samples", flush=True)
    with TemporaryDirectory(prefix="middy-bench-") as temp_dir:
        for trial in range(max(repetitions, import_repetitions)):
            jobs = list(samples)
            order.shuffle(jobs)
            for workload, library in jobs:
                if workload == "cold_import" and trial < import_repetitions:
                    sample = process_sample(workload, LIBRARIES[library])
                elif (
                    workload == "retain_million"
                    and library != "python-rtmidi"
                    and trial < repetitions
                ):
                    sample = process_sample(workload, library, str(RETAIN_COUNT))
                elif (
                    workload in FILE_WORKLOADS
                    and library != "python-rtmidi"
                    and trial < repetitions
                ):
                    destination = Path(temp_dir) / "output.mid"
                    sample = process_sample(
                        workload,
                        library,
                        str(source),
                        str(destination),
                        str(SMF_PAIRS_PER_TRACK),
                    )
                    destination.unlink(missing_ok=True)
                else:
                    continue
                samples[workload, library].append(sample)

    rows = []
    for (workload, library), results in samples.items():
        rows.extend(fresh_rows(library, workload, results, source))
    return rows


def fresh_rows(
    library: str, workload: str, results: list[FreshSample], source: Path
) -> list[Row]:
    base: Row = {"library": library, "workload": workload}
    if workload == "cold_import":
        elapsed = [s["elapsed_ns"] / 1e6 for s in results]
        return [
            dict(
                base,
                unit="ms/import",
                value=median(elapsed),
                samples=elapsed,
                module_path=results[0]["module_path"],
            )
        ]

    if workload == "retain_million":
        base["messages"] = RETAIN_COUNT
    else:
        records = 2 + (SMF_TRACKS - 1) * (2 * SMF_PAIRS_PER_TRACK + 1)
        base.update(
            records=records, tracks=SMF_TRACKS, input_bytes=source.stat().st_size
        )
        if workload == "smf_read_transpose_write":
            base["transpose_semitones"] = TRANSPOSE

    peaks = [s["peak_bytes"] for s in results]
    supported_peaks = [p for p in peaks if p is not None]
    rss_row = dict(base, unit=RSS_UNIT, value=None, samples=supported_peaks)
    if supported_peaks:
        rss_row.update(
            value=median(supported_peaks),
            before_samples_bytes=[s["before_bytes"] for s in results],
        )
    elif results:
        rss_row["reason"] = "Peak process RSS is unavailable on this operating system."
    else:
        rss_row["reason"] = (
            "python-rtmidi has no typed message model."
            if workload == "retain_million"
            else "python-rtmidi has no Standard MIDI File API."
        )
    if workload == "retain_million":
        return [rss_row]

    elapsed = [s["elapsed_ns"] / 1e6 for s in results]
    time_row = dict(
        base,
        unit="ms/file",
        value=median(elapsed) if elapsed else None,
        samples=elapsed,
    )
    if not elapsed:
        time_row["reason"] = rss_row["reason"]
    return [time_row, rss_row]


if __name__ == "__main__":
    main()

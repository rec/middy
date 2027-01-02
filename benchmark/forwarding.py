"""Compare Middy's public forwarding paths on disposable CoreMIDI ports."""

import json
import os
import platform
import subprocess
import sys
from collections.abc import Generator, Iterator
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
from importlib.metadata import version
from itertools import islice
from pathlib import Path
from time import monotonic_ns, process_time_ns
from typing import Literal

import tyro
from middy import _core, midi
from middy.messages import Message, NoteOn
from pydantic import BaseModel, Field

from clock_stages import summarize
from compare_send import DIRECT_ENV, sequence_error
from live_instrument import INSTRUMENT, ROOT, Arrival, Instrument, Transmission
from live_metrics import payload, timing_row
from live_ports import open_output
from live_workloads import _cpu_load


class Options(BaseModel, frozen=True):
    trials: int = Field(default=1, gt=0)
    workload: Literal[
        "all",
        "low",
        "sustained",
        "contention",
        "packed",
        "packed-stages",
        "packed-cpu",
        "batch-rate",
        "routing",
        "clock",
        "clock-stages",
        "clock-qos",
        "clock-audio",
        "callback",
        "relay",
        "inline",
        "transform",
        "transform-baseline",
    ] = "all"
    output_directory: Path = ROOT / "target/benchmark"


class Trial(BaseModel, frozen=True):
    workload: str
    path: str
    count: int
    interval_ns: int
    condition: str = "idle"
    switch_ms: int | None = None
    bpm: int | None = None
    precise: bool = False
    trace: bool = False
    measure_thread_cpu: bool = False
    qos: Literal["control", "router", "output", "both"] | None = None
    channel: int | None = None
    target: int | None = None
    transform: Literal["identity", "transpose", "filter", "harmony"] | None = None


def cases(workload: str) -> Iterator[Trial]:
    if workload in {"transform", "transform-baseline"}:
        for condition in ("idle", "python_cpu"):
            trial = Trial(
                workload="note-pairs",
                path="routing",
                count=256,
                interval_ns=2_000_000,
                condition=condition,
                switch_ms=5,
            )
            yield trial
            if workload == "transform":
                for transform in TRANSFORMS:
                    yield trial.model_copy(update={"transform": transform})
        return
    if workload == "packed-cpu":
        # Hold input selection, thread priority and the wall probes constant.
        for case in cases("packed-stages"):
            if case.qos == "control" and case.path != "ordinary":
                yield case
                yield case.model_copy(update={"measure_thread_cpu": True})
        return
    if workload == "batch-rate":
        count, interval = WORKLOADS["sustained"]
        for path in ("ordinary", "routing-direct-batch"):
            yield Trial(
                workload="sustained", path=path, count=count, interval_ns=interval
            )
        return
    if workload == "packed-stages":
        count, interval = ROUTING_WORKLOADS["packed"]
        for precise in (False, True):
            control = Trial(
                workload="packed",
                path="routing",
                count=count,
                interval_ns=interval,
                condition="python_cpu",
                switch_ms=5,
                precise=precise,
                trace=True,
                qos="control",
            )
            for worker in (
                control.model_copy(update={"condition": "idle"}),
                control,
                control.model_copy(update={"switch_ms": 1}),
                control.model_copy(update={"condition": "native_cpu"}),
            ):
                yield worker
                yield worker.model_copy(update={"path": "routing-direct-batch"})
            # Keep the 5 ms workload unchanged while varying one factor at a time.
            yield control.model_copy(update={"path": "ordinary"})
            yield control.model_copy(update={"path": "routing-single"})
            yield control.model_copy(update={"path": "routing-direct"})
            for qos in ("router", "output", "both"):
                yield control.model_copy(update={"qos": qos})
        return
    if workload in {"relay", "inline"}:
        paths = (
            ("coremidi", "ordinary", "relay-worker", "callback")
            if workload == "relay"
            else ("coremidi", "ordinary", "inline")
        )
        for path in paths:
            for name in ("low", "packed"):
                count, interval = ROUTING_WORKLOADS[name]
                trial = Trial(
                    workload=name, path=path, count=count, interval_ns=interval
                )
                yield trial
                if path in {"callback", "relay-worker", "inline"} or (
                    workload == "inline" and path == "ordinary"
                ):
                    yield trial.model_copy(update={"channel": 1})
                    yield trial.model_copy(update={"channel": 1, "target": 16})
        for i, condition in enumerate(
            ("idle", "python_light", "realtime_128", "continuous")
        ):
            for path in paths if i % 2 == 0 else reversed(paths):
                yield Trial(
                    workload="clock",
                    path=path,
                    count=288,
                    interval_ns=20_833_333,
                    condition=condition,
                    switch_ms=5,
                    bpm=120,
                    precise=True,
                )
        return
    if workload == "callback":
        paths = ("coremidi", "ordinary", "routing-direct", "callback")
        for path in paths:
            for name in ("low", "packed"):
                count, interval = ROUTING_WORKLOADS[name]
                yield Trial(workload=name, path=path, count=count, interval_ns=interval)
        for i, condition in enumerate(("idle", "python_light", *AUDIO_LOADS)):
            for path in paths if i % 2 == 0 else reversed(paths):
                yield Trial(
                    workload="clock",
                    path=path,
                    count=288,
                    interval_ns=20_833_333,
                    condition=condition,
                    switch_ms=5,
                    bpm=120,
                    precise=True,
                )
        return
    if workload == "clock-audio":
        for condition in ("idle", "python_light", *AUDIO_LOADS):
            yield Trial(
                workload="clock",
                path="routing",
                count=720,
                interval_ns=20_833_333,
                condition=condition,
                switch_ms=5,
                bpm=120,
                precise=True,
                trace=True,
            )
        return
    if workload == "clock-qos":
        for condition in ("idle", "python_cpu"):
            for qos in ("control", "router", "output", "both"):
                yield Trial(
                    workload="clock",
                    path="routing",
                    count=720,
                    interval_ns=20_833_333,
                    condition=condition,
                    switch_ms=5,
                    bpm=120,
                    precise=True,
                    trace=True,
                    qos=qos,
                )
        return
    if workload in {"clock", "clock-stages"}:
        trace = workload == "clock-stages"
        for bpm, precise in ((120, False), (60, True), (120, True), (240, True)):
            for path in (
                ("routing", "routing-direct") if trace else ("coremidi", "routing")
            ):
                yield Trial(
                    workload="clock",
                    path=path,
                    count=60 * 24,
                    interval_ns=round(60e9 / (bpm * 24)),
                    bpm=bpm,
                    precise=precise,
                    trace=trace,
                )
        return
    if workload == "routing":
        for name, (count, interval) in ROUTING_WORKLOADS.items():
            yield Trial(
                workload=name, path="routing", count=count, interval_ns=interval
            )
        return
    if workload in {"contention", "packed"}:
        if workload == "packed":
            streams = [("packed", 8000, 125_000)]
            paths = ["routing"]
        else:
            streams = [("mixed", 512, 2_000_000), ("clock", 72, 20_833_333)]
            paths = ["individual", "batch-128", "routing"]
        for name, count, interval in streams:
            for condition, switch_ms in (
                ("idle", 5),
                ("python_cpu", 5),
                ("python_cpu", 1),
            ):
                for path in paths:
                    yield Trial(
                        workload=name,
                        path=path,
                        count=count,
                        interval_ns=interval,
                        condition=condition,
                        switch_ms=switch_ms,
                    )
        return
    for index, (name, (count, interval)) in enumerate(WORKLOADS.items()):
        if workload in ("all", name):
            for path in PATHS if index == 0 else PATHS[::-1]:
                yield Trial(workload=name, path=path, count=count, interval_ns=interval)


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
        "Workload              Path          Offered/s Delivered/s   p50 µs   p95 µs"
        "   p99 µs   Max µs  By source end  Drain ms"
    )
    selected = list(cases(options.workload))
    if options.workload in {"callback", "relay"} and CALLBACK_RELAY is None:
        sys.exit("Rebuild the routing-trace wheel with the callback benchmark")
    if any(c.trace for c in selected) and START_TRACE is None:
        sys.exit(
            "Build Middy with the routing-trace feature before running "
            f"{options.workload}"
        )
    if any(c.qos for c in selected) and not getattr(_core, "_clock_qos", False):
        sys.exit("Rebuild the routing-trace wheel with QoS support")
    if options.workload in {"packed-stages", "packed-cpu"} and (
        FALLBACKS is None or DIRECT_COUNT is None or SEND_INTERVALS is None
    ):
        sys.exit("Rebuild the routing-trace wheel with dispatch counters")
    if options.workload == "packed-cpu" and THREAD_CPU is None:
        sys.exit("Rebuild the routing-trace wheel with thread CPU probes")
    for trial in range(1, options.trials + 1):
        for case in selected if trial % 2 else reversed(selected):
            row = _trial(case)
            expected_count = (
                len(_routed_notes(case)[0])
                if case.workload == "note-pairs"
                else case.count
            )
            error = sequence_error(
                row, expected_count, repeated=case.workload == "clock"
            )
            failures += error is not None
            rows.append(
                {
                    **metadata,
                    **case.model_dump(),
                    **row,
                    "trial": trial,
                    "sequence_valid": None
                    if case.workload == "clock"
                    else error is None,
                    "delivery_valid": error is None,
                }
            )
            label = case.workload
            if case.transform:
                label += f"/{case.transform}"
            if case.channel:
                label += f"/ch{case.channel}"
            if case.target:
                label += f"->{case.target}"
            if case.bpm:
                label += f"/{case.bpm}/{'precise' if case.precise else 'sleep'}"
            elif case.trace:
                label += "/precise" if case.precise else "/sleep"
            if case.switch_ms is not None:
                label += f"/{case.condition}/{case.switch_ms}ms"
            if case.qos is not None:
                label += f"/{case.qos}"
            if options.workload == "packed-cpu":
                label += "/cpu" if case.measure_thread_cpu else "/wall"
            if error is not None:
                print(f"{label} {case.path}: {error}", file=sys.stderr, flush=True)
            else:
                _print_row(label, case.path, row)

    options.output_directory.mkdir(parents=True, exist_ok=True)
    filename = (
        f"{options.workload}.json"
        if options.workload not in {"all", "low", "sustained"}
        else "forwarding-python.json"
    )
    destination = options.output_directory / filename
    destination.write_text(json.dumps(rows, indent=2, allow_nan=False) + "\n")
    print(destination)
    if failures:
        sys.exit(f"{failures} forwarding trials failed")


def _trial(case: Trial) -> dict[str, object]:
    env = os.environ.copy()
    env.pop(DIRECT_ENV, None)
    env.pop(QOS_ENV, None)
    if case.path in {"ordinary", *DIRECT_ROUTES} or case.trace:
        env["MIDDY_DISABLE_INLINE_FORWARD"] = "1"
    else:
        env.pop("MIDDY_DISABLE_INLINE_FORWARD", None)
    if case.path in {"direct", *DIRECT_ROUTES}:
        env[DIRECT_ENV] = "1"
    if case.qos is not None and case.qos != "control":
        env[QOS_ENV] = case.qos
    try:
        child = subprocess.run(
            [sys.executable, __file__, "--child", case.model_dump_json()],
            cwd=ROOT,
            env=env,
            capture_output=True,
            text=True,
            timeout=20 + case.count * case.interval_ns / 1e9,
            check=True,
        )
        return json.loads(child.stdout)
    except subprocess.CalledProcessError as error:
        return {"error": error.stderr.strip() or str(error)}
    except (subprocess.TimeoutExpired, json.JSONDecodeError) as error:
        return {"error": str(error)}


@contextmanager
def _audio_load(frames: int, realtime: bool) -> Generator[dict[str, object]]:
    command = [str(INSTRUMENT), "audio", str(frames)]
    if realtime:
        command.append("realtime")
    stats: dict[str, object] = {}
    with subprocess.Popen(
        command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
    ) as process:
        assert process.stdout is not None
        try:
            if process.stdout.readline().strip() != "READY":
                raise RuntimeError("Audio simulator did not start")
            yield stats
            result, _ = process.communicate(input="stop\n", timeout=3)
            if process.returncode:
                raise RuntimeError("Audio simulator failed")
            report = json.loads(result)
            if (
                report["block_frames"] != frames
                or report["realtime"] is not realtime
                or report["blocks"] <= 0
            ):
                raise RuntimeError("Audio simulator reported an invalid workload")
            stats.update(report)
        finally:
            if process.poll() is None:
                process.kill()


def _measure(case: Trial) -> dict[str, object]:
    path, count, interval_ns = case.path, case.count, case.interval_ns
    mode = (
        case.workload if case.workload in {"packed", "clock", "note-pairs"} else "mixed"
    )
    if path in {"coremidi", "callback", "relay-worker"}:
        return _relay_trial(case, mode)
    with ExitStack() as stack:
        instrument = stack.enter_context(Instrument())
        follow = mode == "packed" and path not in {"ordinary", "inline"}
        source = midi.Input(
            port=instrument.source if follow else None,
            backend=midi.Backend.CoreMidi,
            packet_limit=262_144,
            event_limit=262_144,
        )
        [port] = [p for p in source.ports() if p.name == instrument.source]
        stack.enter_context(source if follow else source.connect(port))
        if (
            case.trace
            and mode == "packed"
            and path in {"routing-single", "routing-direct"}
        ):
            # Compare unbatched sends with the same packet input.
            sender = midi.Output(
                backend=midi.Backend.CoreMidi, subprocess=False, sequence_event_limit=1
            )
            [destination] = [
                p for p in sender.ports() if p.name == instrument.destination
            ]
            output = stack.enter_context(sender.connect(destination))
        else:
            output = open_output(stack, "Middy", instrument.destination)
        assert isinstance(output, midi.Output)
        executor = stack.enter_context(ThreadPoolExecutor(max_workers=1))
        expected, source_indices = (
            _routed_notes(case) if mode == "note-pairs" else ([], None)
        )
        expected_count = len(expected) if source_indices is not None else count
        details: dict[str, object] = {}
        if case.condition in AUDIO_LOADS:
            details["audio"] = stack.enter_context(
                _audio_load(*AUDIO_LOADS[case.condition])
            )
        iterations = stack.enter_context(_cpu_load(case.condition))
        if case.trace:
            if START_TRACE is None or not (
                START_TRACE(count, thread_cpu=True)
                if case.measure_thread_cpu
                else START_TRACE(count)
            ):
                raise RuntimeError("Could not start routing trace")
        capture = executor.submit(
            _capture, instrument, count, interval_ns, mode, case.precise, expected_count
        )

        if path in {
            "routing",
            "routing-single",
            *DIRECT_ROUTES,
            "ordinary",
            "inline",
        }:
            duration = count * interval_ns / 1e9 + 0.5
            if case.transform is None:
                report = source.forward_to(
                    output,
                    channel=case.channel,
                    to_channel=case.target,
                    duration=duration,
                )
            else:
                report = source.forward_to(
                    output,
                    duration=duration,
                    transform=TRANSFORMS[case.transform],
                    pair_notes=True,
                )
                if report.received != count or report.filtered != (
                    count - expected_count if case.transform == "filter" else 0
                ):
                    details["error"] = (
                        f"Unexpected routing counts: {report.received} received, "
                        f"{report.filtered} filtered"
                    )
            inline = report._inline_count
            details["inline_count"] = inline
            if (path == "inline" and inline != count) or (
                inline
                and (path in {"ordinary", *DIRECT_ROUTES} or case.trace or follow)
            ):
                raise RuntimeError(
                    f"Unexpected inline count for {path}: {inline}/{count}"
                )
            batches, largest, peak = report._batch_stats
            details.update(batch_count=batches, max_batch=largest, peak_pending=peak)
            if path == "routing-direct-batch" and largest <= 1:
                details["error"] = "No direct batch was dispatched"
            if (
                report.confirmed != expected_count
                or report.uncertain_delivery is not None
            ):
                details["error"] = (
                    f"Routing confirmed {report.confirmed}/{expected_count}: "
                    f"{report.reason}"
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
        if mode == "note-pairs":
            # Collect anything delivered after the expected-count threshold.
            arrivals.extend(instrument.drain())
            if len(sent) != count:
                raise RuntimeError(f"Source sent {len(sent)}/{count} events")
        else:
            expected = _expected(case, mode)
        if case.trace:
            columns = FINISH_TRACE() if FINISH_TRACE else None
            intervals = None
            thread_cpu = None
            if mode == "packed":
                if FALLBACKS is None or DIRECT_COUNT is None or SEND_INTERVALS is None:
                    raise RuntimeError("Missing routing dispatch counters")
                inputs, outputs = FALLBACKS()
                direct = DIRECT_COUNT()
                details.update(
                    input_fallbacks=inputs,
                    output_fallbacks=outputs,
                    direct_count=direct,
                )
                if direct != (count if path in DIRECT_ROUTES else 0):
                    details["error"] = (
                        f"Unexpected direct send count for {path}: {direct}/{count}"
                    )
                if columns is not None:
                    intervals = SEND_INTERVALS()
                    if len(intervals) != details["batch_count"]:
                        raise RuntimeError("Missing or extra output dispatch intervals")
                    if case.measure_thread_cpu:
                        if THREAD_CPU is None:
                            raise RuntimeError("Missing thread CPU probes")
                        thread_cpu = THREAD_CPU()
                        if len(thread_cpu) != len(intervals):
                            raise RuntimeError(
                                "Missing or extra routing thread samples"
                            )
            if columns is None:
                details["error"] = "Incomplete or inconsistent routing trace"
            else:
                details.update(
                    summarize(
                        sent,
                        arrivals,
                        columns,
                        expected=expected if mode == "packed" else None,
                        send_intervals=intervals,
                        thread_cpu=thread_cpu,
                    )
                )
        if source.dropped_packets:
            details["error"] = f"Input dropped {source.dropped_packets} packets"
    if case.condition == "python_light" or (
        case.condition == "python_cpu"
        and (mode == "note-pairs" or case.qos is not None)
    ):
        details["python_cpu_iterations"] = iterations[0]
    row = timing_row(
        expected,
        arrivals,
        sent,
        throughput=True,
        interval_ns=interval_ns if mode == "clock" else None,
        source_indices=source_indices,
    )
    return {**row, **details}


def _relay_trial(case: Trial, mode: str) -> dict[str, object]:
    details: dict[str, object] = {}
    with ExitStack() as stack:
        instrument = stack.enter_context(Instrument())
        if case.condition in AUDIO_LOADS:
            details["audio"] = stack.enter_context(
                _audio_load(*AUDIO_LOADS[case.condition])
            )
        iterations = stack.enter_context(_cpu_load(case.condition))
        sent: list[Transmission] = []
        arrivals: list[Arrival] = []

        def capture() -> None:
            nonlocal sent, arrivals
            sent, arrivals = _capture(
                instrument, case.count, case.interval_ns, mode, case.precise
            )

        if case.path == "coremidi":
            instrument.baseline()
            capture()
        else:
            if CALLBACK_RELAY is None:
                raise RuntimeError("Missing callback benchmark")
            received, filtered, accepted = CALLBACK_RELAY(
                instrument.source,
                instrument.destination,
                capture,
                case.count,
                case.path == "relay-worker",
                case.channel,
                case.target,
            )
            if (received, filtered, accepted) != (case.count, 0, case.count):
                raise RuntimeError(
                    f"Relay received {received}, filtered {filtered}, "
                    f"accepted {accepted}/{case.count}"
                )
            details["accepted"] = accepted
            details["filtered"] = filtered
    if case.condition == "python_light":
        details["python_cpu_iterations"] = iterations[0]
    row = timing_row(
        _expected(case, mode),
        arrivals,
        sent,
        throughput=True,
        interval_ns=case.interval_ns if mode == "clock" else None,
    )
    return {**row, **details}


def _expected(case: Trial, mode: str) -> list[bytes]:
    expected_mode = "mixed" if mode == "packed" else mode
    expected = [payload(n, expected_mode) for n in range(case.count)]
    if case.target is None:
        return expected
    return [
        bytes([(p[0] & 0xF0) | (case.target - 1)]) + p[1:] if p[0] < 0xF0 else p
        for p in expected
    ]


def _routed_notes(case: Trial) -> tuple[list[bytes], list[int]]:
    expected = []
    source_indices = []
    for sequence in range(case.count):
        status, note, velocity = payload(sequence, "note-pairs")
        if case.transform == "filter" and note == 37:
            continue
        if case.transform == "transpose":
            note += 12
        for interval in (0, 4, 7) if case.transform == "harmony" else (0,):
            expected.append(bytes((status, note + interval, velocity)))
            source_indices.append(sequence)
    return expected, source_indices


def _identity(message: Message) -> Message:
    return message


def _transpose(message: Message) -> Message | None:
    return message.transpose(12)


def _filter(message: Message) -> Message | None:
    return None if isinstance(message, NoteOn) and message.note == 37 else message


def _harmony(message: Message) -> Message | tuple[Message, ...]:
    if not isinstance(message, NoteOn):
        return message
    note = message.note.number
    return message, message.replace(note=note + 4), message.replace(note=note + 7)


def _capture(
    instrument: Instrument,
    count: int,
    interval_ns: int,
    mode: str,
    precise: bool,
    expected_count: int | None = None,
) -> tuple[list[Transmission], list[Arrival]]:
    instrument.schedule(
        count,
        interval_ns,
        monotonic_ns() + 25_000_000,
        f"{mode}-precise" if precise else mode,
        defer_trace=True,
    )
    instrument.wait(count if expected_count is None else expected_count, timeout=8)
    return instrument.sent(deferred=True), instrument.drain()


def _print_row(workload: str, path: str, row: dict[str, object]) -> None:
    def metric(key: str, width: int, digits: int = 0) -> str:
        value = row.get(key)
        if isinstance(value, (float, int)):
            return f"{value:{width},.{digits}f}"
        return "-".rjust(width)

    print(
        f"{workload:21} {path:12} {metric('offered_events_s', 10)}"
        f" {metric('delivered_events_s', 11)} {metric('latency_p50_us', 8, 1)}"
        f" {metric('latency_p95_us', 8, 1)} {metric('latency_p99_us', 8, 1)}"
        f" {metric('latency_max_us', 8, 1)}"
        f" {metric('delivered_by_source_end', 14)} {metric('drain_ms', 9, 2)}",
        flush=True,
    )
    if "added_jitter_p99_us" in row:
        print(
            f"  p99 interval error (µs)   source {metric('source_jitter_p99_us', 8, 1)}"
            f"   destination {metric('p99', 8, 1)}"
            f"   change in spacing {metric('added_jitter_p99_us', 8, 1)}",
            flush=True,
        )
    if "slow_ticks" in row:
        print(
            f"  Longest stage for {row['slow_ticks']} ticks over 1 ms"
            f"   {row['slowest_stage_counts']}",
            flush=True,
        )
    if "slow_events" in row:
        print(
            f"  Longest stage in the slowest 1% {row['tail_stage_counts']}"
            f"   Python fallbacks {row['input_fallbacks']}/{row['output_fallbacks']}",
            flush=True,
        )
    if isinstance(audio := row.get("audio"), dict):
        print(
            f"  DSP {audio['blocks_per_second']:.1f} blocks/s"
            f"   missed deadlines {audio['missed_deadlines']}",
            flush=True,
        )
    if isinstance(cpu_ns := row.get("cpu_ns"), int):
        cpu = f"  Process CPU {cpu_ns / 1e6:,.1f} ms"
        if isinstance(iterations := row.get("python_cpu_iterations"), int):
            cpu += f"   competing Python loop iterations {iterations:,}"
        print(cpu, flush=True)


START_TRACE = getattr(_core, "_start_clock_trace", None)
FALLBACKS = getattr(_core, "_routing_fallbacks", None)
DIRECT_COUNT = getattr(_core, "_routing_direct_count", None)
SEND_INTERVALS = getattr(_core, "_routing_send_intervals", None)
THREAD_CPU = getattr(_core, "_routing_thread_cpu", None)
DIRECT_ROUTES = {"routing-direct", "routing-direct-batch"}
CALLBACK_RELAY = getattr(_core, "_benchmark_callback_relay", None)
FINISH_TRACE = getattr(_core, "_finish_clock_trace", None)
QOS_ENV = "MIDDY_EXPERIMENTAL_QOS"
TRANSFORMS = {
    "identity": _identity,
    "transpose": _transpose,
    "filter": _filter,
    "harmony": _harmony,
}
AUDIO_LOADS = {
    "audio_64": (64, False),
    "realtime_64": (64, True),
    "audio_128": (128, False),
    "realtime_128": (128, True),
    "audio_256": (256, False),
    "realtime_256": (256, True),
    "continuous": (0, False),
}
WORKLOADS = {"low": (256, 2_000_000), "sustained": (200_000, 10_000)}
ROUTING_WORKLOADS = {**WORKLOADS, "packed": (8000, 125_000), "clock": (72, 20_833_333)}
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
        case = Trial.model_validate_json(sys.argv[2])
        if case.switch_ms is not None:
            sys.setswitchinterval(case.switch_ms / 1000)
        cpu = process_time_ns()
        row = _measure(case)
        if case.bpm is not None or case.trace or case.workload == "note-pairs":
            row["cpu_ns"] = process_time_ns() - cpu
        print(json.dumps(row, allow_nan=False))
    else:
        main(tyro.cli(Options))

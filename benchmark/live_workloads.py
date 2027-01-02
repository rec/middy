"""Live MIDI workloads, each run in a fresh benchmark process."""

from collections.abc import Callable, Generator
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
from hashlib import pbkdf2_hmac
from pathlib import Path
from queue import Empty, SimpleQueue
from tempfile import TemporaryDirectory
from threading import Event, Thread
from time import monotonic_ns, sleep
from typing import cast

from middy import archive, events, messages, midi, midi1
from pydantic import BaseModel

from live_instrument import ROOT, Instrument, Transmission
from live_metrics import compare, distribution, merge_counts, payload, timing_row
from live_ports import (
    callback_arrivals,
    callback_message,
    open_input,
    open_output,
    output_message,
    packet_messages,
    send_function,
)


class Case(BaseModel, frozen=True):
    library: str
    workload: str
    count: int
    interval_ns: int = 0
    mode: str = "typed"
    rate_hz: int | None = None
    interval_ms: int | None = None
    bpm: int | None = None
    chord_size: int | None = None
    condition: str | None = None
    stall_ms: int = 0


def run(case: Case, quick: bool) -> dict[str, object]:
    with ExitStack() as stack:
        instrument = stack.enter_context(Instrument())
        match case.workload:
            case "output_latency" | "output_rate":
                return _output_latency(case, stack, instrument)
            case "chord_spread":
                return _chord_spread(case, stack, instrument)
            case "timed_smf_playback":
                from playback import timed_playback

                return timed_playback(case.library, instrument, quick)
            case _ if case.condition in {"multi_input", "multi_output"}:
                return _multiple_ports(case, stack, instrument)
            case _:
                return _input_workload(case, stack, instrument)


def _input_workload(
    case: Case, stack: ExitStack, instrument: Instrument
) -> dict[str, object]:
    observed: list[tuple[int, object]] = []
    diagnostics: list[events.StreamDiagnostic] = []
    callback_done = Event()
    stalled = False
    grouped = 0
    input_only = case.workload in {"input_callback", "input_rate"}
    recording = case.condition == "recording"
    isolate = case.condition == "subprocess"
    native = case.library == "CoreMIDI"
    source = None
    if native:
        instrument.baseline()
    elif not input_only:
        output = open_output(
            stack, case.library, instrument.destination, isolated=isolate
        )
        send = send_function(output)

        def forward(message: object) -> None:
            nonlocal stalled, grouped
            if case.stall_ms and not stalled:
                stalled = True
                sleep(case.stall_ms / 1000)
            if isinstance(message, events.ReceivedPacket):
                packet = message.packet
                assert isinstance(packet, bytes)
                if len(packet) > (1 if case.workload == "midi_clock" else 3):
                    grouped += 1
                    for data in packet_messages(packet):
                        send(data)
                else:
                    send(packet)
            else:
                send(callback_message(message, case.workload))

        def batch(values: list[object]) -> None:
            if case.library == "Middy":
                # Direct scalar arguments ignore source timestamps.
                send(*values)
            else:
                for value in values:
                    send(value)

        drain = case.workload == "batch_forward" or case.condition == "drain"
        enqueue = stack.enter_context(_consumer(forward, batch if drain else None))

    def callback(stamp: int, message: object) -> None:
        if isinstance(message, events.StreamDiagnostic):
            diagnostics.append(message)
            return
        if input_only:
            observed.append((stamp, message))
            if len(observed) >= case.count:
                callback_done.set()
            return
        enqueue(message)

    if not native:
        source = open_input(
            stack,
            case.library,
            instrument.source,
            callback,
            raw=case.mode == "raw",
            isolated=isolate,
        )
    if recording:
        assert source is not None and not source.raw
        folder = stack.enter_context(TemporaryDirectory(dir=ROOT / "target/benchmark"))
        path = Path(folder) / "capture.middy"
        cast(midi.Input[events.InputItem], source).start_recording(path)

    packet_mode = "cc"
    if case.workload == "transpose":
        packet_mode = "note"
    elif case.workload == "midi_clock":
        packet_mode = "clock"
    with _cpu_load(case.condition):
        instrument.schedule(
            case.count, case.interval_ns, monotonic_ns() + 25_000_000, packet_mode
        )
        sent = instrument.sent()
        if input_only:
            callback_done.wait(0.25)
            arrivals = callback_arrivals(observed.copy())
        else:
            drain_seconds = 8.0 if case.workload == "sustained" else 2.0
            at_cutoff = instrument.wait(case.count)
            if at_cutoff < case.count:
                # Distinguish a slow queue from traffic still missing after draining.
                instrument.wait(case.count, timeout=drain_seconds)
            arrivals = instrument.drain()

    expected = [payload(n, packet_mode) for n in range(case.count)]
    if case.workload == "transpose":
        expected = [bytes((p[0], p[1] + 12, p[2])) for p in expected]
    elif case.workload == "controller_processing":
        expected = [bytes((p[0], p[1], (p[2] + 1) & 127)) for p in expected]
    interval = (
        case.interval_ns if case.workload in {"midi_clock", "interval_jitter"} else None
    )
    row = timing_row(
        expected,
        arrivals,
        sent,
        interval_ns=interval,
        throughput=case.workload
        in {"rate_sweep", "input_rate", "batch_forward", "sustained"},
    )
    row["stream_diagnostics"] = len(diagnostics)
    if not input_only and case.library == "Middy" and case.mode == "raw":
        row["grouped_packets"] = grouped
    if not input_only:
        row["forwarding"] = "native_callback" if native else "callback_to_consumer"
        row["received_by_250ms"] = at_cutoff
        row["drain_timeout_ms"] = 250 + int(drain_seconds * 1000)
    if recording:
        assert source is not None
        report = source.stop_recording()
        if not report.complete or report.gap_records:
            raise RuntimeError(f"Incomplete benchmark recording: {report.failure}")
        with archive.Reader(path) as reader:
            captured = [
                midi1.encode(m) for m in reader if isinstance(m, messages.Message)
            ]
            if not reader.complete or captured != expected:
                raise RuntimeError("The recorded MIDI messages differ from the source")
        row.update(recorded=len(captured), recording_validated=True)
    return row


def _output_latency(
    case: Case, stack: ExitStack, instrument: Instrument
) -> dict[str, object]:
    send = send_function(open_output(stack, case.library, instrument.destination))
    expected = [payload(n, "cc") for n in range(case.count)]
    values = [output_message(case.library, p, raw=case.mode == "raw") for p in expected]
    sent: list[Transmission] = []
    start = monotonic_ns() + 10_000_000
    for n, value in enumerate(values):
        deadline = start + n * case.interval_ns
        _wait_until(deadline)
        actual = monotonic_ns()
        send(value)
        sent.append((n, deadline, actual))
    instrument.wait(case.count)
    return timing_row(
        expected, instrument.drain(), sent, throughput=case.workload == "output_rate"
    )


def _chord_spread(
    case: Case, stack: ExitStack, instrument: Instrument
) -> dict[str, object]:
    output = open_output(stack, case.library, instrument.destination)
    send = send_function(output)
    assert case.chord_size is not None
    pitches = range(32, 32 + case.chord_size)
    expected = [bytes((0x90, p, 90)) for p in pitches]
    if case.mode == "chord":
        assert isinstance(output, midi.Output)
        chord = messages.Chord(
            *(messages.TimedNote(0.004, p, channel=1) for p in pitches)
        )
    else:
        attacks = [output_message(case.library, p) for p in expected]
        releases = [output_message(case.library, bytes((0x80, p, 0))) for p in pitches]
    spans = []
    counts = []
    for _ in range(case.count):
        if case.mode == "chord":
            send(chord)
        elif case.mode == "splat":
            send(*attacks)
        elif case.mode == "list":
            send(attacks)
        else:
            for attack in attacks:
                send(attack)
        if case.mode != "chord":
            for release in releases:
                send(release)
        instrument.wait(2 * case.chord_size)
        arrivals = instrument.drain()
        notes = [(t, p) for t, p in arrivals if p[0] == 0x90 and p[2] != 0]
        tally, stamps = compare(expected, notes)
        counts.append(tally)
        if len(stamps) == len(expected) and not any(
            tally[k] for k in ("duplicates", "out_of_order", "unexpected")
        ):
            spans.append(max(stamps.values()) - min(stamps.values()))
    summary = distribution(spans)
    return {**merge_counts(counts), **summary, "unit": "us", "value": summary["p50"]}


def _multiple_ports(
    case: Case, stack: ExitStack, instrument: Instrument
) -> dict[str, object]:
    other = stack.enter_context(Instrument())
    send = send_function(open_output(stack, case.library, instrument.destination))
    fan_in = case.condition == "multi_input"
    other_send = (
        send
        if fan_in
        else send_function(open_output(stack, case.library, other.destination))
    )

    def forward(message: object) -> None:
        output = callback_message(message, "passthrough_typed")
        send(output)
        if not fan_in:
            other_send(output)

    enqueue = stack.enter_context(_consumer(forward))

    def primary(_: int, message: object) -> None:
        if not isinstance(message, events.StreamDiagnostic):
            enqueue(message)

    open_input(stack, case.library, instrument.source, primary, raw=case.mode == "raw")
    if fan_in:
        open_input(stack, case.library, other.source, primary, raw=case.mode == "raw")
    start = monotonic_ns() + 25_000_000
    instrument.schedule(case.count, case.interval_ns, start, "cc")
    if fan_in:
        other.schedule(case.count, case.interval_ns, start, "note")
    sent = instrument.sent()
    other_sent = other.sent() if fan_in else sent
    instrument.wait(case.count * 2 if fan_in else case.count)
    captured = instrument.drain()
    unexpected = 0
    if fan_in:
        first = [(t, p) for t, p in captured if p[0] == 0xB0]
        second = [(t, p) for t, p in captured if p[0] == 0x90]
        unexpected = len(captured) - len(first) - len(second)
    else:
        first = captured
        other.wait(case.count)
        second = other.drain()
    left, first_stamps = compare([payload(n, "cc") for n in range(case.count)], first)
    right, second_stamps = compare(
        [payload(n, "note" if fan_in else "cc") for n in range(case.count)], second
    )
    summary = distribution(
        [t - sent[n][2] for n, t in first_stamps.items()]
        + [t - other_sent[n][2] for n, t in second_stamps.items()]
    )
    totals = merge_counts([left, right])
    totals["unexpected"] += unexpected
    totals["received"] += unexpected
    return {
        **totals,
        **summary,
        "unit": "us",
        "value": summary["p50"],
        "ports": 2,
        "forwarding": "callback_to_consumer",
        "drain_timeout_ms": 250,
    }


@contextmanager
def _consumer(
    forward: Callable[[object], None],
    batch: Callable[[list[object]], None] | None = None,
) -> Generator[Callable[[object], None]]:
    # Middy requires blocking sends outside the input callback. Use the same
    # callback and FIFO handoff for each Python library.
    items: SimpleQueue[object] = SimpleQueue()
    end = object()

    def consume() -> None:
        while (item := items.get()) is not end:
            if batch is None:
                forward(item)
                continue
            available = [item]
            while len(available) < 128:
                try:
                    item = items.get_nowait()
                except Empty:
                    break
                if item is end:
                    batch(available)
                    return
                available.append(item)
            batch(available)

    with ThreadPoolExecutor(max_workers=1) as pool:
        result = pool.submit(consume)
        try:
            yield items.put
        finally:
            items.put(end)
            result.result()


@contextmanager
def _cpu_load(condition: str | None) -> Generator[list[int]]:
    iterations = [0]
    if condition not in {"python_cpu", "python_light", "allocation", "native_cpu"}:
        yield iterations
        return
    ready = Event()
    done = Event()

    def load() -> None:
        value = 0
        completed = 0
        ready.set()
        while not done.is_set():
            if condition == "native_cpu":
                pbkdf2_hmac("sha256", b"middy-bench", b"cpu-load", 10_000)
            elif condition == "allocation":
                [bytearray(n % 301) for n in range(1024)]
            else:
                for _ in range(4096):
                    value = (value * 17 + 3) & 0xFFFF_FFFF
                completed += 4096
                if condition == "python_light":
                    done.wait(0.02)
        iterations[0] = completed

    thread = Thread(target=load, name="benchmark-load")
    thread.start()
    try:
        ready.wait()
        yield iterations
    finally:
        done.set()
        thread.join()


def _wait_until(deadline: int) -> None:
    while (remaining := deadline - monotonic_ns()) > 0:
        if remaining > 200_000:
            sleep((remaining - 150_000) / 1e9)

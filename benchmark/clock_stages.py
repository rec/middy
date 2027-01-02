"""Measure per-message stage durations from a complete routing trace."""

from itertools import pairwise
from operator import itemgetter

from live_instrument import Arrival, Transmission
from live_metrics import distribution


def summarize(
    sent: list[Transmission],
    arrivals: list[Arrival],
    columns: list[list[int]],
    *,
    expected: list[bytes] | None = None,
) -> dict[str, object]:
    """Summarize timestamp differences in the order each message travels."""
    trace = "Clock" if expected is None else "Packed"
    event = "tick" if expected is None else "event"
    count = len(sent)
    if len(columns) != len(STAGES) - 1:
        raise ValueError(f"{trace} stage trace must have seven timestamp columns")
    if len(arrivals) != count or any(len(c) != count for c in columns):
        raise ValueError(
            f"{trace} stage trace must include every {event} at every stage"
        )
    if [n for n, _, _ in sent] != list(range(count)):
        raise ValueError(f"{trace} sends are missing or out of sequence")
    payloads = [b"\xf8"] * count if expected is None else expected
    if [p for _, p in arrivals] != payloads:
        raise ValueError(f"{trace} stage trace contains an unexpected payload")

    timestamps = [[t for _, _, t in sent], *columns, [t for t, _ in arrivals]]
    if any(a > b for c in timestamps for a, b in pairwise(c)):
        raise ValueError(f"{trace} stage timestamps are out of sequence")

    samples: dict[str, list[int]] = {s: [] for s in STAGES}
    slow_count = 0
    slowest_stage_counts = dict.fromkeys(STAGES, 0)
    over_5ms_stage_counts = dict.fromkeys(STAGES, 0)
    events: list[tuple[int, int, list[int]]] = []
    for index, event_timestamps in enumerate(zip(*timestamps, strict=True)):
        durations = [b - a for a, b in pairwise(event_timestamps)]
        if any(d < 0 for d in durations):
            raise ValueError(f"{trace} stage timestamp precedes the preceding stage")
        for stage, duration in zip(STAGES, durations, strict=True):
            samples[stage].append(duration)
        total_ns = event_timestamps[-1] - event_timestamps[0]
        if expected is not None:
            events.append((total_ns, index, durations))
        if total_ns > 1_000_000:
            slow_count += 1
            # Attribute a tie to the first stage of equal duration.
            slowest_stage = STAGES[durations.index(max(durations))]
            slowest_stage_counts[slowest_stage] += 1
            if expected is not None and total_ns > 5_000_000:
                over_5ms_stage_counts[slowest_stage] += 1
    result: dict[str, object] = {
        "stages": {s: distribution(d) for s, d in samples.items()},
        f"slow_{event}s": slow_count,
        "slowest_stage_counts": slowest_stage_counts,
    }
    if expected is not None:
        result["over_5ms_stage_counts"] = over_5ms_stage_counts
        events.sort(key=itemgetter(0), reverse=True)
        tail_stage_counts = dict.fromkeys(STAGES, 0)
        for _, _, durations in events[: (count + 99) // 100]:
            slowest_stage = STAGES[durations.index(max(durations))]
            tail_stage_counts[slowest_stage] += 1
        result["tail_stage_counts"] = tail_stage_counts
        result["worst_event"] = None
        if events:
            total_ns, index, durations = events[0]
            result["worst_event"] = {
                "index": index,
                "total_us": total_ns / 1000,
                "stages_us": {
                    s: d / 1000 for s, d in zip(STAGES, durations, strict=True)
                },
            }
    return result


STAGES = (
    "input",
    "decode",
    "enqueue",
    "inbox",
    "route",
    "prepare",
    "output",
    "delivery",
)

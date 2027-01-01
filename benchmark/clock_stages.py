"""Measure per-tick stage durations from a complete MIDI Clock trace."""

from itertools import pairwise

from live_instrument import Arrival, Transmission
from live_metrics import distribution


def summarize(
    sent: list[Transmission], arrivals: list[Arrival], columns: list[list[int]]
) -> dict[str, object]:
    """Summarize timestamp differences in the order each tick travels."""
    count = len(sent)
    if len(columns) != len(STAGES) - 1:
        raise ValueError("Clock stage trace must have seven timestamp columns")
    if len(arrivals) != count or any(len(c) != count for c in columns):
        raise ValueError("Clock stage trace must include every tick at every stage")
    if [n for n, _, _ in sent] != list(range(count)):
        raise ValueError("Clock sends are missing or out of sequence")
    if any(p != b"\xf8" for _, p in arrivals):
        raise ValueError("Clock stage trace contains an unexpected payload")

    timestamps = [[t for _, _, t in sent], *columns, [t for t, _ in arrivals]]
    if any(a > b for c in timestamps for a, b in pairwise(c)):
        raise ValueError("Clock stage timestamps are out of sequence")

    samples: dict[str, list[int]] = {s: [] for s in STAGES}
    slow_ticks = 0
    slowest_stage_counts = dict.fromkeys(STAGES, 0)
    for tick in zip(*timestamps, strict=True):
        durations = [b - a for a, b in pairwise(tick)]
        if any(d < 0 for d in durations):
            raise ValueError("Clock stage timestamp precedes the preceding stage")
        for stage, duration in zip(STAGES, durations, strict=True):
            samples[stage].append(duration)
        if tick[-1] - tick[0] > 1_000_000:
            slow_ticks += 1
            # Attribute a tie to the first stage of equal duration.
            slowest_stage = STAGES[durations.index(max(durations))]
            slowest_stage_counts[slowest_stage] += 1
    return {
        "stages": {s: distribution(d) for s, d in samples.items()},
        "slow_ticks": slow_ticks,
        "slowest_stage_counts": slowest_stage_counts,
    }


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

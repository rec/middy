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
    send_intervals: list[tuple[int, int]] | None = None,
    thread_cpu: list[tuple[int, int, int, int, int, int, int, int]] | None = None,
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

    inbox_overlap: list[int] | None = None
    if send_intervals is not None:
        if expected is None:
            raise ValueError("Send intervals require a packed stage trace")
        if any(start > end for start, end in send_intervals) or any(
            end > start for (_, end), (start, _) in pairwise(send_intervals)
        ):
            raise ValueError("Send intervals must be ordered and disjoint")
        busy_at_enqueue = _elapsed_send_time(columns[2], send_intervals)
        busy_at_dequeue = _elapsed_send_time(columns[3], send_intervals)
        inbox_overlap = [
            end - start
            for start, end in zip(busy_at_enqueue, busy_at_dequeue, strict=True)
        ]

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
    if thread_cpu is not None:
        if expected is None:
            raise ValueError("Thread CPU measurements require a packed stage trace")
        result["thread_cpu"] = _summarize_thread_cpu(timestamps, thread_cpu)
    if expected is not None:
        result["over_5ms_stage_counts"] = over_5ms_stage_counts
        events.sort(key=itemgetter(0), reverse=True)
        tail_stage_counts = dict.fromkeys(STAGES, 0)
        tail = events[: (count + 99) // 100]
        for _, _, durations in tail:
            slowest_stage = STAGES[durations.index(max(durations))]
            tail_stage_counts[slowest_stage] += 1
        result["tail_stage_counts"] = tail_stage_counts
        worst_event: dict[str, object] | None = None
        if events:
            total_ns, index, durations = events[0]
            worst_event = {
                "index": index,
                "total_us": total_ns / 1000,
                "stages_us": {
                    s: d / 1000 for s, d in zip(STAGES, durations, strict=True)
                },
            }
        if inbox_overlap is not None:
            inbox = samples["inbox"]
            remainder = [d - o for d, o in zip(inbox, inbox_overlap, strict=True)]
            result["inbox_components"] = {
                "send_overlap": distribution(inbox_overlap),
                "remainder": distribution(remainder),
            }
            result["tail_inbox_totals_us"] = _inbox_totals(tail, inbox, inbox_overlap)
            result["over_5ms_inbox_totals_us"] = _inbox_totals(
                [e for e in events if e[0] > 5_000_000], inbox, inbox_overlap
            )
            if worst_event is not None:
                index = events[0][1]
                worst_event["inbox_components_us"] = {
                    "send_overlap": inbox_overlap[index] / 1000,
                    "remainder": remainder[index] / 1000,
                }
        result["worst_event"] = worst_event
    return result


def _summarize_thread_cpu(
    timestamps: list[list[int]],
    dispatches: list[tuple[int, int, int, int, int, int, int, int]],
) -> dict[str, object]:
    sent, _, _, enqueued, dequeued, dispatch, submit, _, arrivals = timestamps
    intervals = [(d[4], d[6]) for d in dispatches]
    if any(start > end for start, end in intervals) or any(
        end > start for (_, end), (start, _) in pairwise(intervals)
    ):
        raise ValueError("Thread CPU send intervals must be ordered and disjoint")
    busy_at_enqueue = _elapsed_send_time(enqueued, intervals)
    busy_at_dequeue = _elapsed_send_time(dequeued, intervals)
    wall_samples: dict[str, list[int]] = {s: [] for s in DISPATCH_PHASES}
    cpu_samples: dict[str, list[int]] = {s: [] for s in DISPATCH_PHASES}
    outliers: list[dict[str, object]] = []
    first = 0
    previous_end: tuple[int, int] | None = None
    for stamps in dispatches:
        wall = stamps[::2]
        cpu = stamps[1::2]
        if any(a > b for a, b in pairwise(wall)) or any(
            a > b for a, b in pairwise(cpu)
        ):
            raise ValueError("Thread CPU dispatch timestamps are out of sequence")
        if previous_end is not None and (
            previous_end[0] > wall[0] or previous_end[1] > cpu[0]
        ):
            raise ValueError(
                "Thread CPU dispatch measurements must be ordered and disjoint"
            )
        if first == len(sent) or dequeued[first] != wall[0]:
            raise ValueError("Thread CPU trace does not match packed event timestamps")
        end = first
        while end < len(sent) and (dispatch[end], submit[end]) == (wall[1], wall[2]):
            end += 1
        if end == first:
            raise ValueError("Thread CPU trace does not match packed event timestamps")
        wall_ns = [b - a for a, b in pairwise(wall)]
        cpu_ns = [b - a for a, b in pairwise(cpu)]
        for phase, elapsed, consumed in zip(
            DISPATCH_PHASES, wall_ns, cpu_ns, strict=True
        ):
            wall_samples[phase].append(elapsed)
            cpu_samples[phase].append(consumed)

        dispatch_ns = wall[-1] - wall[0]
        inbox_outside_send = (
            dequeued[first]
            - enqueued[first]
            - (busy_at_dequeue[first] - busy_at_enqueue[first])
        )
        if dispatch_ns >= 1_000_000 or inbox_outside_send >= 1_000_000:
            outliers.append(
                {
                    "first_event": first,
                    "last_event": end - 1,
                    "dispatch_wall_us": dispatch_ns / 1000,
                    "worst_event_latency_us": max(
                        arrivals[i] - sent[i] for i in range(first, end)
                    )
                    / 1000,
                    "phases": {
                        phase: {
                            "wall_us": elapsed / 1000,
                            "thread_cpu_us": consumed / 1000,
                        }
                        for phase, elapsed, consumed in zip(
                            DISPATCH_PHASES, wall_ns, cpu_ns, strict=True
                        )
                    },
                    "first_event_inbox_outside_send_us": inbox_outside_send / 1000,
                    "preceding_gap_wall_us": (
                        None
                        if previous_end is None
                        else (wall[0] - previous_end[0]) / 1000
                    ),
                    "preceding_gap_queue_wait_us": (
                        None
                        if previous_end is None
                        else (wall[0] - max(enqueued[first], previous_end[0])) / 1000
                    ),
                    "preceding_gap_cpu_upper_bound_us": (
                        None
                        if previous_end is None
                        else (cpu[0] - previous_end[1]) / 1000
                    ),
                }
            )
        first = end
        previous_end = (wall[-1], cpu[-1])
    if first != len(sent):
        raise ValueError("Thread CPU trace does not cover every packed event")
    return {
        "phases": {
            phase: {
                "wall_us": distribution(wall_samples[phase]),
                "thread_cpu_us": distribution(cpu_samples[phase]),
            }
            for phase in DISPATCH_PHASES
        },
        "outliers": outliers,
    }


def _elapsed_send_time(
    timestamps: list[int], intervals: list[tuple[int, int]]
) -> list[int]:
    """Measure cumulative time in send calls at each ordered timestamp."""
    completed = 0
    completed_ns = 0
    samples = []
    for timestamp in timestamps:
        while completed < len(intervals) and intervals[completed][1] <= timestamp:
            start, end = intervals[completed]
            completed_ns += end - start
            completed += 1
        partial_ns = (
            max(0, timestamp - intervals[completed][0])
            if completed < len(intervals)
            else 0
        )
        samples.append(completed_ns + partial_ns)
    return samples


def _inbox_totals(
    events: list[tuple[int, int, list[int]]], inbox: list[int], overlap: list[int]
) -> dict[str, int | float]:
    inbox_ns = sum(inbox[i] for _, i, _ in events)
    overlap_ns = sum(overlap[i] for _, i, _ in events)
    return {
        "events": len(events),
        "inbox": inbox_ns / 1000,
        "send_overlap": overlap_ns / 1000,
        "remainder": (inbox_ns - overlap_ns) / 1000,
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
DISPATCH_PHASES = ("route", "prepare", "send")

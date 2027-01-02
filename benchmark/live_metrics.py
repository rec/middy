"""Validate wire events before calculating timing statistics."""

from collections import Counter
from itertools import pairwise
from math import ceil
from statistics import median

from live_instrument import Arrival, Transmission


def payload(sequence: int, mode: str) -> bytes:
    if mode == "clock":
        return b"\xf8"
    if mode == "note":
        return bytes((0x90, sequence % 128, sequence // 128 + 1))
    if mode == "note-pairs":
        pair, release = divmod(sequence, 2)
        return bytes((0x80 if release else 0x90, 36 + pair % 3, 1 + pair // 3))
    if mode == "mixed":
        group, kind = divmod(sequence, 4)
        channel = group // 4096
        note = 36 + group % 64
        velocity = 32 + group // 64 % 64
        if kind == 0:
            return bytes((0x90 | channel, note, velocity))
        if kind == 1:
            return bytes((0xB0 | channel, 16 + group % 32, group // 32 % 128))
        if kind == 2:
            return bytes((0xE0 | channel, group % 128, 48 + group // 128 % 32))
        return bytes((0x80 | channel, note, velocity))
    return bytes((0xB0 + (sequence >> 14), sequence % 128, sequence // 128 % 128))


def distribution(samples_ns: list[int]) -> dict[str, float | int | None]:
    if not samples_ns:
        return dict(samples=0, p50=None, p95=None, p99=None, max=None)
    ordered = sorted(samples_ns)
    return dict(
        samples=len(ordered),
        p50=median(ordered) / 1000,
        p95=ordered[ceil(len(ordered) * 0.95) - 1] / 1000,
        p99=ordered[ceil(len(ordered) * 0.99) - 1] / 1000,
        max=ordered[-1] / 1000,
    )


def compare(
    expected: list[bytes], arrivals: list[Arrival]
) -> tuple[dict[str, int], dict[int, int]]:
    """Match unique wire payloads by sequence, repeated payloads by count."""
    positions = {p: n for n, p in enumerate(expected)}
    if len(positions) == 1 and len(expected) > 1:
        known = [timestamp for timestamp, packet in arrivals if packet in positions]
        matched = min(len(known), len(expected))
        # Clock tick payloads cannot identify which tick was dropped or duplicated.
        stamps = (
            dict(enumerate(known))
            if len(known) == len(expected) == len(arrivals)
            else {}
        )
        if stamps and any(a > b for a, b in pairwise(known)):
            raise ValueError("Clock arrival timestamps are out of sequence")
        return (
            dict(
                expected=len(expected),
                received=len(arrivals),
                lost=len(expected) - matched,
                duplicates=len(known) - matched,
                out_of_order=0,
                unexpected=len(arrivals) - len(known),
            ),
            stamps,
        )
    if len(positions) != len(expected):
        raise ValueError("Benchmark case mixes distinct and repeated expected payloads")
    stamps = {}
    duplicates = unexpected = out_of_order = 0
    highest_sequence = -1
    for timestamp, packet in arrivals:
        sequence = positions.get(packet)
        if sequence is None:
            unexpected += 1
        elif sequence in stamps:
            duplicates += 1
        else:
            if sequence < highest_sequence:
                out_of_order += 1
            highest_sequence = max(highest_sequence, sequence)
            stamps[sequence] = timestamp
    return (
        dict(
            expected=len(expected),
            received=len(arrivals),
            lost=len(expected) - len(stamps),
            duplicates=duplicates,
            out_of_order=out_of_order,
            unexpected=unexpected,
        ),
        stamps,
    )


def timing_row(
    expected: list[bytes],
    arrivals: list[Arrival],
    sent: list[Transmission],
    *,
    interval_ns: int | None = None,
    throughput: bool = False,
    source_indices: list[int] | None = None,
) -> dict[str, object]:
    source_count = len(expected) if source_indices is None else len(sent)
    if [n for n, _, _ in sent] != list(range(source_count)):
        raise ValueError("Send trace does not cover the expected sequence")
    if source_indices is not None and (
        interval_ns is not None
        or len(source_indices) != len(expected)
        or any(n < 0 or n >= source_count for n in source_indices)
    ):
        raise ValueError("Expected output does not map to the send trace")
    counts, matched = compare(expected, arrivals)
    latencies = [
        stamp - sent[n if source_indices is None else source_indices[n]][2]
        for n, stamp in matched.items()
    ]
    if any(n < 0 for n in latencies):
        raise ValueError("A receive timestamp preceded its matching send")
    latency = distribution(latencies)
    fields: dict[str, object] = {**counts}
    if throughput and sent:
        fields["delivered_by_source_end"] = sum(
            t <= sent[-1][2] for t in matched.values()
        )
        fields["drain_ms"] = (
            max(0, max(matched.values(), default=0) - sent[-1][2]) / 1e6
        )
    if len(sent) >= 2:
        source_span = sent[-1][2] - sent[0][2]
        deadline_error = distribution([abs(stamp - due) for _, due, stamp in sent])
        if source_span > 0:
            fields["offered_events_s"] = (len(sent) - 1) * 1e9 / source_span
            delivered = counts["expected"] - counts["lost"]
            delivery_span = (
                max(sent[-1][2], max(matched.values(), default=0)) - sent[0][2]
            )
            fields["delivered_events_s"] = max(delivered - 1, 0) * 1e9 / delivery_span
        fields.update(
            {
                f"send_deadline_{k}_us": v
                for k, v in deadline_error.items()
                if k != "samples"
            }
        )
    fields["sequence_verified"] = len(set(expected)) == len(expected)
    if interval_ns is not None:
        source_intervals = [sent[n + 1][2] - sent[n][2] for n in range(len(sent) - 1)]
        destination_jitter = []
        added_jitter = []
        for n, stamp in matched.items():
            if n + 1 in matched and matched[n + 1] >= stamp:
                destination_interval = matched[n + 1] - stamp
                destination_jitter.append(abs(destination_interval - interval_ns))
                added_jitter.append(abs(destination_interval - source_intervals[n]))
        for name, samples in (
            ("source_jitter", [abs(i - interval_ns) for i in source_intervals]),
            ("added_jitter", added_jitter),
        ):
            fields.update(
                {
                    f"{name}_{k}_us": v
                    for k, v in distribution(samples).items()
                    if k != "samples"
                }
            )
        fields["added_jitter_over_1ms"] = sum(j > 1_000_000 for j in added_jitter)
        summary = distribution(destination_jitter)
    else:
        summary = latency
    if interval_ns is not None or throughput:
        fields.update(
            {f"latency_{k}_us": v for k, v in latency.items() if k != "samples"}
        )
    return {
        **fields,
        **summary,
        "unit": "events/s" if throughput else "us",
        "value": fields.get("delivered_events_s") if throughput else summary["p50"],
    }


def merge_counts(rows: list[dict[str, int]]) -> dict[str, int]:
    totals: Counter[str] = Counter()
    for row in rows:
        totals.update(row)
    return dict(totals)

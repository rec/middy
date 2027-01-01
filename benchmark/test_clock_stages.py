"""Verify stage timing without sending MIDI."""

import pytest

from clock_stages import summarize


def test_summarize_measures_stages_and_attributes_only_slow_ticks() -> None:
    sent = [(0, 0, 0), (1, 2_000_000, 2_000_000)]
    arrivals = [(1_000_000, b"\xf8"), (3_300_000, b"\xf8")]
    columns = [
        [10_000, 2_010_000],
        [20_000, 2_020_000],
        [30_000, 2_030_000],
        [40_000, 3_130_000],
        [50_000, 3_140_000],
        [60_000, 3_150_000],
        [70_000, 3_160_000],
    ]

    row = summarize(sent, arrivals, columns)

    assert row["stages"] == {
        "input": dict(samples=2, p50=10, p95=10, p99=10, max=10),
        "decode": dict(samples=2, p50=10, p95=10, p99=10, max=10),
        "enqueue": dict(samples=2, p50=10, p95=10, p99=10, max=10),
        "inbox": dict(samples=2, p50=555, p95=1100, p99=1100, max=1100),
        "route": dict(samples=2, p50=10, p95=10, p99=10, max=10),
        "prepare": dict(samples=2, p50=10, p95=10, p99=10, max=10),
        "output": dict(samples=2, p50=10, p95=10, p99=10, max=10),
        "delivery": dict(samples=2, p50=535, p95=930, p99=930, max=930),
    }
    assert row["slow_ticks"] == 1
    assert row["slowest_stage_counts"] == dict(
        input=0, decode=0, enqueue=0, inbox=1, route=0, prepare=0, output=0, delivery=0
    )


def test_summarize_rejects_missing_stage_timestamp() -> None:
    with pytest.raises(ValueError, match="every tick"):
        summarize([(0, 0, 0)], [(9, b"\xf8")], [[1]] * 6 + [[]])


def test_summarize_rejects_reordered_sends() -> None:
    with pytest.raises(ValueError, match="sends are missing or out of sequence"):
        summarize([(1, 0, 0)], [(9, b"\xf8")], [[1]] * 7)


def test_summarize_rejects_reordered_arrivals() -> None:
    with pytest.raises(ValueError, match="timestamps are out of sequence"):
        summarize([(0, 0, 0), (1, 2, 2)], [(9, b"\xf8"), (8, b"\xf8")], [[2, 3]] * 7)


def test_summarize_rejects_unexpected_arrival_payload() -> None:
    with pytest.raises(ValueError, match="unexpected payload"):
        summarize([(0, 0, 0)], [(9, b"\xfc")], [[1]] * 7)


def test_summarize_rejects_arrival_before_native_send() -> None:
    with pytest.raises(ValueError, match="precedes the preceding stage"):
        summarize([(0, 0, 0)], [(6, b"\xf8")], [[n] for n in range(1, 8)])

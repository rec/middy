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


@pytest.mark.parametrize(("worst_us", "over_5ms"), [(5000, 0), (5300, 1)])
def test_summarize_attributes_exactly_the_slowest_percent_of_packed_events(
    worst_us: int, over_5ms: int
) -> None:
    expected = [bytes((0x90, n, 127)) for n in range(101)]
    send_times = [n * 10_000_000 for n in range(len(expected))]
    sent = [(n, t, t) for n, t in enumerate(send_times)]
    columns = [send_times.copy() for _ in range(7)]
    columns[-1][-1] += 900_000
    arrivals = [(t + 1_000, p) for t, p in zip(send_times, expected, strict=True)]
    arrivals[-2] = (send_times[-2] + worst_us * 1_000, expected[-2])
    arrivals[-1] = (send_times[-1] + 1_000_000, expected[-1])

    row = summarize(sent, arrivals, columns, expected=expected)

    assert row["slow_events"] == 1
    assert row["slowest_stage_counts"] == dict(
        input=0, decode=0, enqueue=0, inbox=0, route=0, prepare=0, output=0, delivery=1
    )
    assert row["over_5ms_stage_counts"] == dict(
        input=0,
        decode=0,
        enqueue=0,
        inbox=0,
        route=0,
        prepare=0,
        output=0,
        delivery=over_5ms,
    )
    assert row["tail_stage_counts"] == dict(
        input=0, decode=0, enqueue=0, inbox=0, route=0, prepare=0, output=1, delivery=1
    )
    assert row["worst_event"] == {
        "index": 99,
        "total_us": worst_us,
        "stages_us": dict(
            input=0,
            decode=0,
            enqueue=0,
            inbox=0,
            route=0,
            prepare=0,
            output=0,
            delivery=worst_us,
        ),
    }


def test_summarize_rejects_swapped_packed_messages_with_equal_timestamps() -> None:
    expected = [b"\x90\x17\x7f", b"\xb0\x01\x40"]
    sent = [(0, 0, 0), (1, 0, 0)]
    arrivals = [(9, p) for p in reversed(expected)]

    with pytest.raises(ValueError, match="unexpected payload"):
        summarize(sent, arrivals, [[1, 1]] * 7, expected=expected)


def test_summarize_splits_inbox_time_across_synchronous_sends() -> None:
    expected = [bytes((0x90, n, 127)) for n in range(4)]
    sent = [(0, 0, 0), (1, 0, 0), (2, 0, 0), (3, 8_000_000, 8_000_000)]
    arrivals = [
        (t * 1_000_000, p) for t, p in zip((4, 8, 11, 11), expected, strict=True)
    ]
    columns = [
        [t * 1_000_000 for t in values]
        for values in (
            (0, 2, 3, 8),
            (0, 2, 3, 8),
            (0, 2, 3, 8),
            (0, 4, 8, 8),
            (0, 4, 8, 8),
            (1, 5, 9, 9),
            (1, 5, 9, 9),
        )
    ]
    intervals = [
        (1_000_000, 3_000_000),
        (5_000_000, 7_000_000),
        (9_000_000, 10_000_000),
    ]

    row = summarize(
        sent, arrivals, columns, expected=expected, send_intervals=intervals
    )

    assert row["inbox_components"] == {
        "send_overlap": dict(samples=4, p50=500, p95=2000, p99=2000, max=2000),
        "remainder": dict(samples=4, p50=500, p95=3000, p99=3000, max=3000),
    }
    assert row["tail_inbox_totals_us"] == dict(
        events=1, inbox=5000, send_overlap=2000, remainder=3000
    )
    assert row["over_5ms_inbox_totals_us"] == dict(
        events=2, inbox=7000, send_overlap=3000, remainder=4000
    )
    worst = row["worst_event"]
    assert isinstance(worst, dict)
    assert worst["index"] == 2
    assert worst["inbox_components_us"] == dict(send_overlap=2000, remainder=3000)


@pytest.mark.parametrize("intervals", [[(2, 1)], [(1, 4), (3, 5)], [(4, 5), (1, 2)]])
def test_summarize_rejects_invalid_send_intervals(
    intervals: list[tuple[int, int]],
) -> None:
    with pytest.raises(ValueError, match="ordered and disjoint"):
        summarize(
            [(0, 0, 0)],
            [(9, b"\x90\x17\x7f")],
            [[1]] * 7,
            expected=[b"\x90\x17\x7f"],
            send_intervals=intervals,
        )

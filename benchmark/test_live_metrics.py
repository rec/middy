"""Verify live benchmark accounting without opening MIDI ports."""

import pytest

from live_metrics import compare, payload, timing_row
from live_ports import packet_messages


def test_grouped_packet_preserves_message_boundaries() -> None:
    messages = [payload(1, "cc"), payload(2, "cc"), b"\xf8", b"\xf8"]
    assert list(packet_messages(b"".join(messages))) == messages
    with pytest.raises(ValueError, match="Incomplete"):
        list(packet_messages(b"\xb0\x01"))


def test_match_retains_timing_for_unique_events_after_loss_and_reordering() -> None:
    first, dropped, third = (payload(n, "cc") for n in range(3))
    arrivals = [(40, third), (50, first), (60, third), (70, bytes([0xF8]))]
    counts, matched = compare([first, dropped, third], arrivals)
    assert counts == {
        "expected": 3,
        "received": 4,
        "lost": 1,
        "duplicates": 1,
        "out_of_order": 1,
        "unexpected": 1,
    }
    assert matched == {2: 40, 0: 50}


def test_rate_includes_time_to_finish_delivering_the_backlog() -> None:
    first, second = (payload(n, "cc") for n in range(2))
    sent = [(0, 0, 0), (1, 1_000_000, 1_000_000)]
    row = timing_row(
        [first, second], [(500_000, first), (4_000_000, second)], sent, throughput=True
    )
    assert row["offered_events_s"] == pytest.approx(1000)
    assert row["value"] == pytest.approx(250)
    assert row["latency_p99_us"] == pytest.approx(3000)


def test_missing_clock_tick_does_not_produce_positional_jitter() -> None:
    tick = payload(0, "clock")
    sent = [(0, 0, 0), (1, 1_000_000, 1_000_000), (2, 2_000_000, 2_000_000)]
    row = timing_row(
        [tick] * 3, [(10_000, tick), (2_010_000, tick)], sent, interval_ns=1_000_000
    )
    assert row["lost"] == 1
    assert row["sequence_verified"] is False
    assert row["samples"] == 0
    assert row["value"] is None

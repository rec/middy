"""Verify live benchmark accounting without opening MIDI ports."""

import pytest
from middy import events, messages

from live_metrics import compare, payload, timing_row
from live_ports import callback_message, packet_messages
from live_workloads import _consumer


def test_scalar_passthrough_keeps_the_received_message() -> None:
    note = messages.NoteOn(60).replace(
        timestamp=events.Timestamp(ticks=12, clock=events.Clock(identity="source"))
    )
    assert callback_message(note, "passthrough_typed") is note


def test_queue_drain_preserves_order_and_flushes_the_last_batch() -> None:
    batches: list[list[object]] = []
    with _consumer(
        lambda _: pytest.fail("unexpected scalar send"), batches.append
    ) as put:
        for i in range(321):
            put(i)
    assert [v for group in batches for v in group] == list(range(321))
    assert all(1 <= len(group) <= 128 for group in batches)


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
    assert row["delivered_by_source_end"] == 1
    assert row["drain_ms"] == 3


def test_filter_and_fan_out_assign_latency_to_the_source_event() -> None:
    first, second = (payload(n, "cc") for n in range(2))
    sent = [(n, n * 1_000_000, n * 1_000_000) for n in range(3)]
    row = timing_row(
        [first, second],
        [(1_060_000, first), (1_120_000, second)],
        sent,
        throughput=True,
        source_indices=[1, 1],
    )
    assert row["sequence_verified"] is True
    assert row["offered_events_s"] == pytest.approx(1000)
    assert row["latency_p50_us"] == 90
    assert row["latency_max_us"] == 120


def test_sustained_sequence_uses_all_sixteen_channels() -> None:
    assert payload(16_383, "cc") == bytes((0xB0, 127, 127))
    assert payload(16_384, "cc") == bytes((0xB1, 0, 0))
    assert payload(262_143, "cc") == bytes((0xBF, 127, 127))


def test_mixed_sequence_pairs_notes_and_uniquely_identifies_each_event() -> None:
    first_group = [payload(n, "mixed") for n in range(4)]
    assert first_group == [
        b"\x90\x24\x20",
        b"\xb0\x10\x00",
        b"\xe0\x00\x30",
        b"\x80\x24\x20",
    ]
    assert payload(16_384, "mixed") == b"\x91\x24\x20"
    assert payload(262_143, "mixed") == b"\x8f\x63\x5f"
    assert len({payload(n, "mixed") for n in range(262_144)}) == 262_144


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
    assert row["added_jitter_p99_us"] is None


def test_unexpected_clock_payload_invalidates_positional_jitter() -> None:
    tick = payload(0, "clock")
    sent = [(0, 0, 0), (1, 1_000_000, 1_000_000)]
    row = timing_row(
        [tick] * 2,
        [(10_000, tick), (500_000, payload(0, "cc")), (1_010_000, tick)],
        sent,
        interval_ns=1_000_000,
    )
    assert row["unexpected"] == 1
    assert row["p99"] is None
    assert row["added_jitter_p99_us"] is None
    assert row["source_jitter_p99_us"] == 0


def test_clock_trace_rejects_reversed_arrival_timestamps() -> None:
    tick = payload(0, "clock")
    with pytest.raises(ValueError, match="out of sequence"):
        compare([tick, tick], [(200, tick), (100, tick)])


def test_interval_jitter_separates_source_timing_from_delivery() -> None:
    first, second, third = (payload(n, "cc") for n in range(3))
    sent = [(0, 0, 0), (1, 2_000_000, 2_200_000), (2, 4_000_000, 4_200_000)]
    row = timing_row(
        [first, second, third],
        [(500_000, first), (3_700_000, second), (7_200_000, third)],
        sent,
        interval_ns=2_000_000,
    )
    assert row["samples"] == 2
    assert row["p99"] == 1500
    assert row["source_jitter_p50_us"] == 100
    assert row["source_jitter_p99_us"] == 200
    assert row["added_jitter_p50_us"] == 1250
    assert row["added_jitter_p99_us"] == 1500
    assert row["added_jitter_over_1ms"] == 1


def test_interval_jitter_does_not_bridge_a_missing_event() -> None:
    first, second, dropped, fourth = (payload(n, "cc") for n in range(4))
    sent = [(n, n * 2_000_000, n * 2_000_000) for n in range(4)]
    row = timing_row(
        [first, second, dropped, fourth],
        [(10_000, first), (2_020_000, second), (8_000_000, fourth)],
        sent,
        interval_ns=2_000_000,
    )
    assert row["lost"] == 1
    assert row["samples"] == 1
    assert row["added_jitter_max_us"] == 10
    assert row["added_jitter_over_1ms"] == 0

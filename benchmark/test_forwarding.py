import json
import subprocess
import sys
from pathlib import Path

import pytest

import forwarding


def test_clock_pairs_each_tempo_and_source_with_the_minimal_relay() -> None:
    trials = list(forwarding.cases("clock"))
    assert len(trials) == 8
    for bpm, precise in ((120, False), (60, True), (120, True), (240, True)):
        pair = [t for t in trials if t.bpm == bpm and t.precise == precise]
        assert [t.path for t in pair] == ["coremidi", "routing"]
        assert all(
            t.count == 1440 and t.interval_ns == round(60e9 / (24 * bpm)) for t in pair
        )


def test_stage_traces_compare_worker_and_direct_for_the_same_streams() -> None:
    trials = list(forwarding.cases("clock-stages"))
    assert len(trials) == 8
    assert all(t.trace and t.workload == "clock" for t in trials)
    for path in ("routing", "routing-direct"):
        assert [(t.bpm, t.precise) for t in trials if t.path == path] == [
            (120, False),
            (60, True),
            (120, True),
            (240, True),
        ]


@pytest.mark.parametrize("precise", [False, True])
def test_packed_stages_vary_one_factor_from_the_busy_followed_input(
    precise: bool,
) -> None:
    trials = [t for t in forwarding.cases("packed-stages") if t.precise == precise]
    assert len(trials) == 14
    assert all(
        t.trace
        and t.workload == "packed"
        and t.count == 8000
        and t.interval_ns == 125_000
        for t in trials
    )
    assert {(t.condition, t.switch_ms, t.path, t.qos) for t in trials} == {
        ("idle", 5, "routing", "control"),
        ("python_cpu", 5, "routing", "control"),
        ("python_cpu", 1, "routing", "control"),
        ("native_cpu", 5, "routing", "control"),
        ("idle", 5, "routing-direct-batch", "control"),
        ("python_cpu", 5, "routing-direct-batch", "control"),
        ("python_cpu", 1, "routing-direct-batch", "control"),
        ("native_cpu", 5, "routing-direct-batch", "control"),
        ("python_cpu", 5, "ordinary", "control"),
        ("python_cpu", 5, "routing-single", "control"),
        ("python_cpu", 5, "routing-direct", "control"),
        ("python_cpu", 5, "routing", "router"),
        ("python_cpu", 5, "routing", "output"),
        ("python_cpu", 5, "routing", "both"),
    }


def test_cpu_probes_pair_identical_followed_inputs_with_wall_only_traces() -> None:
    trials = list(forwarding.cases("packed-cpu"))
    assert len(trials) == 40
    controls = trials[::2]
    assert controls == [
        t
        for t in forwarding.cases("packed-stages")
        if t.qos == "control" and t.path != "ordinary"
    ]
    for wall, cpu in zip(controls, trials[1::2], strict=True):
        assert wall.trace and not wall.measure_thread_cpu
        assert cpu == wall.model_copy(update={"measure_thread_cpu": True})


def test_routing_comparison_uses_the_same_four_streams_as_rust() -> None:
    trials = list(forwarding.cases("routing"))
    assert all(t.path == "routing" and t.condition == "idle" for t in trials)
    assert [(t.workload, t.count, t.interval_ns) for t in trials] == [
        ("low", 256, 2_000_000),
        ("sustained", 200_000, 10_000),
        ("packed", 8_000, 125_000),
        ("clock", 72, 20_833_333),
    ]


def test_transform_comparison_keeps_the_source_and_load_fixed() -> None:
    trials = list(forwarding.cases("transform"))
    assert trials[::5] == list(forwarding.cases("transform-baseline"))
    assert [t.condition for t in trials[::5]] == ["idle", "python_cpu"]
    for baseline, transforms in ((trials[0], trials[1:5]), (trials[5], trials[6:])):
        assert [t.transform for t in transforms] == [
            "identity",
            "transpose",
            "filter",
            "harmony",
        ]
        assert all(
            t.model_copy(update={"transform": None}) == baseline for t in transforms
        )


def test_transform_wire_expectations_include_corresponding_note_offs() -> None:
    trial = next(forwarding.cases("transform")).model_copy(update={"count": 4})
    filtered = trial.model_copy(update={"transform": "filter"})
    assert forwarding._routed_notes(filtered) == (
        [b"\x90\x24\x01", b"\x80\x24\x01"],
        [0, 1],
    )
    transposed = trial.model_copy(update={"transform": "transpose"})
    assert forwarding._routed_notes(transposed) == (
        [b"\x90\x30\x01", b"\x80\x30\x01", b"\x90\x31\x01", b"\x80\x31\x01"],
        [0, 1, 2, 3],
    )
    harmony = trial.model_copy(update={"transform": "harmony", "count": 2})
    assert forwarding._routed_notes(harmony) == (
        [
            b"\x90\x24\x01",
            b"\x90\x28\x01",
            b"\x90\x2b\x01",
            b"\x80\x24\x01",
            b"\x80\x28\x01",
            b"\x80\x2b\x01",
        ],
        [0, 0, 0, 1, 1, 1],
    )


def test_batch_rate_compares_the_same_sustained_stream_without_probes() -> None:
    worker, direct = forwarding.cases("batch-rate")
    assert worker == forwarding.Trial(
        workload="sustained", path="ordinary", count=200_000, interval_ns=10_000
    )
    assert direct == worker.model_copy(update={"path": "routing-direct-batch"})


def test_audio_trials_keep_the_midi_workers_and_clock_source_fixed() -> None:
    trials = list(forwarding.cases("clock-audio"))
    assert [t.condition for t in trials[:2]] == ["idle", "python_light"]
    assert [forwarding.AUDIO_LOADS[t.condition] for t in trials[2:]] == [
        (64, False),
        (64, True),
        (128, False),
        (128, True),
        (256, False),
        (256, True),
        (0, False),
    ]
    assert all(
        t.path == "routing"
        and t.qos is None
        and t.trace
        and t.precise
        and t.bpm == 120
        and t.count == 720
        and t.interval_ns == round(60e9 / (24 * t.bpm))
        for t in trials
    )


def test_relay_compares_the_same_filters_and_mapping_on_both_executors() -> None:
    trials = list(forwarding.cases("relay"))
    for path in ("callback", "relay-worker"):
        for workload in ("low", "packed"):
            group = [t for t in trials if t.path == path and t.workload == workload]
            assert [(t.channel, t.target) for t in group] == [
                (None, None),
                (1, None),
                (1, 16),
            ]
            assert len({(t.count, t.interval_ns) for t in group}) == 1
    for load in ("idle", "python_light", "realtime_128", "continuous"):
        group = [t for t in trials if t.workload == "clock" and t.condition == load]
        assert {t.path for t in group} == {
            "coremidi",
            "ordinary",
            "relay-worker",
            "callback",
        }
        assert all(t.precise and t.bpm == 120 and t.count == 288 for t in group)


def test_inline_uses_identical_public_forwarding_trials_for_both_modes() -> None:
    trials = list(forwarding.cases("inline"))
    ordinary = [t for t in trials if t.path == "ordinary"]
    inline = [
        t.model_copy(update={"path": "ordinary"}) for t in trials if t.path == "inline"
    ]
    assert len(ordinary) == 10
    assert ordinary == inline
    assert len([t for t in trials if t.path == "coremidi"]) == 6


def test_callback_comparison_pairs_each_stream_and_load_across_four_paths() -> None:
    trials = list(forwarding.cases("callback"))
    paths = {"coremidi", "ordinary", "routing-direct", "callback"}
    assert len(trials) == 44
    for workload in ("low", "packed"):
        assert {t.path for t in trials if t.workload == workload} == paths
    for load in forwarding.cases("clock-audio"):
        group = [
            t for t in trials if t.workload == "clock" and t.condition == load.condition
        ]
        assert {t.path for t in group} == paths
        assert all(
            t.precise
            and not t.trace
            and t.count == 288
            and t.interval_ns == load.interval_ns
            and t.switch_ms == load.switch_ms
            for t in group
        )


def test_callback_comparison_requires_the_benchmark_wheel(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(forwarding.sys, "platform", "darwin")
    monkeypatch.setattr(forwarding.platform, "platform", lambda: "test")
    monkeypatch.setattr(forwarding, "INSTRUMENT", Path(__file__))
    monkeypatch.setattr(forwarding, "CALLBACK_RELAY", None)
    with pytest.raises(SystemExit, match="routing-trace"):
        forwarding.main(forwarding.Options(workload="callback"))


def test_clock_qos_compares_worker_threads_in_forward_and_reverse_order(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    launches = []

    def run(
        command: list[str], *, env: dict[str, str], **kwargs: object
    ) -> subprocess.CompletedProcess[str]:
        case = forwarding.Trial.model_validate_json(command[-1])
        launches.append(
            (
                env.get(forwarding.QOS_ENV),
                env.get(forwarding.DIRECT_ENV),
                env.get("MIDDY_DISABLE_INLINE_FORWARD"),
            )
        )
        row = dict.fromkeys(("lost", "duplicates", "out_of_order", "unexpected"), 0)
        row.update(expected=case.count, received=case.count, cpu_ns=100)
        row["sequence_verified"] = False
        return subprocess.CompletedProcess(command, 0, stdout=json.dumps(row))

    monkeypatch.setattr(forwarding.sys, "platform", "darwin")
    monkeypatch.setattr(forwarding.platform, "platform", lambda: "test")
    monkeypatch.setattr(forwarding, "INSTRUMENT", Path(__file__))
    monkeypatch.setattr(forwarding, "START_TRACE", lambda count: True)
    monkeypatch.setattr(forwarding._core, "_clock_qos", True, raising=False)
    monkeypatch.setattr(forwarding.subprocess, "run", run)
    monkeypatch.setenv(forwarding.DIRECT_ENV, "1")
    monkeypatch.setenv(forwarding.QOS_ENV, "inherited")
    monkeypatch.setenv("MIDDY_DISABLE_INLINE_FORWARD", "1")
    forwarding.main(
        forwarding.Options(workload="clock-qos", trials=2, output_directory=tmp_path)
    )
    rows = json.loads((tmp_path / "clock-qos.json").read_text())
    settings = [
        (condition, qos)
        for condition in ("idle", "python_cpu")
        for qos in ("control", "router", "output", "both")
    ]
    assert [(r["condition"], r["qos"]) for r in rows] == settings + settings[::-1]
    assert all(
        (r["bpm"], r["count"], r["interval_ns"], r["switch_ms"])
        == (120, 720, 20_833_333, 5)
        for r in rows
    )
    assert all(r["precise"] and r["trace"] and r["delivery_valid"] for r in rows)
    assert all(r["path"] == "routing" and r["cpu_ns"] == 100 for r in rows)
    assert launches == [
        (None if r["qos"] == "control" else r["qos"], None, "1") for r in rows
    ]
    forwarding._trial(next(forwarding.cases("routing")))
    assert launches[-1] == (None, None, None)
    worker, direct = list(forwarding.cases("packed-stages"))[:2]
    forwarding._trial(worker)
    forwarding._trial(direct)
    assert launches[-2:] == [(None, None, "1"), (None, "1", "1")]


def test_contention_trials_isolate_switch_intervals_and_validate_clock_counts(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    interval = sys.getswitchinterval()

    def run(command: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
        case = forwarding.Trial.model_validate_json(command[-1])
        row = dict.fromkeys(("lost", "duplicates", "out_of_order", "unexpected"), 0)
        row.update(expected=case.count, received=case.count)
        row["sequence_verified"] = case.workload != "clock"
        return subprocess.CompletedProcess(command, 0, stdout=json.dumps(row))

    monkeypatch.setattr(forwarding.sys, "platform", "darwin")
    monkeypatch.setattr(forwarding.platform, "platform", lambda: "test")
    monkeypatch.setattr(forwarding, "INSTRUMENT", Path(__file__))
    monkeypatch.setattr(forwarding.subprocess, "run", run)
    forwarding.main(
        forwarding.Options(workload="contention", output_directory=tmp_path)
    )
    rows = json.loads((tmp_path / "contention.json").read_text())
    assert len(rows) == 18
    for path in ("individual", "batch-128", "routing"):
        for workload in ("mixed", "clock"):
            trials = [
                r for r in rows if r["path"] == path and r["workload"] == workload
            ]
            assert {(r["condition"], r["switch_ms"]) for r in trials} == {
                ("idle", 5),
                ("python_cpu", 5),
                ("python_cpu", 1),
            }
            assert all(r["delivery_valid"] for r in trials)
            assert all(
                r["sequence_valid"] is (None if workload == "clock" else True)
                for r in trials
            )
    assert sys.getswitchinterval() == interval

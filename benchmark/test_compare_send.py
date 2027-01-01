import json
import subprocess
from pathlib import Path
from types import SimpleNamespace

import pytest

import compare_send
from live_workloads import Case


def test_trial_changes_only_the_child_send_setting(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setenv(compare_send.DIRECT_ENV, "inherited")
    case = Case(library="Middy", workload="output_rate", count=10)
    calls = []

    def run(
        command: list[str], *, env: dict[str, str], **kwargs: object
    ) -> subprocess.CompletedProcess[str]:
        calls.append((command, env))
        return subprocess.CompletedProcess(command, 0, stdout='{"value": 10}')

    monkeypatch.setattr(compare_send.subprocess, "run", run)
    assert compare_send.run_trial(case, "worker") == {"value": 10}
    assert compare_send.run_trial(case, "direct") == {"value": 10}

    (worker, worker_env), (direct, direct_env) = calls
    assert worker == direct
    assert worker[-3:] == ["--child", case.model_dump_json(), "full"]
    assert compare_send.DIRECT_ENV not in worker_env
    assert direct_env == {**worker_env, compare_send.DIRECT_ENV: "1"}
    assert compare_send.os.environ[compare_send.DIRECT_ENV] == "inherited"


@pytest.mark.parametrize("damage", ["lost", "duplicates", "out_of_order", "unexpected"])
def test_sequence_errors_invalidate_delivery_even_with_matching_counts(
    damage: str,
) -> None:
    row = _delivery(6)
    assert compare_send.sequence_error(row, 6) is None
    row[damage] = 1
    assert f"{damage}=1" in (compare_send.sequence_error(row, 6) or "")


def test_repeated_ticks_require_matching_delivery_without_claiming_order() -> None:
    row = _delivery(72)
    row["sequence_verified"] = False
    assert compare_send.sequence_error(row, 72) is not None
    assert compare_send.sequence_error(row, 72, repeated=True) is None
    row["received"] = 71
    assert compare_send.sequence_error(row, 72, repeated=True) is not None


def test_comparison_alternates_pairs_and_preserves_a_failed_trial(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    selected = compare_send.comparison_cases()[:2]
    instrument = tmp_path / "instrument"
    instrument.touch()
    monkeypatch.setattr(compare_send, "INSTRUMENT", instrument)
    monkeypatch.setattr(
        compare_send,
        "sys",
        SimpleNamespace(
            platform="darwin",
            stderr=compare_send.sys.stderr,
            exit=compare_send.sys.exit,
        ),
    )
    monkeypatch.setattr(compare_send, "comparison_cases", lambda: selected)
    calls = []

    def trial(case: Case, path: str) -> dict[str, object]:
        calls.append((case.mode, path))
        row = _delivery(case.count)
        if len(calls) == 1:
            row.update(lost=1, received=case.count - 1, delivered_by_source_end=999)
        return row

    monkeypatch.setattr(compare_send, "run_trial", trial)
    with pytest.raises(SystemExit, match="1 send comparison trials failed"):
        compare_send.main(compare_send.Options(output_directory=tmp_path))

    assert calls == [
        ("typed", "worker"),
        ("typed", "direct"),
        ("typed", "direct"),
        ("typed", "worker"),
        ("typed", "worker"),
        ("typed", "direct"),
        ("raw", "direct"),
        ("raw", "worker"),
        ("raw", "worker"),
        ("raw", "direct"),
        ("raw", "direct"),
        ("raw", "worker"),
    ]
    worker = json.loads((tmp_path / "send-worker.json").read_text())
    direct = json.loads((tmp_path / "send-direct.json").read_text())
    assert [r["trial"] for r in worker] == [1, 2, 3, 1, 2, 3]
    assert [r["pair_position"] for r in direct] == [2, 1, 2, 1, 2, 1]
    assert [r["sequence_valid"] for r in worker] == [
        False,
        True,
        True,
        True,
        True,
        True,
    ]
    assert all(r["sequence_valid"] for r in direct)
    assert worker[0]["lost"] == 1
    output = capsys.readouterr()
    assert "2/3" in output.out
    assert "By end" in output.out
    assert "999" not in output.out
    assert "lost=1" in output.err


def _delivery(count: int) -> dict[str, object]:
    return {
        "expected": count,
        "received": count,
        "sequence_verified": True,
        "lost": 0,
        "duplicates": 0,
        "out_of_order": 0,
        "unexpected": 0,
        "delivered_events_s": 100_000,
        "p99": 30,
        "cpu_ns": 10_000_000,
    }

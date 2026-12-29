import json
from pathlib import Path

from report import report


def test_graph_units_and_loss_warning(tmp_path: Path) -> None:
    rows = [
        dict(
            library="Middy",
            workload="decode_stream",
            batch=8,
            value=200,
            unit="ns/message",
        ),
        dict(
            library="Mido",
            workload="rate_sweep",
            rate_hz=1000,
            value=999,
            latency_p99_us=123,
            unit="events/s",
            lost=1,
        ),
        dict(library="Mido", workload="decode_stream", value=None, reason="a < b"),
    ]
    (tmp_path / "cpu.json").write_text(json.dumps(rows))
    html = report(tmp_path)
    assert "<b>5.00</b>" in html
    assert "<b>123.00</b>" in html
    assert html.count('class="warn"') == 1
    assert "a &lt; b" in html
    assert "higher is better" in html and "lower is better" in html


def test_comparison_matches_workloads_and_indicates_direction(tmp_path: Path) -> None:
    results = tmp_path / "results"
    previous = tmp_path / "results-before"
    for folder, latency, rate in ((previous, 200, 100), (results, 100, 200)):
        folder.mkdir()
        rows = [
            dict(
                library="Middy",
                workload="load",
                condition="python_cpu",
                unit="us",
                value=latency,
            ),
            dict(library="Middy", workload="rate_sweep", unit="events/s", value=rate),
        ]
        (folder / "live-selected.json").write_text(json.dumps(rows[:1]))
        (folder / "live.json").write_text(json.dumps(rows[1:]))
    html = report(results)
    assert html.count("2.00×") == 2
    assert "busy Python thread" in html

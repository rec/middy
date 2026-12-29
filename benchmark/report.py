"""Generate a self-contained HTML comparison from the local benchmark runs."""

import json
from collections import defaultdict
from collections.abc import Sequence
from html import escape
from pathlib import Path
from statistics import median

type Row = dict[str, object]
RESULTS = Path(__file__).resolve().parents[1] / "target/benchmark"
COLORS = {
    "Middy": "#00776b",
    "Mido": "#375bb4",
    "python-rtmidi": "#9d4500",
    "CoreMIDI": "#72528f",
}


def display(value: object) -> str:
    if isinstance(value, float):
        return f"{value:,.2f}" if abs(value) < 1000 else f"{value:,.0f}"
    return escape(str(value)) if value is not None else ""


def chart(title: str, groups: dict[str, dict[str, list[float]]]) -> str:
    if not groups:
        return ""
    ceiling = (
        max(median(values) for series in groups.values() for values in series.values())
        or 1
    )
    parts = [f"<section><h2>{escape(title)}</h2>"]
    for label, series in groups.items():
        parts.append(f"<h3>{escape(label)}</h3>")
        for library, values in sorted(series.items()):
            v = median(values)
            color = COLORS.get(library.split()[0], "#515964")
            parts.append(
                f'<div class="bar"><span>{escape(library)}</span>'
                '<svg viewBox="0 0 500 14" preserveAspectRatio="none" '
                'aria-hidden="true">'
                f'<rect width="{500 * v / ceiling:.3f}" height="14" '
                f'fill="{color}"/></svg>'
                f"<b>{display(v)}</b></div>"
            )
    return "".join(parts) + "</section>"


def graphs(rows: list[Row]) -> str:
    latency: dict[str, dict[str, list[float]]] = defaultdict(lambda: defaultdict(list))
    rates: dict[str, dict[str, list[float]]] = defaultdict(lambda: defaultdict(list))
    batches: dict[str, dict[str, list[float]]] = defaultdict(lambda: defaultdict(list))
    for row in sorted(
        rows,
        key=lambda r: (
            str(r["workload"]),
            r.get("rate_hz") or 1e9,
            r.get("batch") or 0,
        ),
    ):
        workload = row["workload"]
        library = str(row["library"])
        if library == "Middy" and row.get("mode") in ("raw", "typed"):
            library += f" {row['mode']}"
        value = row.get("value")
        if not isinstance(value, (int, float)):
            continue
        if workload == "decode_stream" and row["unit"] == "ns/message" and value > 0:
            batches[f"{row['batch']} messages"][library].append(1000 / value)
        if workload == "rate_sweep" and row.get("latency_p99_us") is not None:
            rate = row.get("rate_hz")
            rates[f"{rate} events/s" if rate else "Unpaced"][library].append(
                float(str(row["latency_p99_us"]))
            )
        if workload in (
            "input_callback",
            "output_latency",
            "passthrough_typed",
            "passthrough_raw",
        ):
            for p in ("p50", "p95", "p99"):
                if row.get(p) is not None:
                    latency[f"{workload} {p}"][library].append(float(str(row[p])))
    return (
        chart("Delivery latency · µs", latency)
        + chart("Forwarding latency by requested rate · p99 µs", rates)
        + chart("Stream decoding · million messages/s", batches)
    )


def table(rows: list[Row], columns: Sequence[str]) -> str:
    keys = [key for key in columns if any(row.get(key) is not None for row in rows)]
    header = "".join(f"<th>{key}</th>" for key in keys)
    body = []
    for row in rows:
        warn = any(
            row.get(k)
            for k in (
                "lost",
                "duplicates",
                "unexpected",
                "out_of_order",
                "error",
                "stream_diagnostics",
            )
        )
        cells = "".join(f"<td>{display(row.get(k))}</td>" for k in keys)
        body.append(f'<tr class="{"warn" if warn else ""}">{cells}</tr>')
    return (
        f'<div class="scroll"><table><thead><tr>{header}</tr></thead>'
        f"<tbody>{''.join(body)}</tbody></table></div>"
    )


def report(results: Path) -> str:
    parts = [
        """<!doctype html><html lang="en"><meta charset="utf-8">
<title>Middy benchmarks</title>
<style>
body{font:16px/1.5 system-ui;color:#162d38;background:white;margin:3vw}
h1,h2,h3{line-height:1.2}h3{font-size:1rem;margin:1.3rem 0 .4rem}
section{max-width:760px;margin:3rem 0}
.bar{display:grid;grid-template-columns:9rem 1fr 7rem;align-items:center}
svg{width:100%;height:14px;background:#f0f3f5}
table,.bar{font-variant-numeric:tabular-nums}b{text-align:right}
.scroll{overflow:auto;max-height:80vh}table{border-collapse:collapse;font-size:14px}
th,td{padding:5px 9px;text-align:right;white-space:nowrap}
th{position:sticky;top:0;background:#dce7ea}
tr:nth-child(even){background:#f3f7f8}tr.warn{background:#ffead3}tr:hover{background:#e2f5ee}
</style><body><h1>Middy benchmarks</h1>
<p>Bars show medians across trials. Timings cover delivered events.
Check the orange rows for loss or sequence errors before comparing speeds.</p>"""
    ]
    all_rows = []
    tables = []
    for name in ("cpu", "rust", "live", "cpu-selected", "live-selected"):
        path = results / f"{name}.json"
        if not path.exists():
            continue
        rows: list[Row] = json.loads(path.read_text())
        if not name.endswith("-selected"):
            all_rows.extend(rows)
        meta = " · ".join(
            str(rows[0][key])
            for key in ("preset", "python", "platform", "system", "versions")
            if rows and key in rows[0]
        )
        parts.append(f'<p><a href="{name}.json">{name}.json</a> {escape(meta)}</p>')
        keys = (
            "workload condition mode stall_ms batch payload_bytes rate_hz "
            "interval_ms bpm "
            "chord_size trial library version value unit "
            "p50 p95 p99 max latency_p99_us "
            "offered_events_s expected received "
            "lost duplicates out_of_order unexpected "
            "stream_diagnostics grouped_packets received_by_250ms "
            "recorded cpu_ns wall_ns reason error"
        ).split()
        ordering = (
            "workload condition stall_ms rate_hz interval_ms bpm "
            "chord_size batch payload_bytes unit library mode trial"
        ).split()
        rows.sort(key=lambda r: tuple((r.get(k) is None, r.get(k)) for k in ordering))
        tables.append(f"<h2>{name.upper()} measurements</h2>" + table(rows, keys))
    if not tables:
        raise ValueError("Run a benchmark first")
    return "".join(parts) + graphs(all_rows) + "".join(tables) + "</body></html>"


if __name__ == "__main__":
    page = RESULTS / "index.html"
    page.write_text(report(RESULTS), encoding="utf-8")
    print(page)

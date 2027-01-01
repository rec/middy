"""Exercise CLI parsing and file operations without launching a MIDI runtime."""

import json
from importlib.util import find_spec
from pathlib import Path

import pytest

pytest.importorskip("tyro", reason="install middy[cli] for CLI tests")
pytest.importorskip("pydantic", reason="install middy[cli] for CLI tests")

from middy import archive, cli, events, messages


@pytest.mark.skipif(
    find_spec("ufor") is not None, reason="requires a base installation"
)
def test_ufor_export_reports_missing_extra_before_reading_input(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    destination = tmp_path / "dump.syx"
    with pytest.raises(SystemExit) as result:
        cli.main(
            [
                "ufor-export",
                str(tmp_path / "missing.json"),
                str(destination),
                "--source-format",
                "tuning-json",
                "--device-id",
                "1",
                "--name",
                "test",
            ]
        )
    assert result.value.code == 2
    assert "Install middy[ufor]" in capsys.readouterr().err
    assert not destination.exists()


def test_inspect_serializes_observed_pitches_as_numbers(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    path = tmp_path / "capture.middy"
    writer = archive.Writer(path)
    writer.write(archive.Stream(id="s", label=""))
    writer.write(messages.NoteOn("Db4", channel=1).replace(stream="s"))
    writer.finish()
    with pytest.raises(SystemExit) as result:
        cli.main(["inspect", str(path), "--format", "archive", "--output", "json"])
    assert result.value.code == 0
    data = json.loads(capsys.readouterr().out)
    assert data["note_state"]["channels"][0]["notes"][0]["note"] == 61


@pytest.mark.parametrize(
    ("options", "planned"),
    [
        ([], 1),
        (["--channel", "1"], 0),
        (["--channel", "1", "--include-nonchannel"], 1),
        (["--no-include-nonchannel"], 0),
    ],
)
def test_route_preview_clock_filter(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], options: list[str], planned: int
) -> None:
    path = tmp_path / "clock.middy"
    writer = archive.Writer(path)
    writer.write(archive.Stream(id="s", label=""))
    writer.write(messages.TimingClock().replace(stream="s"))
    writer.finish()
    with pytest.raises(SystemExit) as result:
        cli.main(
            [
                "route-preview",
                str(path),
                "--stream",
                "s",
                "--encoding",
                "bytes",
                "--destinations",
                "out",
                "--output",
                "json",
                *options,
            ]
        )
    assert result.value.code == 0
    assert json.loads(capsys.readouterr().out)["planned"] == planned


def test_route_preview_is_offline_and_labels_simulated_deliveries(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    path = tmp_path / "capture.middy"
    writer = archive.Writer(path)
    writer.write(archive.Stream(id="s", label=""))
    writer.write(
        (messages.NoteOn(channel=1, note=60, velocity=100)).replace(stream="s")
    )
    writer.finish()
    before = path.read_bytes()
    with pytest.raises(SystemExit) as result:
        cli.main(
            [
                "route-preview",
                str(path),
                "--stream",
                "s",
                "--encoding",
                "bytes",
                "--destinations",
                "out",
                "--remap-channel",
                "16",
                "--output",
                "json",
            ]
        )
    assert result.value.code == 0
    data = json.loads(capsys.readouterr().out)
    assert data["dry_run"] and data["complete"] and data["planned"] == 1
    assert "confirmed" not in data and "channel=16" in data["examples"][0]["preview"]
    assert path.read_bytes() == before
    with pytest.raises(SystemExit) as result:
        cli.main(
            [
                "route-preview",
                str(path),
                "--stream",
                "missing",
                "--encoding",
                "bytes",
                "--destinations",
                "out",
            ]
        )
    assert result.value.code == 2 and capsys.readouterr().err


def test_inspect_validate_compare_exit_status_and_json(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    a = tmp_path / "a.syx"
    b = tmp_path / "b.syx"
    a.write_bytes(b"\xf0\x7d\xf7")
    b.write_bytes(b"\xf0\x01\xf7")
    with pytest.raises(SystemExit) as result:
        cli.main(["inspect", str(a), "--format", "syx", "--output", "json"])
    assert result.value.code == 0
    data = json.loads(capsys.readouterr().out)
    assert data["records"] == 1 and data["message_counts"] == {"SysEx": 1}
    assert data["note_state"]["channels"] == []
    with pytest.raises(SystemExit) as result:
        cli.main(["validate", str(a), "--format", "syx"])
    assert result.value.code == 0
    assert "complete: true" in capsys.readouterr().out
    with pytest.raises(SystemExit) as result:
        cli.main(["compare", str(a), str(b), "--format", "syx", "--output", "json"])
    assert result.value.code == 1
    assert json.loads(capsys.readouterr().out)["differences"] == 1
    a.write_bytes(b"\xf0\x7d")
    with pytest.raises(SystemExit) as result:
        cli.main(["validate", str(a), "--format", "syx", "--output", "json"])
    assert result.value.code == 2
    assert not json.loads(capsys.readouterr().out)["complete"]


def test_cli_reports_bad_arguments_and_missing_files(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    with pytest.raises(SystemExit) as result:
        cli.main(["inspect", str(tmp_path / "missing"), "--format", "syx"])
    assert result.value.code == 2
    assert capsys.readouterr().err
    with pytest.raises(SystemExit) as result:
        cli.main(["inspect", "file", "--format", "syx", "--detail-limit", "0"])
    assert result.value.code == 2
    assert capsys.readouterr().err
    with pytest.raises(SystemExit) as result:
        cli.main(["--help"])
    assert result.value.code == 0
    assert "compare" in capsys.readouterr().out


def test_cli_identity_maps_and_quality_verdict(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    for s in ["a", "b"]:
        writer = archive.Writer(tmp_path / s)
        clock = events.Clock(identity=f"clock-{s}")
        writer.write(clock)
        writer.write(archive.Stream(id=s, label="", clock_identity=clock.identity))
        writer.write((messages.TimingClock()).replace(stream=s))
        writer.write(archive.Gap(stream=s, lost=1, reason="loss"))
        writer.finish()
    with pytest.raises(SystemExit) as result:
        cli.main(
            [
                "compare",
                str(tmp_path / "a"),
                str(tmp_path / "b"),
                "--format",
                "archive",
                "--source-map",
                "a",
                "b",
                "--clock-map",
                "clock-a",
                "clock-b",
            ]
        )
    assert result.value.code == 0
    capsys.readouterr()
    with pytest.raises(SystemExit) as result:
        cli.main(
            ["validate", str(tmp_path / "a"), "--format", "archive", "--output", "json"]
        )
    assert result.value.code == 1
    assert json.loads(capsys.readouterr().out)["quality_problems"]["lost_events"] == 1


@pytest.mark.parametrize(
    "options,reason",
    [
        (["--source-format", "scala"], "Scala requires"),
        (["--source-format", "tuning-json", "--root-note", "69"], "own reference"),
        (
            [
                "--source-format",
                "tuning-json",
                "--first-note",
                "70",
                "--last-note",
                "69",
            ],
            "first note",
        ),
    ],
)
def test_ufor_source_choices_are_explicit_and_consistent(
    options: list[str],
    reason: str,
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
) -> None:
    with pytest.raises(SystemExit) as result:
        cli.main(
            [
                "ufor-export",
                str(tmp_path / "absent"),
                str(tmp_path / "dump.syx"),
                "--device-id",
                "1",
                "--program",
                "0",
                "--name",
                "test",
                *options,
            ]
        )
    assert result.value.code == 2 and reason in capsys.readouterr().err


def test_ufor_export_rejects_broadcast_before_reading_source(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
) -> None:
    with pytest.raises(SystemExit) as result:
        cli.main(
            [
                "ufor-export",
                str(tmp_path / "absent"),
                str(tmp_path / "dump.syx"),
                "--source-format",
                "tuning-json",
                "--device-id",
                "127",
                "--program",
                "2",
                "--name",
                "test",
            ]
        )
    assert result.value.code == 2 and capsys.readouterr().err
    assert not (tmp_path / "dump.syx").exists()

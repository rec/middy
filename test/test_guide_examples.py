"""Exercise the examples readers copy from the Markdown guides."""

import re
import subprocess
import sys
from pathlib import Path
from types import CodeType, SimpleNamespace

import pytest

import middy as md

ROOT = Path(__file__).resolve().parents[1]
GUIDES = [
    ROOT / "README.md",
    ROOT / "README.ai.md",
    *sorted((ROOT / "doc").glob("*.md")),
]


def python_blocks(path: Path) -> list[CodeType]:
    text = path.read_text(encoding="utf-8")
    return [
        compile("\n" * text.count("\n", 0, m.start(1)) + m[1], str(path), "exec")
        for m in re.finditer(r"^```python\n(.*?)^```$", text, re.M | re.S)
    ]


@pytest.mark.parametrize("path", GUIDES, ids=lambda path: path.name)
def test_guide_syntax_and_local_links(path: Path) -> None:
    python_blocks(path)
    text = path.read_text(encoding="utf-8")
    for link in re.findall(r"\]\(([^)]+)\)", text):
        base = path.parent
        for kind in ("tree", "blob"):
            prefix = f"https://github.com/rec/middy/{kind}/main/"
            if link.startswith(prefix):
                base = ROOT
                link = link.removeprefix(prefix)
        if "://" not in link:
            target = link.partition("#")[0]
            assert (base / target).exists(), link


def test_play_notes_guide(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(md, "Output", md.testing.Output)
    examples = python_blocks(ROOT / "doc/examples.md")
    assert examples
    for example in examples:
        exec(example, {})


@pytest.fixture
def output(monkeypatch: pytest.MonkeyPatch) -> md.testing.Output:
    device = SimpleNamespace(name="VL70 Synth")

    class Output(md.testing.Output):
        def ports(self) -> list[SimpleNamespace]:
            return [device]

        def connect(self, port: SimpleNamespace) -> "Output":
            assert port is device
            return self

    sink = Output()
    monkeypatch.setattr(md, "Output", lambda: sink)
    monkeypatch.setattr("builtins.input", lambda prompt: device.name)
    return sink


def test_readme(output: md.testing.Output) -> None:
    (play,) = python_blocks(ROOT / "README.md")
    exec(play, {})
    assert output.clock.now_ns == 500_000_000
    on, off = output.drain_packets()
    assert isinstance(on, bytes) and isinstance(off, bytes)
    assert on[:2] == b"\x90\x3c"
    assert off[:2] == b"\x80\x3c"


def test_restore_guide(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, output: md.testing.Output
) -> None:
    monkeypatch.chdir(tmp_path)
    md.write([md.SysEx(b"\x7d\x01"), md.SysEx(b"\x7d\x02")], "backup.syx")
    restore = python_blocks(ROOT / "doc/sysex-dumps.md")[-1]
    exec(restore, {})
    assert output.drain_packets() == [b"\xf0\x7d\x01\xf7", b"\xf0\x7d\x02\xf7"]
    assert output.clock.now_ns == 200_000_000


def test_file_guide(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, output: md.testing.Output
) -> None:
    monkeypatch.chdir(tmp_path)
    md.write(
        [
            md.smf.Header(format=0, tracks=1, division=480),
            md.smf.Event(track=0, tick=240, record=md.NoteOn(60, channel=1)),
            md.smf.Event(track=0, tick=480, record=md.NoteOff(60, channel=1)),
            md.smf.Event(track=0, tick=480, record=md.smf.Meta(kind=47, data=b"")),
        ],
        "song.mid",
    )

    play, transpose, validate, clip = python_blocks(ROOT / "doc/files.md")
    exec(play, {})
    assert output.clock.deadlines_ns[0] == 250_000_000
    exec(transpose, {})
    with md.Reader("song-up.mid") as reader:
        assert any(
            isinstance(m, md.smf.Event) and m.record == md.NoteOn(72, channel=1)
            for m in reader
        )
    exec(validate, {})
    namespace: dict[str, object] = {}
    exec(clip, namespace)
    items = namespace["items"]
    assert isinstance(items, list) and len(items) == 2
    assert items[0].timestamp.seconds == md.events.Rational(numerator=1, denominator=2)

    assert items[1].timestamp.seconds == md.events.Rational(numerator=1, denominator=1)


def test_tuning_guide(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, output: md.testing.Output
) -> None:
    pytest.importorskip("ufor")
    monkeypatch.chdir(tmp_path)
    create, select = python_blocks(ROOT / "doc/tuning.md")
    exec(create, {})
    with md.Reader("just-three.syx") as reader:
        (dump,) = reader
        assert isinstance(dump, md.SysEx)
        assert md.tuning.decode(dump) is not None
    exec(select, {})
    packets = output.drain_packets()
    assert packets[0] == b"\xf0" + dump.data + b"\xf7"
    assert isinstance(packets[1], bytes)
    assert packets[1][:2] == b"\xb0\x65"


def test_testing_guide(tmp_path: Path) -> None:
    guide = (ROOT / "doc/testing.md").read_text(encoding="utf-8")
    module = tmp_path / "test_examples.py"
    blocks = re.findall(r"^```python\n(.*?)^```$", guide, re.M | re.S)
    module.write_text("\n".join(blocks), encoding="utf-8")
    subprocess.run(
        [sys.executable, "-P", "-m", "pytest", "-q", module.name],
        cwd=tmp_path,
        check=True,
        timeout=60,
    )

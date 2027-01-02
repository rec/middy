"""Exercise the examples readers copy from the Markdown guides."""

import re
import subprocess
import sys
from contextlib import nullcontext
from functools import partial
from pathlib import Path
from threading import Timer
from types import CodeType, SimpleNamespace

import pytest

import middy as md

ROOT = Path(__file__).resolve().parents[1]
GUIDES = [
    ROOT / "README.md",
    *sorted((ROOT / "doc").glob("*.md")),
]


def python_blocks(path: Path, *, section: str | None = None) -> list[CodeType]:
    text = path.read_text(encoding="utf-8")
    start = 0
    end = len(text)
    if section is not None:
        heading = re.search(rf"^## {re.escape(section)}$", text, re.M)
        assert heading is not None, section
        start = heading.end()
        next_heading = re.search(r"^## ", text[start:], re.M)
        if next_heading is not None:
            end = start + next_heading.start()
    return [
        compile("\n" * text.count("\n", 0, m.start(1)) + m[1], str(path), "exec")
        for m in re.compile(r"^```python\n(.*?)^```$", re.M | re.S).finditer(
            text, start, end
        )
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
            target, _, anchor = link.partition("#")
            destination = base / target if target else path
            assert destination.exists(), link
            if anchor and destination.suffix == ".md":
                headings = re.findall(
                    r"^#{1,6} (.+)$", destination.read_text(encoding="utf-8"), re.M
                )
                slugs = [
                    re.sub(r"[^\w -]", "", h.lower()).replace(" ", "-")
                    for h in headings
                ]
                assert anchor in slugs, link


@pytest.mark.parametrize(
    "section",
    [
        "1. Play middle C for half a second",
        "2. Play a tune in 120 bpm",
        "10. Bend one note of an MPE chord",
        "Select a program and bank",
        "Change a tuning note",
        "Send controller values",
        "Step an RPN or NRPN parameter",
        "Send native MIDI 2 messages",
        "Assemble UMP and report an unfinished dump",
        "Inspect packet framing and validate MIDI-file metadata",
        "Map two clocks",
        "Inspect one input universe",
    ],
)
def test_practical_guide_without_devices(
    section: str, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(md, "Output", md.testing.Output)
    examples = python_blocks(ROOT / "doc/examples.md", section=section)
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


@pytest.mark.parametrize("block", [0, 1])
def test_transpose_skips_out_of_range_notes(
    block: int, monkeypatch: pytest.MonkeyPatch
) -> None:
    examples = python_blocks(
        ROOT / "doc/examples.md", section="4. Transpose a keyboard up an octave"
    )
    messages = [
        md.NoteOn(115),
        md.NoteOn(116),
        md.PolyPressure(116, 20),
        md.NoteOn(116, 0),
        md.NoteOff(116),
        md.NoteOff(115),
        md.ControlChange(7, 24),
    ]
    keyboard = SimpleNamespace(items=lambda: iter(messages)) if block else messages
    synth = md.testing.Output()
    monkeypatch.setattr(md, "Input", lambda: nullcontext(keyboard))
    monkeypatch.setattr(md, "Output", lambda: synth)
    exec(examples[block], {})
    assert synth.drain_packets() == [b"\x90\x7f\x5a", b"\x80\x7f\x00", b"\xb0\x07\x18"]


def test_virtual_port_example_connects_exact_source(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    (example,) = python_blocks(
        ROOT / "doc/examples.md", section="Create a virtual MIDI port"
    )
    port = SimpleNamespace(name="")
    output = md.testing.Output()
    note = md.NoteOn(60)

    def create_virtual(name: str) -> md.testing.Output:
        port.name = name
        return output

    def connect(selected: SimpleNamespace) -> nullcontext[SimpleNamespace]:
        assert selected is port
        return nullcontext(SimpleNamespace(receive=lambda *, timeout: note))

    receiver = SimpleNamespace(
        ports=lambda: [SimpleNamespace(name=f"{port.name}-other"), port],
        connect=connect,
    )
    monkeypatch.setattr(
        md, "Output", lambda: SimpleNamespace(create_virtual=create_virtual)
    )
    monkeypatch.setattr(md, "Input", lambda: receiver)
    exec(example, {})
    assert output.drain_packets() == [b"\x90\x3c\x5a", b"\x80\x3c\x00"]


def test_cancel_example_receives_again(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    (example,) = python_blocks(
        ROOT / "doc/examples.md", section="Cancel a receive without closing the input"
    )
    source = md.testing.Input(stream="keys")
    assert source.inject(b"\x90\x3c\x5a", clock=md.Clock(identity="test"))
    monkeypatch.setattr(md, "Input", lambda: nullcontext(source))

    def expire(timer: Timer) -> None:
        timer.interval = 0
        timer.run()

    monkeypatch.setattr(Timer, "start", expire)
    monkeypatch.setattr(Timer, "join", lambda self: None)
    exec(example, {})
    assert capsys.readouterr().out.startswith("Receive cancelled\n")
    assert source.receive() is None


def test_note_names() -> None:
    (example,) = python_blocks(ROOT / "doc/index.md", section="Note names")
    exec(example, {})


def test_readme_intro(output: md.testing.Output) -> None:
    (example,) = python_blocks(ROOT / "README.md", section="What is it?")
    exec(example, {})
    assert output.clock.now_ns == 500_000_000
    assert output.drain_packets() == [b"\x90\x3c\x5a", b"\x80\x3c\x00"]


def test_readme(output: md.testing.Output, monkeypatch: pytest.MonkeyPatch) -> None:
    (play,) = python_blocks(ROOT / "README.md", section="How's the code?")
    examples = {}
    exec(play, examples)
    assert output.clock.now_ns == 1_500_000_000
    assert output.drain_packets() == [b"\x90\x3c\x5a", b"\x80\x3c\x00"] * 3

    keyboard = [md.NoteOn(60), md.NoteOff(60), md.NoteOn(120)]
    monkeypatch.setattr(md, "Input", lambda: nullcontext(keyboard))
    examples["transpose_up_one_octave"]()
    assert output.drain_packets() == [b"\x90\x48\x5a", b"\x80\x48\x00"]

    synth = md.testing.Output()
    monkeypatch.setattr(md, "Output", lambda: synth)
    messages = [
        md.NoteOn(59, channel=1),
        md.NoteOn(60, channel=1),
        md.NoteOff(59, channel=1),
        md.NoteOff(60, channel=1),
        md.ControlChange(7, 24, channel=1),
        md.SysEx(b"\x7d"),
    ]

    def split_input(*, channel: tuple[int, None]) -> nullcontext:
        assert channel == (1, None)
        return nullcontext(messages)

    monkeypatch.setattr(md, "Input", split_input)
    examples["split_on_c4"]()
    assert synth.drain_packets() == [
        b"\xc1\x21",
        b"\xc2\x50",
        b"\x91\x3b\x5a",
        b"\x92\x3c\x5a",
        b"\x81\x3b\x00",
        b"\x82\x3c\x00",
        b"\xb1\x07\x18",
        b"\xb2\x07\x18",
        b"\xf0\x7d\xf7",
    ]


def test_restore_guide(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, output: md.testing.Output
) -> None:
    monkeypatch.chdir(tmp_path)
    md.write([md.SysEx(b"\x7d\x01"), md.SysEx(b"\x7d\x02")], "backup.syx")
    restore = python_blocks(ROOT / "doc/sysex-dumps.md")[-1]
    exec(restore, {})
    assert output.drain_packets() == [b"\xf0\x7d\x01\xf7", b"\xf0\x7d\x02\xf7"]
    assert output.clock.now_ns == 200_000_000


@pytest.mark.parametrize("names", [[], ["Other VL70 Synth"], ["VL70 Synth"] * 2])
def test_restore_guide_rejects_missing_or_ambiguous_port(
    names: list[str], monkeypatch: pytest.MonkeyPatch, output: md.testing.Output
) -> None:
    monkeypatch.setattr(
        type(output), "ports", lambda self: [SimpleNamespace(name=n) for n in names]
    )
    restore = python_blocks(ROOT / "doc/sysex-dumps.md")[-1]
    with pytest.raises(ValueError):
        exec(restore, {})
    assert output.drain_packets() == []


def test_archive_recovery_guide(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.chdir(tmp_path)
    original = Path("damaged.middy")
    title = md.archive.Metadata(key="title", data=b"Rehearsal")
    md.write([title], original)
    original.write_bytes(original.read_bytes()[:-1])
    (recover,) = python_blocks(
        ROOT / "doc/archive-format.md", section="Recover a damaged recording"
    )
    exec(recover, {})
    with md.archive.Reader("salvage.middy") as reader:
        assert next(reader) == title
        with pytest.raises(OSError, match="incomplete capture"):
            next(reader)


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

    _, play_smf, _, play_clip = python_blocks(
        ROOT / "doc/examples.md",
        section="Convert already-parsed file records into timed messages",
    )
    Path("song.mid").rename("performance.mid")
    entries = namespace["entries"]
    assert isinstance(entries, list)
    md.write(
        [md.clip.Entry(tick=t, in_sequence=s, message=m) for t, s, m in entries],
        "performance.clip",
    )
    for example, delay in [(play_smf, 250_000_000), (play_clip, 500_000_000)]:
        clock = md.testing.ManualClock()
        monkeypatch.setattr(md, "Output", partial(md.testing.Output, clock=clock))
        exec(example, {})
        assert clock.deadlines_ns[0] == delay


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


def test_practical_guide_just_intonation(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    pytest.importorskip("ufor")
    monkeypatch.chdir(tmp_path)
    (example,) = python_blocks(
        ROOT / "doc/examples.md", section="9. Export a just-intonation tuning"
    )
    exec(example, {})
    with md.Reader("just-three.syx") as reader:
        (dump,) = reader
    assert isinstance(dump, md.SysEx)
    decoded = md.tuning.decode(dump)
    assert decoded is not None and isinstance(decoded.message, md.tuning.BulkDump)
    assert isinstance(decoded.message.table.values[68], md.tuning.NoChange)
    assert decoded.message.table.values[69] == md.tuning.Pitch(semitone=69, fraction=0)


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

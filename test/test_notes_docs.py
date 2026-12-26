"""Check the notes reference against the public APIs and installed wheel."""

import ast
import re
from importlib.util import module_from_spec, spec_from_file_location
from inspect import getdoc
from pathlib import Path

from middy import notes

ROOT = Path(__file__).resolve().parents[1]
spec = spec_from_file_location("generate_docs", ROOT / "scripts/generate_docs.py")
assert spec is not None and spec.loader is not None
generate_docs = module_from_spec(spec)
spec.loader.exec_module(generate_docs)


def test_generated_notes_docs_are_current() -> None:
    for path, expected in generate_docs.outputs().items():
        assert path.read_text(encoding="utf-8") == expected, (
            f"Run just docs to update {path}"
        )


def test_each_section_has_a_rust_target() -> None:
    src = ROOT / "crates/middy/src"
    targets = set()
    for path in ("lib.rs", "notes.rs", "notes/pitch.rs"):
        targets.update(
            re.findall(
                r"notes_doc!\(([\w.]+)\)", (src / path).read_text(encoding="utf-8")
            )
        )
    assert targets == set(
        generate_docs.read_sections(generate_docs.SOURCE.read_text(encoding="utf-8"))
    )


def test_help_matches_notes_stub() -> None:
    tree = ast.parse((ROOT / "middy/notes.pyi").read_text(encoding="utf-8"))
    assert getdoc(notes) == ast.get_docstring(tree)
    for cls in tree.body:
        if not isinstance(cls, ast.ClassDef) or cls.name.startswith("_"):
            continue
        runtime = getattr(notes, cls.name)
        assert getdoc(runtime) == ast.get_docstring(cls)
        for member in cls.body:
            if not isinstance(member, ast.FunctionDef):
                continue
            doc = ast.get_docstring(member)
            if member.name in ("__init__", "__new__"):
                assert doc and doc in (getdoc(runtime) or "")
            elif member.name == "__call__" or not member.name.startswith("_"):
                assert doc and doc == getdoc(getattr(runtime, member.name))


def test_notes_python_examples() -> None:
    source = generate_docs.SOURCE
    examples = re.findall(
        r"^```python\n(.*?)^```", source.read_text(encoding="utf-8"), re.M | re.S
    )
    assert examples
    for example in examples:
        exec(compile(example, str(source), "exec"), {})


def test_pitch_constants_are_discoverable_but_excluded_from_wildcard_imports() -> None:
    stub = (ROOT / "middy/notes.pyi").read_text(encoding="utf-8")
    aliases = set(re.findall(r"^(\w+): Final\[Note\]", stub, re.M))
    assert {"C4", "cs4", "Db4", "C_1"} <= aliases
    assert aliases <= set(dir(notes))
    assert aliases.isdisjoint(notes.__all__)
    assert all(isinstance(getattr(notes, n), notes.Note) for n in aliases)

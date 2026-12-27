"""Check the API reference against the public stubs and installed wheel."""

import ast
import re
from importlib import import_module
from importlib.util import module_from_spec, spec_from_file_location
from inspect import Parameter, getdoc, isfunction, signature
from pathlib import Path
from types import ModuleType

import pytest

from middy import NoteNamer, Output, PlaybackReport, UmpPacket, notes, testing

ROOT = Path(__file__).resolve().parents[1]
spec = spec_from_file_location("generate_docs", ROOT / "scripts/generate_docs.py")
assert spec is not None and spec.loader is not None
generate_docs = module_from_spec(spec)
spec.loader.exec_module(generate_docs)


def test_generated_docs_are_current() -> None:
    for path, expected in generate_docs.outputs().items():
        assert path.read_text(encoding="utf-8") == expected, (
            f"Run just docs to update {path}"
        )


def test_send_help_uses_public_module_and_short_signature() -> None:
    send = Output.send
    assert send.__module__ == "middy.midi"
    displayed = signature(send)
    assert displayed.return_annotation is PlaybackReport
    assert str(displayed.replace(return_annotation=displayed.empty)) == (
        "(self, *values, origin=None, mappings=None, cancel=None, "
        "allow_rounding=False, metrics=False)"
    )
    assert "values" in send.__annotations__


def test_namer_instance_keeps_its_call_signature() -> None:
    assert list(signature(NoteNamer()).parameters) == ["note"]


def test_packet_help_preserves_the_return_choices() -> None:
    assert (
        signature(testing.Output.take_packet).return_annotation
        == bytes | UmpPacket | None
    )


def test_each_notes_section_has_a_rust_target() -> None:
    src = ROOT / "crates/middy/src"
    targets = set()
    for path in ("lib.rs", "notes.rs", "notes/pitch.rs"):
        targets.update(
            re.findall(
                r"notes_doc!\(([\w.]+)\)", (src / path).read_text(encoding="utf-8")
            )
        )
    source = ROOT / "doc/api/notes.md"
    assert targets == set(
        generate_docs.read_sections(source.read_text(encoding="utf-8"))
    )


def test_help_matches_public_api() -> None:
    errors = []
    for path in sorted((ROOT / "middy").glob("*.py")):
        if path.stem.startswith("_") and path.stem != "__init__":
            continue
        module = import_module(
            "middy" if path.stem == "__init__" else f"middy.{path.stem}"
        )
        assert (generate_docs.API / (module.__name__.split(".")[-1] + ".md")).exists()
        stub = path.with_suffix(".pyi")
        tree = ast.parse((stub if stub.exists() else path).read_text(encoding="utf-8"))
        assert getdoc(module) == ast.get_docstring(tree)
        errors.extend(compare_docs(module, tree))
    assert not errors, "Help differs for " + " ".join(errors)


def compare_docs(module: ModuleType, tree: ast.Module) -> list[str]:
    errors = []
    for cls in tree.body:
        if not isinstance(cls, (ast.ClassDef, ast.FunctionDef)) or cls.name.startswith(
            "_"
        ):
            continue
        runtime = getattr(module, cls.name)
        key = f"{module.__name__}.{cls.name}"
        if runtime.__module__ != module.__name__:
            errors.append(f"{key} in {runtime.__module__}")
        if isfunction(runtime) or hasattr(runtime, "model_fields"):
            check_signature(runtime)
        if not ast.get_docstring(cls) or getdoc(runtime) != ast.get_docstring(cls):
            errors.append(key)
        if not isinstance(cls, ast.ClassDef):
            continue
        for member in cls.body:
            if not isinstance(member, ast.FunctionDef):
                continue
            doc = ast.get_docstring(member)
            if member.name in ("__init__", "__new__") and doc:
                assert doc in (getdoc(runtime) or "")
            elif member.name == "__call__" or not member.name.startswith("_"):
                if member.name == "model_post_init":
                    continue
                if member.name in getattr(runtime, "model_fields", {}):
                    assert doc and " ".join(doc.split()) in " ".join(
                        (getdoc(runtime) or "").split()
                    )
                    continue
                if key == "middy.messages.Message" and member.name == "replace":
                    # The abstract stub describes an operation on concrete messages.
                    assert doc and all(
                        getdoc(c.replace) == doc for c in runtime.__subclasses__()
                    )
                    continue
                attr = getattr(runtime, member.name, None)
                if isfunction(attr):
                    check_signature(attr)
                if not doc or doc != getdoc(attr):
                    errors.append(f"{key}.{member.name}")
    return errors


def check_signature(value: object) -> None:
    assert callable(value)
    assert not value.__module__.startswith("middy._")
    for parameter in signature(value).parameters.values():
        assert parameter.annotation is Parameter.empty, value


@pytest.mark.parametrize(
    ("source", "example"),
    [
        (source, example)
        for source in sorted(generate_docs.API.glob("*.md"))
        for example in re.findall(
            r"^```python\n(.*?)^```", source.read_text(encoding="utf-8"), re.M | re.S
        )
    ],
    ids=lambda value: value.stem if isinstance(value, Path) else "example",
)
def test_python_examples(
    source: Path, example: str, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.chdir(tmp_path)
    exec(compile(example, str(source), "exec"), {})


def test_rust_reference_examples_are_standalone_without_rustdoc() -> None:
    for path in generate_docs.API.glob("*.md"):
        for language, code in re.findall(
            r"^```(rust[^\n]*|no_run)\n(.*?)^```",
            path.read_text(encoding="utf-8"),
            re.M | re.S,
        ):
            if "compile_fail" in language:
                continue
            assert "fn main()" in code, path
            assert not re.search(r"^\s*#(?: |$)", code, re.M), path


def test_pitch_constants_are_discoverable_but_excluded_from_wildcard_imports() -> None:
    stub = (ROOT / "middy/notes.pyi").read_text(encoding="utf-8")
    aliases = set(re.findall(r"^(\w+): Final\[Note\]", stub, re.M))
    assert {"C4", "cs4", "Db4", "C_1"} <= aliases
    assert aliases <= set(dir(notes))
    assert aliases.isdisjoint(notes.__all__)
    assert all(isinstance(getattr(notes, n), notes.Note) for n in aliases)

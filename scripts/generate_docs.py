"""Build the notes API reference from doc/api/notes.md."""

import ast
import re
from pathlib import Path
from textwrap import indent

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "doc/api/notes.md"


def main() -> None:
    for path, content in outputs().items():
        if not path.exists() or path.read_text(encoding="utf-8") != content:
            path.write_text(content, encoding="utf-8")


def outputs() -> dict[Path, str]:
    sections = read_sections(SOURCE.read_text(encoding="utf-8"))
    python = {k: render(v, "python") for k, v in sections.items()}
    for key in ("Note", "NoteNamer", "Tracker"):
        intro, _, examples = python[key].partition("\n\n>>> ")
        python[key] = intro + "\n\n" + python[f"{key}.new"]
        if examples:
            python[key] += "\n\n>>> " + examples
    rust = [
        "// Generated from doc/api/notes.md by scripts/generate_docs.py.",
        "macro_rules! notes_doc {",
    ]
    for key, body in sections.items():
        text = render(body, "rust")
        rust.append(f'    ({key}) => {{ r##"{text}"## }};')
        if key in ("Note", "Tracker"):
            rust.append(f'    (python {key}) => {{ r##"{python[key]}"## }};')
    rust.append("}")
    result = {ROOT / "crates/middy/src/notes/docs.rs": "\n".join(rust) + "\n"}
    for path in (ROOT / "middy/notes.pyi", ROOT / "middy/notes.py"):
        result[path] = update_python(path.read_text(encoding="utf-8"), python)
    return result


def read_sections(markdown: str) -> dict[str, str]:
    """Use module, type and member headings as documentation keys."""
    sections: dict[str, str] = {}
    owner = ""
    for heading in re.split(r"(?=^#{1,3} \w+\s*$)", markdown, flags=re.M):
        if not heading.strip():
            continue
        title, _, body = heading.partition("\n")
        level, key = title.split()
        if level == "###":
            key = f"{owner}.{key}"
        else:
            owner = key
        if key in sections or not body.strip():
            raise ValueError(f"Duplicate or empty documentation for {key}")
        sections[key] = body.strip()
    return sections


def render(body: str, language: str) -> str:
    """Keep examples for the target language, using prompts for Python help."""

    def example(match: re.Match[str]) -> str:
        if match[1] != language:
            return ""
        if language == "python":
            return indent(match[2], ">>> ")
        return match[0]

    text = re.sub(r"^```(python|rust)\n(.*?)\n```$", example, body, flags=re.M | re.S)
    return re.sub(r"\n{3,}", "\n\n", text).strip()


def update_python(source: str, docs: dict[str, str]) -> str:
    """Replace docstrings without rewriting signatures, comments or code."""
    lines = source.splitlines(keepends=True)
    tree = ast.parse(source)
    edits: list[tuple[int, int, str]] = []

    def document(node: ast.Module | ast.ClassDef | ast.FunctionDef, key: str) -> None:
        first = node.body[0]
        padding = "" if isinstance(node, ast.Module) else " " * (node.col_offset + 4)
        body = docs[key]
        if "\n" in body:
            body += "\n"
        literal = indent(f'"""{body}"""', padding) + "\n"
        start = first.lineno - 1
        if ast.get_docstring(node) is not None:
            edits.append((start, first.end_lineno or first.lineno, literal))
        elif isinstance(node, ast.FunctionDef) and lines[start].endswith(": ...\n"):
            signature = lines[start].removesuffix(" ...\n")
            edits.append((start, start + 1, signature + "\n" + literal))
        else:
            if isinstance(first, ast.FunctionDef) and first.decorator_list:
                start = first.decorator_list[0].lineno - 1
            edits.append((start, start, literal))

    document(tree, "notes")
    for cls in tree.body:
        if not isinstance(cls, ast.ClassDef) or cls.name.startswith("_"):
            continue
        document(cls, cls.name)
        for method in cls.body:
            if not isinstance(method, ast.FunctionDef):
                continue
            name = {"__new__": "new", "__init__": "new", "__call__": "name"}.get(
                method.name, method.name
            )
            if not name.startswith("_"):
                document(method, f"{cls.name}.{name}")
    for start, end, text in sorted(edits, reverse=True):
        lines[start:end] = [text]
    updated = "".join(lines)
    ast.parse(updated)
    return updated


if __name__ == "__main__":
    main()

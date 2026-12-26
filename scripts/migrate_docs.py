"""One-time migration of the pre-reference Rust declarations to doc attributes.

Archived steps for the migration from 17d5b78. After authoring doc/api,
migrate added the first set of attributes. Macro families and re-exports
needed manual edits. annotate_missing used compiler diagnostics to find
Rust-only items. consolidate moved examples into the reference.
For normal updates run generate_docs.py only.
"""

import ast
import re
import subprocess
from pathlib import Path

from generate_docs import API, ROOT, RUST, read_sections

MODULES = {
    p.stem: read_sections(p.read_text(encoding="utf-8")) for p in API.glob("*.md")
}
OWNERS = {
    "input": "midi",
    "input_api": "midi",
    "input_recording": "midi",
    "output": "midi",
    "ports": "midi",
    "recording": "archive",
    "sequence": "messages",
    "messages_midi2": "messages",
    "velocity": "controls",
    "comparison": "inspection",
    "inspection_timing": "inspection",
    "event_views": "events",
    "event_values": "events",
    "live": "events",
    "playback": "events",
    "file_io": "files",
    "file_timing": "smf",
    "gm_extensions": "gm",
    "universe": "state",
    "profile_engines": "gm",
    "profiles": "gm",
    "ump_stream": "ump",
    "ump_helpers": "ump",
    "identity": "universal",
    "dumps": "sysex",
    "scanner": "midi",
    "packets": "midi",
}
VIEWS = {
    "ControlInterpreter": ("controls", "ControlInterpreter"),
    "VelocityInterpreter": ("controls", "VelocityInterpreter"),
    "Mpe": ("mpe", "Tracker"),
    "Ump": ("ump", "Assembler"),
    "Timecode": ("timecode", "Assembler"),
    "Tuning": ("tuning", "Decoder"),
}
ID = r"\$?\w+"


def public_api() -> dict[str, set[str]]:
    symbols = {}
    for module in MODULES:
        path = ROOT / "middy" / f"{module}.pyi"
        if not path.exists():
            path = path.with_suffix(".py")
        if not path.exists():
            continue
        keys = set()
        for node in ast.parse(path.read_text(encoding="utf-8")).body:
            if isinstance(
                node, (ast.ClassDef, ast.FunctionDef)
            ) and not node.name.startswith("_"):
                keys.add(node.name)
                if isinstance(node, ast.ClassDef):
                    for item in node.body:
                        if isinstance(
                            item, ast.FunctionDef
                        ) and not item.name.startswith("_"):
                            keys.add(f"{node.name}.{item.name}")
        symbols[module] = keys
    return symbols


PUBLIC = public_api()


def core(path: Path, source: str) -> str:
    module = OWNERS.get(path.stem, path.stem)
    if path.name == "lib.rs":
        return re.sub(
            r"^pub mod (\w+);",
            lambda m: (
                f"#[doc = {m[1]}_doc!({m[1]})]\n{m[0]}"
                if m[1] in PUBLIC and m[1] != "notes"
                else m[0]
            ),
            source,
            flags=re.M,
        )
    if path.name == "mod.rs":
        module = "midi"
    if module not in PUBLIC or module == "notes":
        return source
    owner = ""
    lines = []
    namespace = module
    for line in source.splitlines(keepends=True):
        key = ""
        if match := re.match(
            r"^(?:pub )?(?:struct|trait|enum|impl)(?:<.*?>)?\s+(\w+)", line
        ):
            owner = match[1]
            namespace = module
            if path.stem == "event_views":
                namespace, owner = VIEWS.get(owner, (module, owner))
            if path.stem == "file_timing" and owner in ("SmfTimeline", "ClipTimeline"):
                namespace, owner = owner[:-8].lower(), "Timeline"
            if line.startswith("pub "):
                key = owner
        elif match := re.match(r"^pub (?:const )?fn (\w+)", line):
            namespace = module
            key = match[1]
        elif match := re.match(
            r"^    (?:pub (?:const )?fn |pub (?=\w+:)|fn (?=\w+\())(\w+)", line
        ):
            if line.startswith("    pub ") or owner == "Message":
                key = f"{owner}.{match[1]}"
        elif line.startswith("}"):
            owner = ""
        if key and key in PUBLIC[namespace]:
            padding = line[: len(line) - len(line.lstrip())]
            lines.append(f"{padding}#[doc = {namespace}_doc!({key})]\n")
        lines.append(line)
    return "".join(lines)


def binding(path: Path, source: str) -> str:
    if path.stem == "notes":
        return source
    if path.stem == "errors":
        return re.sub(
            r'(create_exception!\(\s+middy.midi,\s+(\w+),\s+\w+,\s+)"[^"]+"',
            r"\1midi_doc!(\2)",
            source,
        )
    if path.stem == "playback":
        source = source.replace(
            "PlaybackError, crate::errors::MidiError);",
            "PlaybackError, crate::errors::MidiError, events_doc!(PlaybackError));",
        )
    module = OWNERS.get(path.stem, path.stem)
    aliases = {}
    owner = ""
    namespace = module
    edits = {}
    tokens = re.compile(
        rf"(?P<cls>#\[pyclass\([^]]*\)\]\s*(?:#\[[^\]]+\]\s*)*(?:pub(?:\(\w+\))?\s+)?(?:struct|enum)\s+{ID})|(?P<owner>\bimpl\s+{ID}\s*\{{)|(?P<call>(?:management_class|frozen|view_methods|value_methods)!\(\s*{ID};)|(?P<func>#\[pyfunction[^\]]*\])|(?P<method>\bfn\s+{ID})"
    )
    function = False
    for match in tokens.finditer(source):
        value = match[0]
        key = ""
        pos = match.start()
        if match["cls"]:
            name = value.split()[-1]
            ns = re.search(r'module\s*=\s*"middy\.(\w+)"', value)
            alias = re.search(r'name\s*=\s*"(\w+)"', value)
            namespace = ns[1] if ns else module
            owner = alias[1] if alias else name
            aliases[name] = namespace, owner
            if owner.startswith("$") or owner in PUBLIC.get(namespace, set()):
                key = owner
        elif match["owner"] or match["call"]:
            name = re.findall(ID, value)[-1]
            namespace, owner = aliases.get(name, (module, name))
            if value.startswith("management_class!"):
                namespace = module
        elif match["func"]:
            function = True
            continue
        else:
            name = value.split()[-1]
            if source[pos - 4 : pos] == "pub ":
                pos -= 4
            if function:
                function = False
                if name.startswith("$") or name in PUBLIC.get(namespace, set()):
                    key = name
                else:
                    choices = [m for m in PUBLIC if name in PUBLIC[m]]
                    if len(choices) == 1:
                        namespace = choices[0]
                        key = name
            elif name.startswith("_") or name == "new":
                continue
            elif name == "replace":
                namespace_key = "fields"
                edits[pos] = f"#[doc = {namespace_key}_doc!(replace)]"
                continue
            elif owner.startswith("$") and namespace in PUBLIC:
                if (
                    name.startswith("$")
                    or name in MODULES[namespace]
                    or name in MODULES["fields"]
                ):
                    key = f"{owner}.{name}"
            elif f"{owner}.{name}" in PUBLIC.get(namespace, set()):
                key = f"{owner}.{name}"
        if key and namespace in PUBLIC:
            edits[pos] = f"#[doc = {namespace}_doc!({key})]"
    for pos, attr in sorted(edits.items(), reverse=True):
        padding = source[source.rfind("\n", 0, pos) + 1 : pos]
        separator = " " if padding.strip() else "\n" + padding
        source = source[:pos] + attr + separator + source[pos:]
    return source


def migrate() -> None:
    states = ROOT / "src/universe.rs"
    prefix, rest = states.read_text(encoding="utf-8").split("states! {", 1)
    rest = rest.replace("#[doc = state_doc!($name.family)]\nfn family", "fn family")
    rest = rest.replace("$name.notes", "TuningState.notes").replace("$name.", "")
    states.write_text(prefix + "states! {" + rest)
    for folder, transform in ((RUST, core), (ROOT / "src", binding)):
        for path in folder.rglob("*.rs"):
            source = path.read_text(encoding="utf-8")
            if "_doc!(" in source:
                continue
            result = transform(path, source)
            if result != source:
                path.write_text(result)


ALIASES = {
    "comparison": {"Report": "ComparisonReport", "Options": "ComparisonOptions"},
    "playback": {
        "Mapping": "ClockMapping",
        "Planner": "PlaybackPlan",
        "Report": "PlaybackReport",
        "Planned": "PlannedEvent",
        "Failure": "PlaybackError",
        "Cause": "PlaybackCause",
    },
    "live": {
        "Diagnostic": "StreamDiagnostic",
        "Decoder": "PacketDecoder",
        "Item": "InputItem",
        "DiagnosticKind": "StreamDiagnosticKind",
    },
    "file_timing": {"ClipTimeline": "Timeline", "SmfTimeline": "Timeline"},
    "event_views": {"Value": "ObservationValue"},
}


def target(path: Path, lines: list[str], index: int, name: str) -> tuple[str, str]:
    module = OWNERS.get(path.stem, path.stem)
    if path.name == "mod.rs":
        module = "transport"
    prefix = "\n".join(lines[: index + 1])
    types = re.findall(
        r"^(?: *pub (?:struct|trait|enum) | *impl(?:<[^>]*>)? )(\$?\w+)", prefix, re.M
    )
    original = types[-1] if types else ""
    owner = ALIASES.get(path.stem, {}).get(original, original)
    if path.stem == "event_views":
        module, owner = VIEWS.get(original, (module, owner))
    if path.stem == "file_timing" and original == "ClipTimeline":
        module = "clip"
    if path.stem == "messages" and name == "ZoneConfiguration":
        return "mpe", name
    if path.stem == "file_timing" and name == "export_smf":
        return "smf", "export_event"
    if path.stem == "messages" and name == "expand":
        return "midi1", name
    if path.stem == "messages" and name == "$setter":
        return "messages", "with_field"
    if path.stem == "messages" and name == "$esetter":
        return "messages", "with_attribute"
    if name.startswith("$"):
        return module, name
    if name == original:
        return module, owner
    if name == "new" and owner.startswith("$"):
        return module, "create"
    if name == "new":
        return module, owner + ".new"
    if owner + "." + name in MODULES.get(module, {}):
        return module, owner + "." + name
    if name == "cancel":
        return "fields", "cancellation"
    return module, name


def annotate_missing() -> None:
    result = subprocess.run(
        [
            "cargo",
            "rustc",
            "--locked",
            "-p",
            "middy",
            "--lib",
            "--message-format",
            "short",
            "--",
            "-W",
            "missing-docs",
        ],
        text=True,
        capture_output=True,
        check=True,
        cwd=ROOT,
    )
    missing: dict[str, set[str]] = {}
    files: dict[Path, list[str]] = {}
    edits: dict[tuple[Path, int, int], str] = {}
    for path, number, col in re.findall(
        r"^crates/middy/src/([^:]+):(\d+):(\d+): warning: missing documentation",
        result.stderr,
        re.M,
    ):
        file = RUST / path
        if file not in files:
            files[file] = file.read_text(encoding="utf-8").splitlines(keepends=True)
        source = files[file]
        index = int(number) - 1
        pos = int(col) - 1
        line = source[index][pos:]
        name = re.sub(
            r"^(?:pub )?(?:const |struct |fn |trait |enum |type |mod )?", "", line
        )
        name = re.split(r"[^\w$]", name)[0]
        module, key = target(file, source, index, name)
        if key not in MODULES.get(module, {}) and not key.startswith("$"):
            if key in MODULES["fields"]:
                module = "fields"
            else:
                missing.setdefault(module, set()).add(key)
                continue
        attr = f"#[doc = {module}_doc!({key})]"
        before = source[index][:pos]
        edits[file, index, pos] = attr + (" " if before.strip() else "\n" + before)
    for name, items in missing.items():
        print(name, *sorted(items))
    if not missing:
        for (file, index, pos), attr in sorted(edits.items(), reverse=True):
            line = files[file][index]
            files[file][index] = line[:pos] + attr + line[pos:]
        for file, source in files.items():
            file.write_text("".join(source))


def consolidate() -> None:
    """Keep original Rust examples when retiring the overlapping doc comments."""
    for path in sorted(RUST.rglob("*.rs")):
        content = path.read_text(encoding="utf-8")
        module = "transport" if path == RUST / "transport/mod.rs" else path.stem
        if (path.parent == RUST and module in MODULES) or module == "transport":
            content = re.sub(
                r"\A(?://!.*\n)+",
                lambda m, name=module: save_example(name, name, m[0]),
                content,
            )
        content = re.sub(
            r"((?:^ *///.*\n)+)(?=(?: *#\[derive.*\n)?"
            r" *#\[doc = (\w+)_doc!\(([\w.]+)\)\])",
            lambda m: save_example(m[2], m[3], m[1]),
            content,
            flags=re.M,
        )
        if content != path.read_text(encoding="utf-8"):
            path.write_text(content)


def save_example(module: str, key: str, comment: str) -> str:
    text = re.sub(r"^ *(?:///|//!) ?", "", comment, flags=re.M)
    if "```" not in text:
        return ""
    source = API / f"{module}.md"
    markdown = source.read_text(encoding="utf-8")
    start = re.search(rf"^(?:#{{1,3}} {key}|- `{key.split('.')[-1]}` )", markdown, re.M)
    assert start, key
    if markdown[start.start()] == "-":
        end = markdown.index("\n", start.end())
    else:
        end = markdown.find("\n\n", start.end() + 2)
    if end < 0:
        end = len(markdown.rstrip())
    snippet = text[text.index("```") :].rstrip()
    source.write_text(
        markdown[:end] + "\n\n<!-- rust -->\n" + snippet + "\n" + markdown[end:]
    )
    return ""

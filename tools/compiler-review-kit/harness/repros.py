# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

"""Render short, standalone repro scripts from templates/issue_repro.py.template."""

import ast
import json
from pathlib import Path
import re
import tempfile

from harness.cases import bundle_cases
from harness.common import DEFAULT_LIMITS, KIT, ReviewError, read_json

# Names the template defines; trusted build code must not redefine them.
RESERVED = {"SOURCE", "FILES", "PROJECT_ROOT", "EXPECTED", "AFFECTED", "PROFILES", "SHOTS", "SEED", "TIMEOUT",
            "show", "runner_shots", "stage", "child", "row", "main"}
SIMPLE_BUILD = 'FORMS = [("", lambda ctx: ({entry}, ()))]'
ADAPTER_BUILD = '''ADAPTER = {adapter}


def build(ctx):
    """Runs the case's adapter, which returns the entry (or a callable) and its arguments."""
    scope = {{"__name__": "adapter"}}
    exec(ADAPTER, scope)
    return scope["prepare"](ctx)


FORMS = [("", build)]'''


OPENQASM_BUILD = '''OPENQASM = {program}


def build(ctx):
    """Imports the OpenQASM program as a stand-alone operation and returns its entry expression."""
    from qdk.openqasm import ProgramType

    ctx.import_openqasm(OPENQASM, name="Program", program_type=ProgramType.File)
    return {entry}, ()


FORMS = [("", build)]'''


def openqasm_build(program, entry=None):
    return OPENQASM_BUILD.format(program=literal(program), entry=json.dumps(entry or "qasm_import.Program()"))


def literal(text):
    """A readable triple-quoted literal when it round-trips exactly, else repr."""
    quoted = '"""' + text + '"""'
    try:
        if "\\" not in text and ast.literal_eval(quoted) == text:
            return quoted
    except (SyntaxError, ValueError):
        pass
    return repr(text)


def _files_literal(files):
    if not files:
        return "{}"
    return "{\n" + "".join(f"    {json.dumps(name)}: {literal(text)},\n" for name, text in files.items()) + "}"


def _defined_names(code):
    names = set()
    for node in ast.parse(code).body:
        if isinstance(node, (ast.FunctionDef, ast.ClassDef)):
            names.add(node.name)
        elif isinstance(node, ast.Assign):
            names.update(target.id for target in node.targets if isinstance(target, ast.Name))
    return names


def render_script(title, expected, affected, profiles, source, build, *, doc="", shots=10, seed=1, files=None,
                  project_root=None, language_features=None, limits=None):
    """A standalone script that prints one row per stage and REPRODUCED / NOT REPRODUCED.

    `build` is trusted Python text that defines FORMS, a list of (row suffix, function) pairs; each
    function takes the context and returns the entry expression (or callable) and its arguments.
    Only explicitly configured limits are embedded: machine-sized defaults do not belong in a repro.
    """
    if expected is None:
        raise ReviewError("A self-checking repro needs an explicit expected value")
    clash = sorted(_defined_names(build) & RESERVED)
    if clash:
        raise ReviewError(f"Repro build code redefines names used by the script: {', '.join(clash)}")
    limits = limits or {}
    description = "\n".join([
        title, "", *([doc.strip(), ""] if doc.strip() else []),
        "Exits 0 when the bug no longer reproduces.",
        f"Reproduces (exit 1) when {', '.join(affected)} return something other than {expected}.",
        "Exits 2 when an affected stage did not complete.",
        "Linux only. Uses qdk and qir-runner from the running interpreter's environment.",
    ])
    template = (KIT / "templates/issue_repro.py.template").read_text()
    blocks = {"memory": "memory_mb" in limits, "project": bool(files), "features": bool(language_features)}
    blocks["options"] = blocks["project"] or blocks["features"]
    for tag, keep in blocks.items():
        template = re.sub(rf"^[ \t]*# <{tag}>\n(.*?)^[ \t]*# </{tag}>\n", (lambda match: match.group(1)) if keep else "",
                          template, flags=re.S | re.M)
    values = {
        "__DOCSTRING__": repr(description) if '"""' in description or "\\" in description
                         else '"""' + description + '\n"""',
        "__SOURCE__": literal(source),
        "__FILES__": _files_literal(files),
        "__PROJECT_ROOT__": json.dumps(project_root),
        "__EXPECTED__": json.dumps(expected),
        "__AFFECTED__": json.dumps(list(affected)),
        "__PROFILES__": json.dumps(list(profiles)),
        "__SHOTS__": repr(shots),
        "__SEED__": repr(seed),
        "__TIMEOUT__": repr(limits.get("compile_seconds", DEFAULT_LIMITS["compile_seconds"])),
        "__MEMORY_MB__": repr(limits.get("memory_mb")),
        "__LANGUAGE_FEATURES__": json.dumps(language_features),
        "__OPTIONS__": ", **options" if blocks["options"] else "",
        "__BUILD__": build.strip(),
    }
    script = re.sub(r"__[A-Z_]+__", lambda match: values[match.group()], template)
    compile(script, "<review-repro>", "exec")
    return script


def render_case(case, expected, limits=None):
    """The repro for one frozen case: its exact source, adapter, and complete local project graph."""
    with tempfile.TemporaryDirectory(prefix="review-repro-") as directory:
        root = Path(directory)
        bundle_cases([case], Path.cwd(), root)
        entry = read_json(root / "cases.json")[0]
        files = {str(path.relative_to(root)): path.read_text() for path in sorted(root.rglob("*"))
                 if path.is_file() and "projects" in path.relative_to(root).parts[:1]}
        if "adapter" in entry:
            build = ADAPTER_BUILD.format(adapter=literal((root / entry["adapter"]).read_text()))
        elif "openqasm" in entry:
            build = openqasm_build(entry["openqasm"], entry.get("entry"))
        else:
            build = SIMPLE_BUILD.format(entry=json.dumps(entry["entry"]))
    return render_script(
        case["id"], expected, ["simulator", *case["profiles"]], case["profiles"], entry.get("source", ""), build,
        shots=case["shots"], seed=case["seed"], files=files, project_root=entry.get("project_root"),
        language_features=entry.get("language_features"), limits=limits,
    )

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

"""Draft GitHub issues from a trusted issue-definition file.

Each issue's repro is rendered from templates/issue_repro.py.template (or supplied as a complete
script), executed at every requested revision with `exec`, and its outputs are filled in from
those executions. The default layout is the report's finding structure, one file per issue.
"""

import importlib.util
import json
from pathlib import Path
import re

from harness.common import DEFAULT_PROFILES, ReviewError, digest, preflight, read_json, resolve_ref, write_json
from harness.evidence import REPRO_MARKER
from harness.execution import exec_script, prepare_builds
from harness.records import canonical_printed
from harness.repros import SIMPLE_BUILD, openqasm_build, render_script

LAYOUTS = ("report", "template")
COMMON = ("slug", "title", "kind", "affects", "found_in", "related", "description", "correct")
# What each shape of finding must state, and where its repro must (not) reproduce.
SHAPES = {
    "bug": ("regression", "cause"),
    "fixed": ("fixed_by", "cause"),
    "not_reproduced": (),
    "performance": ("regression", "cause", "script"),
}
LOUD = ("panics", "crashes", "does not compile", "qir-runner fails")


def required_fields(issue):
    shape = issue.get("shape", "bug")
    if shape not in SHAPES:
        raise ReviewError(f"Issue {issue.get('slug', '?')}: shape must be one of {', '.join(SHAPES)}")
    program = "openqasm" if "openqasm" in issue else "source"
    repro = ("script",) if "script" in issue else (program, "expected", "affected")
    return tuple(dict.fromkeys(COMMON + repro + SHAPES[shape]))


def load_definitions(path):
    spec = importlib.util.spec_from_file_location("review_issues", path)
    if spec is None or spec.loader is None:
        raise ReviewError(f"Cannot load issue definitions: {path}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    issues = getattr(module, "ISSUES", None)
    if not isinstance(issues, list) or not issues:
        raise ReviewError("Issue definitions must define a non-empty ISSUES list")
    for issue in issues:
        missing = [field for field in required_fields(issue) if field not in issue]
        if missing:
            raise ReviewError(f"Issue {issue.get('slug', '?')} lacks {', '.join(missing)}")
        if not re.fullmatch(r"[a-z0-9][a-z0-9_-]*", issue["slug"]):
            raise ReviewError(f"Invalid slug {issue['slug']!r}: use lowercase letters, digits, hyphens and underscores")
        if "expected" in issue:
            issue["expected"] = canonical_printed(issue["expected"], f"issue {issue['slug']}")
        if "openqasm" in issue and any(key in issue for key in ("source", "build", "project")):
            raise ReviewError(f"Issue {issue['slug']}: an OpenQASM issue is a stand-alone program; give only "
                              "openqasm, or write a custom script")
        script = issue.get("script")
        if script is not None and not (REPRO_MARKER.search(script) and "NOT REPRODUCED" in script):
            raise ReviewError(
                f"Issue {issue['slug']}: a custom script must print REPRODUCED or NOT REPRODUCED and say "
                "'Exits 0 when the bug no longer reproduces' in its docstring"
            )
    slugs = [issue["slug"] for issue in issues]
    if len(set(slugs)) != len(slugs):
        raise ReviewError("Duplicate issue slugs")
    columns = getattr(module, "COLUMNS", {})
    if not isinstance(columns, dict) or not all(isinstance(item, str) for pair in columns.items() for item in pair):
        raise ReviewError("COLUMNS must map each revision (a role or ref) to its column label, "
                          "for example {'reference': '`main`', 'candidate': 'PR #1234'}")
    revisions = getattr(module, "REVISIONS", [])
    if not isinstance(revisions, (list, tuple)) or not all(isinstance(item, str) for item in revisions):
        raise ReviewError("REVISIONS must be a list of roles or refs, for example ['reference', 'candidate']")
    return module, issues


def render(issue, profiles=None, limits=None, shots=10):
    """The standalone repro script for one issue; exits 0 when the bug no longer reproduces."""
    if "script" in issue:
        return issue["script"].strip() + "\n"
    title = issue.get("title_text") or re.sub(r"^\[[^\]]*\]\s*", "", issue["title"])
    profiles = DEFAULT_PROFILES if profiles is None else profiles
    if "openqasm" in issue:
        return render_script(title, issue["expected"], issue["affected"], profiles, "",
                             openqasm_build(issue["openqasm"]), doc=issue.get("doc", ""), shots=shots, limits=limits)
    build = issue.get("build", SIMPLE_BUILD.format(entry='"Main()"')).strip()
    namespace = {"SOURCE": issue["source"]}
    exec(compile("from __future__ import annotations\n" + build, "<issue-build>", "exec"), namespace)
    forms = namespace.get("FORMS")
    if not isinstance(forms, list) or not forms or any(
        not isinstance(form, (tuple, list)) or len(form) != 2 or not isinstance(form[0], str) or not callable(form[1])
        for form in forms
    ):
        raise ReviewError("Issue build must define FORMS as a non-empty list of (suffix, build) pairs")
    if len({suffix for suffix, _ in forms}) != len(forms):
        raise ReviewError("Issue forms must have unique suffixes")
    files = {}
    for name, text in ({"qsharp.json": "{}"} | (issue.get("project") or {}) if issue.get("project") else {}).items():
        relative = Path(name)
        if relative.is_absolute() or ".." in relative.parts:
            raise ReviewError(f"Project file must stay inside its bundle: {name}")
        files[f"project/{name}"] = text
    return render_script(
        title, issue["expected"], issue["affected"], profiles, issue["source"], build, doc=issue.get("doc", ""), shots=shots, files=files,
        project_root="project" if files else None, limits=limits,
    )


def _results(rows):
    results = {}
    for row in rows:
        log = Path(row["log"]).read_text() if Path(row["log"]).is_file() else ""
        match = re.search(r"^JSON: (.*)$", log, re.M)
        results[row["label"]] = {"exit": row["exit"], "rows": json.loads(match.group(1)) if match else None,
                                 "panics": row["panics"], "sha": row["sha"],
                                 "reproduction": row["reproduction"],
                                 "output": row.get("stdout_tail", "").strip().splitlines()[-15:]}
    return results


def code(text):
    return f"`` {text} ``" if "`" in text else f"`{text}`"


def short(value):
    for prefix in (kind + ": " for kind in LOUD):
        if value.startswith(prefix):
            message = re.sub(r"\s*\(https://aka\.ms[^)]*\)", "", value[len(prefix):])
            head = message.split(": ")[0]
            return f"{prefix}{code(head if len(head) <= 90 else head[:87] + '...')}"
    return code(value)


def cell(values, row, issue):
    text = " / ".join(short(v) for v in values)
    wrong = values != [issue["expected"]]
    loud = any(v.startswith(("panics", "crashes")) for v in values)
    plain_wrong = wrong and not any(v.startswith("does not compile") for v in values)
    return f"**{text}**" if (row in issue["affected"] and wrong) or loud or plain_wrong else text


def panic_link(panic, sha):
    url = f"https://github.com/microsoft/qdk/blob/{sha}/{panic['path']}#L{panic['line']}"
    where = panic["path"].replace("source/compiler/", "")
    function = f", in `{panic['function']}`" if panic.get("function") else ""
    return f"[`{where}:{panic['line']}`]({url}){function}"


def _kind(issue, labels, results):
    kind = issue["kind"]
    for label in labels:
        seen, links = set(), []
        for panic in results[label]["panics"]:
            if (panic["path"], panic["line"]) not in seen:
                seen.add((panic["path"], panic["line"]))
                links.append(panic_link(panic, results[label]["sha"]))
        kind = kind.replace("{panic:" + label + "}", "; ".join(links) or "no panic")
    return kind


def _program(issue):
    out = []
    for name, text in (issue.get("project") or {}).items():
        out += [f"Project file `{name}`:", "", "```qsharp", text.strip(), "```", ""]
    if issue.get("project"):
        out += ["Evaluated afterwards with `ctx.eval` (a separate compilation unit):", ""]
    if issue.get("openqasm", "").strip():
        out += ["```qasm", issue["openqasm"].strip(), "```", ""]
    if issue.get("source", "").strip():
        out += ["```qsharp", issue["source"].strip(), "```", ""]
    if issue.get("how"):
        out += [issue["how"].strip(), ""]
    return out


def _outputs(issue, labels, columns, results, shots):
    """The executed evidence: a table of rows per revision, or a custom script's own output."""
    if "script" in issue:
        out = ["Output of the Reproduce script at each revision:", "", "```text"]
        for label in labels:
            out += [f"== {columns[label].replace('`', '')}: {results[label]['reproduction']}",
                    *results[label].get("output", [])]
        return out + ["```", ""]
    out = [f"{shots} shots each. The simulator runs the program directly; each profile compiles it to QIR, which "
           "is run with qir-runner. Wrong outputs, panics and crashes are in bold.", ""]
    rows = next((list(r["rows"]) for r in results.values() if r["rows"]), [])
    out.append("| Run | " + " | ".join(columns[label] for label in labels) + " |")
    out.append("|---|" + "---|" * len(labels))
    for row in rows:
        cells = [cell(results[label]["rows"].get(row, ["(not run)"]), row, issue) if results[label]["rows"]
                 else "(script failed)" for label in labels]
        out.append(f"| {row[0].upper() + row[1:]} | " + " | ".join(cells) + " |")
    out.append("| **Correct output** | " + " | ".join(f"`{issue['expected']}`" for _ in labels) + " |")
    out.append("")
    messages = []
    for label in labels:
        seen = set()
        for row, values in (results[label]["rows"] or {}).items():
            for value in values:
                loud = value.startswith(("panics", "crashes")) or (
                    value.startswith(("does not compile", "qir-runner fails")) and row in issue["affected"])
                if loud and value not in seen:
                    seen.add(value)
                    messages.append(f"{label}: {value}")
    if messages:
        out += ["Messages:", "", "```text", *messages, "```", ""]
    return out


def shape_mismatch(issue, labels, results):
    """Why the executions contradict the finding's shape, or None when they support it."""
    shape = issue.get("shape", "bug")
    observed = [results[label]["reproduction"] for label in labels]
    summary = "; ".join(f"{label}: {status}" for label, status in zip(labels, observed))
    if shape == "fixed" and (observed[0] != "reproduces" or observed[-1] != "not reproduced"):
        return f"a fixed finding must reproduce at {labels[0]} and not at {labels[-1]} ({summary})"
    if shape == "not_reproduced" and "reproduces" in observed:
        return f"a not-reproduced finding must not reproduce at any revision ({summary})"
    if shape in ("bug", "performance") and observed[-1] != "reproduces":
        return f"the repro does not reproduce at {labels[-1]} ({summary})"
    return None


def _origin(issue):
    if issue.get("shape") == "fixed":
        return f"**Fixed by:** {issue['fixed_by']}"
    return f"**Introduced by:** {issue.get('regression', 'not applicable: the report did not reproduce')}"


def report_markdown(issue, labels, columns, results, script, shots=10, heading="#"):
    """One finding in the review report's structure: fields, program, executed outputs, repro."""
    mismatch = shape_mismatch(issue, labels, results)
    out = [f"{heading} {issue['title']}", ""]
    if mismatch:
        out += [f"> **Unverified draft:** {mismatch}.", ""]
    out += [f"**Expected / observed:** {issue['correct'].strip()} {_kind(issue, labels, results).strip()}  ",
            f"**Affected profiles/builds:** {issue['affects']}  ",
            _origin(issue) + "  ",
            f"**Related issues:** {issue['related']}  ",
            f"**Client impact:** {issue.get('client_impact', 'not assessed')}  ",
            f"**Found in:** {issue['found_in']}  ",
            f"**Cause/confidence:** {issue.get('cause', 'not established').strip()}", "",
            issue["description"].strip(), ""]
    out += _program(issue) + _outputs(issue, labels, columns, results, shots)
    out += ["```python", script.rstrip(), "```"]
    return "\n".join(out)


def markdown(issue, labels, columns, results, script, shots=10):
    """One finding in the sectioned issue-template layout."""
    out = [f"## {issue['title']}", ""]
    mismatch = shape_mismatch(issue, labels, results)
    if mismatch:
        out += [f"> **Unverified draft:** {mismatch}.", ""]
    origin = (f"**Fixed by:** {issue['fixed_by']}" if issue.get("shape") == "fixed"
              else f"**Regression:** {issue.get('regression', 'not applicable')}")
    out += [f"**Kind:** {_kind(issue, labels, results)}  ", f"**Affects:** {issue['affects']}  ", origin + "  ",
            f"**Found in:** {issue['found_in']}  ", f"**Related:** {issue['related']}", "",
            issue["description"].strip(), "", "## Q#", ""]
    out += _program(issue) + ["## Outputs", ""] + _outputs(issue, labels, columns, results, shots)
    out += ["## Correct output", "", issue["correct"].strip(), "", "## Probable cause", "",
            issue.get("cause", "Not established.").strip(), "", "## Reproduce", "", "```python", script.rstrip(), "```"]
    return "\n".join(out)


def draft_issues(config, definitions, output, revisions=None, only=(), cached=False, mode="release", timeout=900,
                 layout="report"):
    """Render, execute and format every issue.

    An `output` ending in .md is one combined file; any other path is a directory with one file per
    issue and an index. Returns (output path, per-issue reproduction status, shape warnings).
    """
    if layout not in LAYOUTS:
        raise ReviewError(f"Unknown layout {layout!r}; use one of {', '.join(LAYOUTS)}")
    definitions = Path(definitions).resolve()
    module, issues = load_definitions(definitions)
    output = Path(output)
    work = Path(config["work_dir"]) / "draft-issues" / output.stem
    scripts, execs = work / "scripts", work / "exec"
    scripts.mkdir(parents=True, exist_ok=True)
    execs.mkdir(parents=True, exist_ok=True)
    default = revisions or getattr(module, "REVISIONS", None) or ["reference", "candidate"]
    labels_for = getattr(module, "COLUMNS", {})
    shots = config["limits"]["shots"]
    combined = output.suffix == ".md"
    sections, status, warnings = [], {}, []
    tools, builds = preflight(config), {}
    resolved = dict(config["refs"])
    for index, issue in enumerate(issues, 1):
        # Embed only explicit limits; defaults sized to this machine's parallel runs don't belong in a repro.
        script_text = render(issue, config["profiles"], config["input"].get("limits"), shots)
        path = scripts / f"{index:02d}_{issue['slug']}.py"
        path.write_text(script_text)
        wanted = issue.get("revisions") or default
        targets = []
        for revision in wanted:
            if revision not in resolved:
                resolved[revision] = resolve_ref(config["repository"], revision)
            targets.append((revision, resolved[revision]))
        prepare_builds(config, targets, mode, builds, tools)
        identity = digest({
            "script": script_text, "targets": targets, "mode": mode, "timeout": timeout, "environment": tools,
            "builds": {sha: {key: builds[sha][key] for key in ("native_digest", "package_digest", "identity")}
                       for _, sha in targets},
        })
        cache = execs / f"{issue['slug']}.results.json"
        skip = (only and issue["slug"] not in only) or cached
        previous = read_json(cache) if skip and cache.is_file() else {}
        if previous.get("identity") == identity:
            results = previous["results"]
        else:
            results = _results(exec_script(config, path, targets, mode, execs, timeout, builds=builds))
            write_json(cache, {"identity": identity, "results": results})
        labels = [label for label, _ in targets]
        columns = {label: labels_for.get(label) or f"{label} (`{sha[:8]}`)" for label, sha in targets}
        status[issue["slug"]] = {label: results[label]["reproduction"] for label in labels}
        mismatch = shape_mismatch(issue, labels, results)
        if mismatch:
            warnings.append(f"{issue['slug']}: {mismatch}")
        if layout == "report":
            text = report_markdown(issue, labels, columns, results, script_text, shots, "##" if combined else "#")
        else:
            text = markdown(issue, labels, columns, results, script_text, shots)
        sections.append((issue, text))
    header = getattr(module, "HEADER", "").rstrip()
    comments = getattr(module, "COMMENTS", "").strip()
    if combined:
        text = (header + "\n\n---\n\n" if header else "") + "\n\n---\n\n".join(text for _, text in sections)
        if comments:
            text += "\n\n---\n\n" + comments
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(text + "\n")
        return output, status, warnings
    output.mkdir(parents=True, exist_ok=True)
    index = [header, ""] if header else []
    index += ["| Draft | Finding | Executed |", "|---|---|---|"]
    for issue, text in sections:
        name = f"{issue['slug']}.md"
        (output / name).write_text(text + "\n")
        executed = "; ".join(f"{label}: {result}" for label, result in status[issue["slug"]].items())
        index.append(f"| [{name}]({name}) | {issue['title']} | {executed} |")
    if comments:
        index += ["", "---", "", comments]
    (output / "index.md").write_text("\n".join(index) + "\n")
    return output, status, warnings

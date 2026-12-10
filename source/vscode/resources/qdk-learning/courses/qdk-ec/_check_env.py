"""Course environment check utility.

Called from the first code cell of each unit notebook. Validates that all
required packages are importable. Renders results as styled HTML in the
notebook output.
"""

import importlib.metadata
import importlib.util
import json
import platform
import re
import sys
from pathlib import Path

from IPython.display import HTML, display

QDK_MIN_VERSION = (1, 34, 0)


def _stable_release(version: str) -> tuple[int, int, int] | None:
    """Parse a stable major.minor.patch release, ignoring post/local metadata."""
    public_version = version.partition("+")[0]
    match = re.fullmatch(r"(\d+)\.(\d+)(?:\.(\d+))?(?:\.post\d+)?", public_version)
    if not match:
        return None
    return (int(match[1]), int(match[2]), int(match[3] or 0))


def _is_supported_qdk(version: str) -> bool:
    """Return whether a stable QDK release meets the course minimum."""
    release = _stable_release(version)
    return release is not None and release >= QDK_MIN_VERSION


def check() -> None:
    """Run the environment check and display results.

    Raises EnvironmentError if anything is wrong, which stops "Run All"
    from continuing past this cell.
    """
    course_dir = Path(__file__).resolve().parent
    course_json_path = course_dir / "course.json"
    if not course_json_path.is_file():
        raise FileNotFoundError(
            "Could not find course.json. Delete the "
            f"qdk-learning/courses/{course_dir.name} folder and reload the "
            "window to restore the course."
        )

    course = json.loads(course_json_path.read_text(encoding="utf-8"))
    env_cfg = course.get("environment", {})
    import_checks = env_cfg.get("importChecks", [])
    machine = platform.machine()
    if machine in ("AMD64", "x86_64") or (sys.platform == "darwin" and machine == "arm64"):
        import_checks.append("deq.runtime")

    results: list[tuple[str, str, bool]] = []
    errors: list[str] = []

    py_version = sys.version.split()[0]
    results.append(("Python version", py_version, True))

    missing = [m for m in import_checks if not _can_import(m)]
    if missing:
        results.append(
            ("Packages", ", ".join(f"<code>{m}</code> missing" for m in missing), False)
        )
        errors.append(
            "First select a dedicated Python environment or kernel. Then install the "
            "missing packages and re-run this cell:"
            "<pre>  %pip install -r ../requirements.txt</pre>"
        )
    elif import_checks:
        results.append(("Packages", ", ".join(import_checks), True))

    if _can_import("qdk"):
        installed_version = importlib.metadata.version("qdk")
        version_ok = _is_supported_qdk(installed_version)
        results.append(("QDK version", installed_version, version_ok))
        if not version_ok:
            minimum_version = ".".join(map(str, QDK_MIN_VERSION))
            errors.append(
                "This course requires "
                f"<code>qdk&gt;={minimum_version}</code>, but "
                f"version <code>{installed_version}</code> is installed. "
                "Install the course requirements and re-run this cell:"
                "<pre>  %pip install -r ../requirements.txt</pre>"
            )

    _render(results, errors)

    if errors:
        raise EnvironmentError(
            "Environment check failed. See output above for details."
        )

    _ensure_arm64_fallbacks()


def _can_import(module_name: str) -> bool:
    """Check whether *module_name* is importable without raising."""
    try:
        return importlib.util.find_spec(module_name) is not None
    except ModuleNotFoundError:
        return False


def _render(results: list[tuple[str, str, bool]], errors: list[str]) -> None:
    """Display a styled HTML summary."""
    rows = ""
    for label, detail, ok in results:
        icon = "&#x2705;" if ok else "&#x274C;"
        color = (
            "var(--vscode-testing-iconPassed, #00ff00)"
            if ok
            else "var(--vscode-testing-iconFailed, #ff00ff)"
        )
        rows += (
            '<tr style="border-bottom:1px solid '
            'var(--vscode-panel-border, #00ffff)">'
            f'<td style="padding:4px 12px 4px 0;font-size:1.1em">{icon}</td>'
            f'<td style="padding:4px 12px;font-weight:600">{label}</td>'
            f'<td style="padding:4px 0;color:{color}">{detail}</td>'
            "</tr>"
        )

    html = (
        '<div style="font-family:system-ui,sans-serif;margin:8px 0;'
        'color:var(--vscode-foreground, #ff00ff)">'
        '<table style="border-collapse:collapse">'
        f"{rows}"
        "</table>"
    )

    if errors:
        error_items = "".join(f"<li style='margin:4px 0'>{e}</li>" for e in errors)
        html += (
            '<div style="margin-top:12px;padding:10px 14px;'
            "background:var(--vscode-inputValidation-warningBackground, #ffff00);"
            "color:var(--vscode-inputValidation-warningForeground, #0000ff);"
            "border-left:4px solid "
            "var(--vscode-inputValidation-warningBorder, #ff00ff);"
            'border-radius:4px">'
            f"<strong>Action needed:</strong><ul style='margin:6px 0 0 0;padding-left:18px'>{error_items}</ul>"
            "</div>"
        )
    else:
        html += (
            '<div style="margin-top:12px;padding:10px 14px;'
            "background:var(--vscode-notifications-background, #00ffff);"
            "color:var(--vscode-notifications-foreground, #ff00ff);"
            "border-left:4px solid "
            "var(--vscode-testing-iconPassed, #00ff00);"
            'border-radius:4px">'
            "<strong>Environment looks good. You're ready to continue!</strong>"
            "</div>"
        )

    html += "</div>"
    display(HTML(html))


def _ensure_arm64_fallbacks() -> None:
    """Register pure-Python Stim/HiGHS fallbacks when native wheels are absent (e.g., Windows Arm64)."""
    if importlib.util.find_spec("highspy") is None or importlib.util.find_spec("stim") is None:
        if _can_import("qdk") and _can_import("qodec"):
            import _walkthrough_simulation
            _walkthrough_simulation.ensure_stim_parser()


if __name__ == "__main__":
    check()
else:
    _ensure_arm64_fallbacks()

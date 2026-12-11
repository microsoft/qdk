# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

"""Fast self-tests; no compiler build, installed qdk, or network is required."""

import ast
from contextlib import redirect_stderr
import fcntl
import json
import io
import os
import shutil
import signal
from pathlib import Path
import sys
import subprocess
import tempfile
import threading
from types import ModuleType, SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from harness.analysis import (  # noqa: E402
    callable_stages, compare_runs, hierarchy_violations, match_issues, normalize_signature,
    parse_selection, select_cases, summarize_run,
)
from harness.builds import build_revision, missing_crates, offline_gaps, refresh_timestamps, verify_build  # noqa: E402
from harness.cases import (  # noqa: E402
    bundle_cases, case_identity, load_cases, read_case_manifest, read_run_cases, snapshot_project, write_project,
)
from harness.common import (  # noqa: E402
    DEFAULT_LIMITS, KIT, ReviewError, available_cpus, container_memory_mb, file_digest, host_memory_mb, isolated,
    load_config, ordered_roles, read_json, select_roles, sized_limits, supervise, tool_version, tree_digest, validate,
    write_json,
)
from harness.diffscan import scan_diff_text  # noqa: E402
from harness import evidence  # noqa: E402
from harness.issue_drafts import (  # noqa: E402
    draft_issues, load_definitions, markdown as issue_markdown, render, report_markdown, shape_mismatch,
)
from harness.tables import cell as table_cell, format_value, run_table  # noqa: E402
from harness.timing import aggregate, print_timing, ratios, run_timing  # noqa: E402
from harness.variants import load_variants, run_variants, variant_lines  # noqa: E402
from harness.discovery import discover_samples, infer_entry, snapshot_issues  # noqa: E402
from harness.execution import (  # noqa: E402
    enclosing_function, exec_script, last_exception, parse_panics, print_exec, reproduction_status,
)
from harness.extraction import (  # noqa: E402
    convert_dump, extract_tests, incomplete_reason, insert_at_function_start, instrument, run_logged,
)
from harness.investigate import (  # noqa: E402
    ReductionPredicate, adapter_variants, ddmin, qsharp_constants, reduce_adapter, render_adapter, replace_constant,
)
from harness.manifests import export_run_cases, subset_manifests  # noqa: E402
from harness.records import canonical_printed, encode, parse_output, validate_value  # noqa: E402
from harness.report import generate_report, source_repro  # noqa: E402
from harness.runner import compare, create_run, endpoint, prune_qir, run_case  # noqa: E402
from harness.statecheck import check as statecheck  # noqa: E402
from harness import worker  # noqa: E402
from review import parser, run_command  # noqa: E402

sys.path.insert(0, str(KIT / "generators"))
import callable_chains  # noqa: E402
import dynamic_recursion  # noqa: E402


ONE = {"type": "result", "value": 1}
ZERO = {"type": "result", "value": 0}
CASE = {
    "id": "test",
    "source": "operation Main() : Result { Zero }",
    "entry": "Main()",
    "profiles": ["Base"],
    "shots": 2,
    "seed": 1,
    "oracle": {"kind": "deterministic"},
}


def good(value=ONE):
    return {
        "simulator": {"status": "ok", "values": [value, value]},
        "profiles": {
            "Base": {
                "compile": {"status": "ok"},
                "runner": {"status": "ok", "values": [value, value]},
            }
        },
    }


def frame(*records):
    return "START\nMETADATA\tentry_point\n" + "\n".join(records) + "\nEND\t0\n"


def git_log(*commits):
    """`git log --format=%an%x1f%ae%x1f%B%x1e` output for (author, email, message) commits."""
    return "".join(f"{name}\x1f{email}\x1f{message}\n\x1e\n" for name, email, message in commits).strip()


STUB_QDK = '''
import os, signal


class TargetProfile:
    Unrestricted, Base, Adaptive_RIF, Adaptive = "Unrestricted", "Base", "Adaptive_RIF", "Adaptive"


class Result:
    def __init__(self, name):
        self.name = name

    def __str__(self):
        return self.name


class Context:
    def __init__(self, target_profile=None, **options):
        self.profile, self.options = target_profile, options

    def set_classical_seed(self, seed):
        pass

    set_quantum_seed = set_classical_seed

    def eval(self, source):
        self.source = source

    def run(self, entry, shots, *args, seed=None):
        return [(Result("One"), [True, 1.5])] * shots

    def compile(self, entry, *args):
        if self.profile == "Adaptive":
            os.kill(os.getpid(), signal.SIGSEGV)
        raise type("QSharpError", (Exception,), {})("Qdk.Qsc.Test.Rejected (https://aka.ms/x)\\n  detail")
'''


def run_repro(root, script, *arguments):
    """Runs a rendered repro as a real process against the stand-in qdk package."""
    (root / "qdk").mkdir(exist_ok=True)
    (root / "qdk/__init__.py").write_text(STUB_QDK)
    (root / "repro.py").write_text(script)
    return subprocess.run([sys.executable, str(root / "repro.py"), *arguments], capture_output=True, text=True,
                          env=dict(os.environ, PYTHONPATH=str(root)))


def review_config(root):
    return {
        "work_dir": str(root / "work"), "venv": str(root / "venv"), "repository": str(root),
        "refs": {"reference": "a" * 40, "candidate": "b" * 40}, "input": {},
        "profiles": ["Base"], "limits": DEFAULT_LIMITS | {"jobs": 1, "shots": 2},
        "keep_qir": False, "name": "review", "cache_dir": str(root / "cache"),
        "cache_budget_mb": 10, "report": str(root / "report.md"),
    }


class ConfigurationTests(unittest.TestCase):
    def test_failed_json_publication_preserves_previous_artifact(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "manifest.json"
            write_json(path, {"previous": True})
            with patch("pathlib.Path.replace", side_effect=OSError("publication failed")):
                with self.assertRaisesRegex(OSError, "publication failed"):
                    write_json(path, {"new": True})
            self.assertEqual(read_json(path), {"previous": True})
            self.assertEqual(list(path.parent.iterdir()), [path])

    def test_bundled_smoke_config_resolves_repository(self):
        with patch("harness.common.resolve_ref", side_effect=lambda repo, ref: ref):
            config = load_config(KIT / "tests" / "smoke.json")
        self.assertEqual(Path(config["repository"]), KIT.parents[1])

    def test_config_outside_checkout_uses_sandbox_defaults(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "review.json"
            write_json(path, {"reference": "old", "candidate": "new"})
            with patch("harness.common.git", return_value=""), patch(
                "harness.common.resolve_ref", side_effect=lambda repo, ref: ref + "-sha"
            ), patch.dict(os.environ, {"REVIEW_KIT_CACHE": ""}):
                config = load_config(path)
            self.assertEqual(config["refs"], {"reference": "old-sha", "candidate": "new-sha"})
            self.assertEqual(config["repository"], "/work/qdk")
            self.assertEqual(config["venv"], "/opt/qdk-venv")
            self.assertEqual(config["work_dir"], "/work/compiler-review-kit/scratch/review")
            self.assertEqual(config["build_dir"], "/work/compiler-review-kit/build")
            self.assertEqual(config["cache_dir"], "/work/cache/compiler-review-kit")
            self.assertEqual(config["report"], "/exchange/from_copilot/review.md")
            self.assertEqual(config["profiles"], ["Base", "Adaptive_RIF", "Adaptive"])
            self.assertEqual(config["debug_validation"], "none")

    def test_explicit_debug_and_adaptive_ri_remain_supported(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "review.json"
            for mode in ("targeted", "all"):
                with self.subTest(mode=mode):
                    write_json(path, {"reference": "old", "candidate": "new",
                                      "profiles": ["Adaptive_RI"], "debug_validation": mode})
                    with patch("harness.common.git", return_value=""), patch(
                        "harness.common.resolve_ref", side_effect=lambda repo, ref: ref
                    ):
                        config = load_config(path)
                    self.assertEqual(config["profiles"], ["Adaptive_RI"])
                    self.assertEqual(config["debug_validation"], mode)

    def test_path_overrides_remain_config_relative(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "config" / "review.json"
            overrides = {"repository": "../repo", "venv": "../python", "work_dir": "scratch",
                         "build_dir": "../builds", "cache_dir": "../evidence", "report": "out/report.md"}
            write_json(path, {"reference": "old", "candidate": "new", **overrides})
            with patch("harness.common.git", return_value=""), patch(
                "harness.common.resolve_ref", side_effect=lambda repo, ref: ref
            ), patch.dict(os.environ, {"REVIEW_KIT_CACHE": "/other-cache"}):
                config = load_config(path)
            for field, value in overrides.items():
                with self.subTest(field=field):
                    self.assertEqual(config[field], str((path.parent / value).resolve()))

    def test_named_reviews_isolate_scratch_and_reports(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "review.json"
            configs = []
            with patch("harness.common.git", return_value=""), patch(
                "harness.common.resolve_ref", side_effect=lambda repo, ref: ref
            ):
                for name in ("first", "second"):
                    write_json(path, {"reference": "old", "candidate": "new", "name": name})
                    configs.append(load_config(path))
            self.assertNotEqual(configs[0]["work_dir"], configs[1]["work_dir"])
            self.assertEqual(configs[0]["report"], "/exchange/from_copilot/first.md")
            self.assertEqual(configs[1]["report"], "/exchange/from_copilot/second.md")
            self.assertEqual(configs[0]["build_dir"], configs[1]["build_dir"])

    def test_worker_limits_fit_cpus_and_memory(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            limit = root / "memory.max"
            limit.write_text("max\n")
            self.assertIsNone(container_memory_mb(limit))
            limit.write_text(f"{8 * 1024 ** 3}\n")
            self.assertEqual(container_memory_mb(limit), 8192)
            (root / "meminfo").write_text("MemTotal:       65011712 kB\nMemFree:  1 kB\n")
            self.assertEqual(host_memory_mb(root / "meminfo"), 63488)
            quota = root / "cpu.max"
            quota.write_text("max 100000\n")
            unlimited = available_cpus(quota)
            quota.write_text("250000 100000\n")
            self.assertEqual(available_cpus(quota), min(unlimited, 2))
        self.assertEqual(sized_limits({}, None, None), (DEFAULT_LIMITS, []))
        self.assertEqual(sized_limits({}, None, 32)[0]["jobs"], 32)
        # Memory, not CPUs, bounds parallelism: each worker keeps at least 4 GiB of address space.
        limits, warnings = sized_limits({}, 65536, 32)
        self.assertEqual((limits["jobs"], limits["memory_mb"], warnings), (15, 4232, []))
        limits, warnings = sized_limits({}, 40960, 2)
        self.assertEqual((limits["jobs"], limits["memory_mb"], warnings), (2, 16384, []))
        limits, warnings = sized_limits({}, 8192, 8)
        self.assertEqual((limits["jobs"], limits["memory_mb"], warnings), (1, 6144, []))
        limits, warnings = sized_limits({}, 4096, 8)
        self.assertEqual((limits["jobs"], limits["memory_mb"]), (1, 2048))
        self.assertIn("resource_exhausted", warnings[0])
        limits, warnings = sized_limits({"jobs": 4, "memory_mb": 16384}, 8192, 8)
        self.assertEqual((limits["jobs"], limits["memory_mb"]), (4, 16384))
        self.assertIn("OOM killer", warnings[0])

    def test_tool_versions_may_be_reported_on_stderr(self):
        version = tool_version([sys.executable, "-c", "import sys; print('qir-runner 0.9.7', file=sys.stderr)"])
        self.assertEqual(version, "qir-runner 0.9.7")

    def test_derived_name_cannot_escape_scratch_root(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "review.json"
            write_json(path, {"reference": "old", "candidate": "new", "report": ".."})
            with patch("harness.common.resolve_ref", side_effect=lambda repo, ref: ref):
                with self.assertRaisesRegex(ReviewError, "set name explicitly"):
                    load_config(path)

    def test_unknown_field(self):
        with self.assertRaisesRegex(ReviewError, "unknown"):
            validate({"reference": "a", "candidate": "b", "profiels": []}, read_json(KIT / "review.schema.json"))

    def test_bool_is_not_a_number(self):
        with self.assertRaisesRegex(ReviewError, "integer"):
            validate({"reference": "a", "candidate": "b", "limits": {"shots": True}}, read_json(KIT / "review.schema.json"))

    def test_duplicate_json_keys(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "bad.json"
            path.write_text('{"candidate": "a", "candidate": "b"}')
            with self.assertRaisesRegex(ReviewError, "Duplicate"):
                read_json(path)

    def test_cases_require_explicit_oracle(self):
        with self.assertRaisesRegex(ReviewError, "oracle"):
            validate([{"id": "x", "source": "", "entry": "Main()"}], read_json(KIT / "cases.schema.json"))

    def test_duplicate_case_ids(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "cases.json"
            write_json(path, [CASE, CASE])
            with self.assertRaisesRegex(ReviewError, "duplicate"):
                load_cases(path, {"input": {}, "profiles": ["Base"], "limits": {"shots": 2, "seed": 1}}, directory)

    def test_exclusions_are_recorded(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "cases.json"
            write_json(path, [CASE])
            config = {"input": {"exclusions": [{"match": "test", "reason": "budget"}]}}
            cases, skipped = load_cases(path, config, directory)
            self.assertEqual(cases, [])
            self.assertEqual(skipped, [{"id": "test", "reason": "budget"}])


class RecordTests(unittest.TestCase):
    def test_nested_values_and_shot_multiplicity(self):
        text = frame(
            "OUTPUT\tTUPLE\t5\troot",
            "OUTPUT\tINT\t42\ti",
            "OUTPUT\tBOOL\ttrue\tb",
            "OUTPUT\tDOUBLE\t-0.0\td",
            "OUTPUT\tARRAY\t1\ta",
            "OUTPUT\tRESULT\t1\tr",
            "OUTPUT\tTUPLE\t0\tu",
        )
        parsed = parse_output(text + text, 2)
        expected = encode((42, True, -0.0, [1], None))
        expected["items"][3]["items"][0] = ONE
        self.assertEqual(parsed, [expected, expected])
        self.assertNotEqual(encode(0.0), encode(-0.0))

    def test_array_and_tuple_remain_distinct(self):
        self.assertNotEqual(encode([1]), encode((1,)))

    def test_nan_and_infinity(self):
        self.assertEqual(parse_output(frame("OUTPUT\tDOUBLE\tNaN"), 1), [encode(float("nan"))])
        self.assertEqual(parse_output(frame("OUTPUT\tDOUBLE\tinf"), 1), [encode(float("inf"))])

    def test_invalid_protocols(self):
        invalid = [
            "",
            "START\nEND\t0\n",
            "START\nSTART\n",
            frame("OUTPUT\tARRAY\t2", "OUTPUT\tINT\t1"),
            frame("OUTPUT\tARRAY\t-1"),
            frame("OUTPUT\tINT\t1", "OUTPUT\tINT\t2"),
            frame("OUTPUT\tBOOL\t1"),
            frame("OUTPUT\tRESULT\t2"),
            frame("OUTPUT\tOTHER\t1"),
            frame("OUTPUT\tINT\t1").replace("END\t0", "END\t1"),
            frame("OUTPUT\tINT\t1") + "trailing garbage\n",
        ]
        for text in invalid:
            with self.subTest(text=text), self.assertRaises(ReviewError):
                parse_output(text, 1)

    def test_wrong_shot_count(self):
        with self.assertRaisesRegex(ReviewError, "expected 2"):
            parse_output(frame("OUTPUT\tINT\t1"), 2)

    def test_expected_type_validation(self):
        for value in (ONE, encode((1, False, -0.0)), encode(float("nan"))):
            validate_value(value)
        for value in ({"type": "result", "value": True}, {"type": "double", "value": "-0.0"},
                      {"type": "tuple", "items": []}, {"type": "unit", "value": None}):
            with self.subTest(value=value), self.assertRaises(ReviewError):
                validate_value(value)
        with self.assertRaises(ReviewError):
            validate_value({"type": "double", "value": "0x1p+999999999999"})


class ClassificationTests(unittest.TestCase):
    def test_wrong_result_regression(self):
        candidate = good()
        candidate["profiles"]["Base"]["runner"]["values"] = [ZERO, ZERO]
        self.assertEqual(compare(CASE, good(), candidate)[0]["verdict"], "regression_candidate")

    def test_validated_fix(self):
        reference = good()
        reference["profiles"]["Base"]["compile"] = {"status": "panic", "message": "panic"}
        self.assertEqual(compare(CASE, reference, good())[0]["verdict"], "fix_candidate")

    def test_acceptance_is_not_a_fix(self):
        case = CASE | {"oracle": {"kind": "compile_only"}}
        reference = good()
        reference["profiles"]["Base"]["compile"] = {"status": "diagnostic"}
        self.assertEqual(compare(case, reference, good())[0]["verdict"], "newly_accepted_unvalidated")

    def test_stochastic_observations_not_miscompile(self):
        case = CASE | {"oracle": {"kind": "observe"}}
        candidate = good(ZERO)
        self.assertEqual(compare(case, good(), candidate)[0]["verdict"], "inconclusive")

    def test_changed_simulator_without_expected_is_ambiguous(self):
        self.assertEqual(compare(CASE, good(), good(ZERO))[0]["verdict"], "inconclusive")

    def test_unit_is_not_an_oracle(self):
        unit = {"type": "unit"}
        self.assertEqual(endpoint(CASE, good(unit), "Base"), "unit_unvalidated")

    def test_runner_failure_not_success(self):
        candidate = good()
        candidate["profiles"]["Base"]["runner"] = {"status": "runner_error", "returncode": 1}
        self.assertEqual(endpoint(CASE, candidate, "Base"), "execution_failure")

    def test_parser_failure_is_infrastructure(self):
        candidate = good()
        candidate["profiles"]["Base"]["runner"] = {"status": "parser_error"}
        self.assertEqual(endpoint(CASE, candidate, "Base"), "parser_error")
        self.assertEqual(compare(CASE, good(), candidate)[0]["verdict"], "inconclusive")

    def test_explicit_expected_detects_shared_wrong_answer(self):
        case = CASE | {"oracle": {"kind": "deterministic", "expected": ONE}}
        self.assertEqual(endpoint(case, good(ZERO), "Base"), "wrong_result")

    def test_simulator_panic_is_not_hidden_by_successful_qir(self):
        candidate = good()
        candidate["simulator"] = {"status": "panic", "message": "native panic"}
        self.assertEqual(compare(CASE, good(), candidate)[-1]["verdict"], "simulator_regression_candidate")

    def test_other_profiles_continue_after_panic(self):
        case = CASE | {"profiles": ["Base", "Adaptive"]}
        config = {"keep_qir": False}
        build = {"sha": "sha", "mode": "release"}
        calls = []

        def fake_stage(config, build, case, name, profile=None, qir_path=None):
            calls.append((name, profile))
            if name == "simulate":
                return {"status": "timeout"}
            if name == "compile":
                return {"status": "panic"} if profile == "Base" else {"status": "ok", "qir": "qir"}
            return {"status": "ok", "values": [ONE, ONE]}

        with tempfile.TemporaryDirectory() as directory, patch("harness.runner.stage", side_effect=fake_stage):
            result = run_case(config, build, case, directory)
        self.assertEqual(result["profiles"]["Base"]["compile"]["status"], "panic")
        self.assertEqual(result["profiles"]["Adaptive"]["runner"]["status"], "ok")
        self.assertIn(("compile", "Adaptive"), calls)

    def test_historical_failure_qir_is_kept(self):
        with tempfile.TemporaryDirectory() as directory:
            results = {"reference": good(), "candidate": good(), "historical_reference": good()}
            results["historical_reference"]["profiles"]["Base"]["runner"]["values"] = [ZERO, ZERO]
            for name, result in results.items():
                path = Path(directory) / f"{name}.ll"
                path.write_text("raw")
                result["profiles"]["Base"]["compile"]["qir_path"] = str(path)
            prune_qir({"keep_qir": False}, CASE, results)
            self.assertTrue((Path(directory) / "historical_reference.ll").exists())


class ProcessTests(unittest.TestCase):
    def call(self, code, timeout=3):
        with tempfile.TemporaryDirectory() as directory:
            return isolated(
                [sys.executable, "-c", code], payload={}, env=os.environ.copy(),
                cwd=directory, timeout=timeout,
            )

    def test_timeout(self):
        self.assertEqual(self.call("import time; time.sleep(20)", timeout=0.2)["status"], "timeout")

    def test_signal(self):
        silent = self.call("import os,signal; os.kill(os.getpid(), signal.SIGSEGV)")
        self.assertEqual((silent["status"], silent["message"]),
                         ("crash", "process killed by SIGSEGV (no output; possibly a native stack overflow)"))
        loud = self.call("import os,signal,sys; print('abort', file=sys.stderr); os.kill(os.getpid(), signal.SIGABRT)")
        self.assertEqual((loud["status"], loud["message"]), ("crash", "process killed by SIGABRT"))
        record = {"compile": silent}
        self.assertEqual(table_cell(record, None, width=80),
                         "CRASH: process killed by SIGSEGV (no output; possibly a native stack overflow)")
        with patch("sys.stdout", io.StringIO()) as output:
            print_exec([{"label": "candidate", "sha": "a" * 40, "mode": "release", "exit": -11, "panics": [],
                         "exception": None, "log": "log"}])
        self.assertIn("exit=-11 (SIGSEGV)", output.getvalue())

    def test_memory_exhaustion_is_not_a_crash(self):
        kill = "import os,signal; os.kill(os.getpid(), signal.SIGKILL)"
        # The cgroup OOM counter, when readable, tells the OOM killer apart from a person's kill -9.
        for counter, status, message in (([0, 1], "resource_exhausted", "OOM killer"),
                                         ([None, None], "resource_exhausted", "likely memory exhaustion"),
                                         ([0, 0], "interrupted", "outside the harness")):
            with self.subTest(counter=counter), patch("harness.common.oom_kills", side_effect=counter):
                killed = self.call(kill)
            self.assertEqual(killed["status"], status)
            self.assertIn(message, killed["message"])
        aborted = self.call("import os,sys; print('memory allocation of 1048576 bytes failed', file=sys.stderr); "
                            "sys.stderr.flush(); os.abort()")
        self.assertEqual(aborted["status"], "resource_exhausted")

    def test_outside_interruption_is_not_a_crash(self):
        for name in ("SIGTERM", "SIGINT", "SIGHUP"):
            with self.subTest(signal=name):
                result = self.call(f"import os,signal,time; signal.signal(signal.{name}, signal.SIG_DFL); "
                                   f"os.kill(os.getpid(), signal.{name}); time.sleep(5)")
                self.assertEqual(result["status"], "interrupted")
                self.assertIn("outside the harness", result["message"])

    def test_missing_json(self):
        self.assertEqual(self.call("print('not json')")["status"], "infrastructure_error")

    def test_nonzero_with_success_shaped_stdout(self):
        result = self.call('import sys; print(\'{"status":"ok"}\'); sys.exit(1)')
        self.assertEqual(result["status"], "infrastructure_error")

    def test_stderr_preserved(self):
        result = self.call('import sys; print("stage",file=sys.stderr); print(\'{"status":"panic"}\')')
        self.assertEqual(result["status"], "panic")
        self.assertIn("stage", result["stderr"])


class WorkerBoundaryTests(unittest.TestCase):
    def call(self, error):
        output = io.StringIO()
        with patch("harness.worker.execute", side_effect=error), patch(
            "sys.stdin", io.StringIO("{}")
        ), patch("sys.stdout", output):
            worker.main()
        return json.loads(output.getvalue())

    def test_panic_exception_is_a_base_exception(self):
        class PanicException(BaseException):
            pass

        self.assertEqual(self.call(PanicException("native panic"))["status"], "panic")

    def test_openqasm_errors_are_diagnostics_and_programs_are_imported(self):
        class QasmError(BaseException):
            pass

        self.assertEqual(self.call(QasmError("Qdk.Qasm.Parser.Token"))["status"], "diagnostic")
        imported = []
        ctx = SimpleNamespace(import_openqasm=lambda source, **options: imported.append((source, options)))
        openqasm = ModuleType("qdk.openqasm")
        openqasm.ProgramType = SimpleNamespace(File="file")
        with patch.dict(sys.modules, {"qdk": ModuleType("qdk"), "qdk.openqasm": openqasm}):
            self.assertEqual(worker.load_case(ctx, {"openqasm": "OPENQASM 3.0;"}), ("qasm_import.Program()", ()))
        self.assertEqual(imported, [("OPENQASM 3.0;", {"name": "Program", "program_type": "file"})])
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "p.qasm").write_text("OPENQASM 3.0;\nqubit q;\n")
            base = {"id": "q", "openqasm_file": "p.qasm", "oracle": {"kind": "observe"}}
            bundle_cases([base], root, root / "bundle")
            self.assertEqual(read_json(root / "bundle/cases.json")[0]["openqasm"], "OPENQASM 3.0;\nqubit q;\n")
            for extra in ({"source": "operation Main() : Unit {}"}, {"adapter": "a.py"}, {"openqasm": "x"}):
                with self.subTest(extra=extra), self.assertRaisesRegex(ReviewError, "stand-alone program|not both"):
                    bundle_cases([base | extra], root, root / "rejected")
            qasm = {key: value for key, value in CASE.items() if key not in ("source", "entry")}
            script = source_repro(qasm | {"openqasm": "OPENQASM 3.0;\nqubit q;\n",
                                          "oracle": {"kind": "deterministic", "expected": ONE}})
        self.assertIn('ctx.import_openqasm(OPENQASM, name="Program", program_type=ProgramType.File)', script)

    def test_python_error_is_infrastructure(self):
        result = self.call(ValueError("bad adapter"))
        self.assertEqual(result["status"], "infrastructure_error")
        self.assertIn("bad adapter", result["traceback"])

    def test_memory_error_is_resource_exhaustion(self):
        self.assertEqual(self.call(MemoryError())["status"], "resource_exhausted")

    def test_runner_reads_qir_from_a_file(self):
        # Releases before 0.9.6 require --file and ignore stdin. The runner is not executed, so the
        # test also passes where TMPDIR is mounted noexec (the sandbox's /tmp).
        def runner(args, **kwargs):
            self.assertEqual(args[:3], ["/venv/bin/qir-runner", "-f", "/scratch/Base.ll"])
            self.assertNotIn("input", kwargs)
            return subprocess.CompletedProcess(args, 0, stdout=frame("OUTPUT\tRESULT\t1"), stderr="")

        job = {"stage": "runner", "runner": "/venv/bin/qir-runner", "qir_path": "/scratch/Base.ll", "shots": 1,
               "seed": 1, "memory_mb": 16384}
        with patch("harness.worker.resource.setrlimit"), patch("harness.worker.subprocess.run", side_effect=runner):
            result = worker.execute(job)
        self.assertEqual((result["status"], result["values"]), ("ok", [ONE]))

    def test_resource_exhaustion_is_inconclusive(self):
        exhausted_runner = {"profiles": {"Base": {"compile": {"status": "ok"},
                                                  "runner": {"status": "resource_exhausted"}}}}
        self.assertEqual(endpoint(CASE, exhausted_runner, "Base"), "resource_exhausted")
        case = CASE | {"oracle": {"kind": "deterministic", "expected": ONE}}
        exhausted_compile = good() | {"profiles": {"Base": {"compile": {"status": "resource_exhausted"}}}}
        self.assertEqual(compare(case, good(), exhausted_compile)[0]["verdict"], "inconclusive")

    def test_interrupt_is_not_swallowed(self):
        with self.assertRaises(KeyboardInterrupt):
            self.call(KeyboardInterrupt())


class HelperTests(unittest.TestCase):
    def test_package_boundaries_are_preserved(self):
        with tempfile.TemporaryDirectory() as directory:
            copied = snapshot_project(KIT / "examples/project", Path(directory), {})
            manifest = read_json(copied / "qsharp.json")
            self.assertFalse(Path(manifest["dependencies"]["Dependency"]["path"]).is_absolute())
            dependency = (copied / manifest["dependencies"]["Dependency"]["path"]).resolve()
            self.assertNotEqual(copied, dependency)
            self.assertTrue((dependency / "src/MeasureOne.qs").exists())
            self.assertFalse((copied / "src/MeasureOne.qs").exists())

    def test_ddmin_preserves_predicate(self):
        self.assertEqual(ddmin(["a", "bug", "b", "c"], lambda parts: "bug" in parts), ["bug"])

    def test_inference_is_conservative(self):
        self.assertEqual(infer_entry("namespace A { @EntryPoint() operation Go() : Unit {} }"), "A.Go()")
        self.assertIsNone(infer_entry("operation Main(x : Int) : Unit {}"))
        self.assertIsNone(infer_entry("namespace A {} namespace B { operation Main() : Unit {} }"))

    def test_issue_selection_includes_closed_and_explicit_older_issues(self):
        config = {
            "repository": "/unused",
            "refs": {"reference": "old", "candidate": "new"},
            "input": {"issues": {"author": "amcasey", "min_number": 3461, "include": [3440]}},
        }
        requests = []

        def api(endpoint, paginated=False):
            requests.append(endpoint)
            if "?creator=" in endpoint:
                return [{"number": 3500}, {"number": 3400}]
            if "/comments?" in endpoint:
                return []
            number = int(endpoint.rsplit("/", 1)[1])
            return {"number": number, "html_url": "url", "title": "title", "state": "closed", "body": "body", "updated_at": "date"}

        with tempfile.TemporaryDirectory() as directory, patch("harness.discovery._api", side_effect=api), patch(
            "harness.discovery.git", return_value=git_log(("Person", "person@example.com", "Fix #3600"))
        ):
            path = Path(directory) / "issues.json"
            snapshot_issues(config, path)
            snapshot = read_json(path)
        self.assertEqual([i["number"] for i in snapshot["issues"]], [3440, 3500, 3600])
        self.assertTrue(any("state=all" in r for r in requests))

    def test_unresolvable_commit_reference_is_skipped_but_selected_issue_is_not(self):
        def api(endpoint, paginated=False):
            if "/comments?" in endpoint:
                return []
            number = int(endpoint.rsplit("/", 1)[1])
            if number in (4070, 4071):
                status = "Not Found (HTTP 404)" if number == 4070 else "Gone (HTTP 410)"
                raise ReviewError(f"Command failed (1): gh api repos/microsoft/qdk/issues/{number}\ngh: {status}")
            return {"number": number, "html_url": "url", "title": "title", "state": "open", "body": "body",
                    "updated_at": "date", **({"pull_request": {}} if number == 3982 else {})}

        def config(include):
            return {
                "repository": "/unused",
                "refs": {"reference": "old", "candidate": "new"},
                "input": {"issues": {"include": include}},
            }

        log = git_log(
            ("Person", "person@example.com", "Bump actions (actions/checkout #4070); fixes #3600, see #4071"),
            # Bots quote other repositories' release notes; only the subject's PR number counts.
            ("dependabot[bot]", "49699333+dependabot[bot]@users.noreply.github.com",
             "Bump the github-actions group (#3982)\n\nRelease notes: fixed #821 and #1602"),
        )
        with tempfile.TemporaryDirectory() as directory, patch("harness.discovery._api", side_effect=api), patch(
            "harness.discovery.git", return_value=log
        ):
            path = Path(directory) / "issues.json"
            with redirect_stderr(io.StringIO()):
                snapshot_issues(config([]), path)
            snapshot = read_json(path)
            self.assertEqual([i["number"] for i in snapshot["issues"]], [3600])
            self.assertEqual(snapshot["pr_references"], [3982])
            self.assertEqual(snapshot["unresolved_references"], [4070, 4071])
            with self.assertRaisesRegex(ReviewError, "HTTP 404"):
                snapshot_issues(config([4070]), path)

    def test_changed_package_cache_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "qdk").mkdir()
            (root / "qdk/file.py").write_text("before")
            build = {"overlay": directory, "package_digest": tree_digest(root / "qdk")}
            (root / "qdk/file.py").write_text("after")
            with self.assertRaisesRegex(ReviewError, "package changed"):
                verify_build(build)

    def test_offline_crate_gaps_are_found_before_building(self):
        lockfile = (
            'version = 4\n\n[[package]]\nname = "qsc"\nversion = "0.0.0"\n\n'
            '[[package]]\nname = "env_logger"\nversion = "0.11.11"\n'
            'source = "registry+https://github.com/rust-lang/crates.io-index"\n\n'
            '[[package]]\nname = "log"\nversion = "0.4.29"\nsource = "sparse+https://example/index/"\n'
        )
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            self.assertIsNone(missing_crates(lockfile, home))
            (home / "registry/cache/feed").mkdir(parents=True)
            (home / "registry/cache/feed/log-0.4.29.crate").write_text("")
            self.assertEqual(missing_crates(lockfile, home), ["env_logger-0.11.11"])
            config = {"repository": directory, "refs": {"reference": "a" * 40, "candidate": "b" * 40}}

            def show(repo, *args):
                if args[1].startswith("b"):
                    raise ReviewError("no lockfile")
                return lockfile

            with patch("harness.builds.git", side_effect=show):
                with patch.dict(os.environ, {"CARGO_NET_OFFLINE": "true", "CARGO_HOME": directory}):
                    self.assertEqual(offline_gaps(config), {"reference": ["env_logger-0.11.11"]})
                with patch.dict(os.environ, {"CARGO_NET_OFFLINE": "false", "CARGO_HOME": directory}):
                    self.assertEqual(offline_gaps(config), {})

    def test_inline_repro_is_valid_python(self):
        compile(source_repro(CASE | {"oracle": {"kind": "deterministic", "expected": ONE}}), "<repro>", "exec")
        with self.assertRaisesRegex(ReviewError, "explicit expected value"):
            source_repro(CASE)

    def test_report_handles_incomplete_run_and_protects_existing_file(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_json(root / "manifest.json", {
                "config": {"refs": {"reference": "old", "candidate": "new"}},
                "mode": "release", "status": "failed", "skipped": [],
                "case_identities": {CASE["id"]: case_identity(CASE)},
            })
            write_json(root / "cases.json", [CASE])
            (root / "results.jsonl").write_text("")
            output = root / "report.md"
            generate_report(root, output)
            self.assertIn("run status: `failed`", output.read_text())
            with self.assertRaisesRegex(ReviewError, "Report exists"):
                generate_report(root, output)


def comparison_row(case_id, statuses, message="", verdicts=None):
    """A results.jsonl row; statuses maps profile -> (reference, candidate)."""
    rows, profiles = [], {}
    for profile, (old, new) in statuses.items():
        verdict = (verdicts or {}).get(profile) or (
            "regression_candidate" if old == "validated" and new != "validated"
            else "fix_candidate" if new == "validated" and old != "validated"
            else "validated_unchanged" if old == new == "validated"
            else "pre_existing_or_changed_failure"
        )
        rows.append({"profile": profile, "reference": old, "candidate": new, "verdict": verdict})
        compiled = {"status": "ok", "seconds": 0.5} if new == "validated" else {"status": "panic", "message": message, "seconds": 0.5}
        profiles[profile] = {"compile": compiled}
    result = {"profiles": profiles}
    return {"case": case_id, "results": {"reference": result, "candidate": result}, "comparison": rows}


def write_run(root, rows, refs=None, cases_path=None, cases=None):
    root = Path(root)
    root.mkdir(parents=True, exist_ok=True)
    cases = cases or [CASE | {"id": row["case"]} for row in rows]
    write_json(root / "manifest.json", {
        "config": {"refs": refs or {"reference": "a" * 40, "candidate": "b" * 40}},
        "status": "complete", "mode": "release", "cases_path": str(cases_path or root / "cases.json"),
        "case_identities": {case["id"]: case_identity(case) for case in cases},
    })
    write_json(root / "cases.json", cases)
    (root / "results.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
    return root


class AnalysisTests(unittest.TestCase):
    def test_summary_groups_simulator_failures(self):
        candidate = good()
        candidate["simulator"] = {"status": "panic", "message": "new simulator panic"}
        row = {"case": "test", "results": {"reference": good(), "candidate": candidate},
               "comparison": compare(CASE, good(), candidate)}
        with tempfile.TemporaryDirectory() as directory:
            summary = summarize_run(write_run(directory, [row]))
        group = next(group for group in summary["candidate_failures"] if group["profile"] == "Unrestricted")
        self.assertEqual((group["status"], group["signature"]), ("panic", "new simulator panic"))

    def test_signature_normalization_groups_ids(self):
        a = normalize_signature("PostArgPromote: Expr 67 passes Expr 70\nsecond line")
        b = normalize_signature("\n  PostArgPromote: Expr 1   passes Expr 2")
        self.assertEqual(a, b)
        self.assertEqual(a, "PostArgPromote: Expr N passes Expr N")

    def test_profile_hierarchy(self):
        statuses = {"Base": "rejected", "Adaptive_RI": "validated", "Adaptive_RIF": "validated", "Adaptive": "rejected"}
        self.assertEqual(
            hierarchy_violations(statuses),
            [("Adaptive_RI", "Adaptive", "rejected"), ("Adaptive_RIF", "Adaptive", "rejected")],
        )
        self.assertEqual(hierarchy_violations({"Adaptive_RIF": "validated", "Adaptive": "validated"}), [])

    def test_summary_tables_signatures_and_new_hierarchy_violations(self):
        with tempfile.TemporaryDirectory() as directory:
            run = write_run(directory, [
                comparison_row("one", {"Adaptive_RIF": ("validated", "validated"), "Adaptive": ("validated", "panic")},
                               "Local 4 is not bound"),
                comparison_row("two", {"Adaptive_RIF": ("panic", "panic"), "Adaptive": ("panic", "panic")},
                               "Local 9 is not bound"),
            ])
            summary = summarize_run(run)
        self.assertEqual(summary["verdicts"]["regression_candidate"], 1)
        self.assertEqual(summary["flagged"][0]["signature"], "Local N is not bound")
        groups = {(g["profile"], g["signature"]): g for g in summary["candidate_failures"]}
        self.assertEqual(groups[("Adaptive", "Local N is not bound")]["count"], 2)
        self.assertEqual(groups[("Adaptive", "Local N is not bound")]["reference"], {"validated": 1, "panic": 1})
        self.assertEqual(summary["hierarchy"]["candidate"], 1)
        self.assertEqual(summary["hierarchy"]["new_at_candidate"][0]["case"], "one")

    def test_run_comparison_selection_and_export(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            manifest = root / "cases" / "cases.json"
            (root / "cases" / "adapters").mkdir(parents=True)
            (root / "cases" / "adapters" / "x.py").write_text("def prepare(ctx):\n    return 'Main()', ()\n")
            write_json(manifest, [CASE | {"id": "fixed"}, CASE | {"id": "lost"},
                                  {"id": "py", "adapter": "adapters/x.py", "oracle": {"kind": "compile_only"}}])
            old = write_run(root / "old", [
                comparison_row("fixed", {"Base": ("panic", "panic")}),
                comparison_row("lost", {"Base": ("panic", "validated")}),
            ], cases_path=manifest)
            new = write_run(root / "new", [
                comparison_row("fixed", {"Base": ("panic", "validated")}),
                comparison_row("lost", {"Base": ("panic", "panic")}),
            ], cases_path=manifest)
            result = compare_runs(old, new)
            directions = {c["examples"][0]: c["direction"] for c in result["changes"]}
            self.assertEqual(directions, {"fixed": "better", "lost": "worse"})
            self.assertEqual(result["reference_changes"], [])
            chosen = select_cases(old, new, "a=validated,b!=validated")
            self.assertEqual(chosen, ["lost"])
            output = root / "out" / "lost.json"
            export_run_cases(new, chosen, output)
            self.assertEqual([c["id"] for c in read_json(output)], ["lost"])
        with self.assertRaises(ReviewError):
            parse_selection("a==validated")

    def test_callable_stage_classifier(self):
        source = """
            struct Box { F : (Qubit => Unit) }
            function Make(op : (Qubit => Unit)) : (Qubit => Unit) { q => op(q) }
            operation Main() : Unit {
                let f = if true { H } else { X };
                ApplyToEach(Make(f), []);
            }
        """
        self.assertTrue({"factory", "closure", "record", "selection", "library"} <= callable_stages(source))
        self.assertEqual(callable_stages("operation Main() : Unit {}"), set())

    def test_issue_matching_uses_stable_prefix(self):
        snapshot = {"issues": [
            {"number": 1, "state": "open", "title": "[Panic] something",
             "body": "PostArgPromote/PostAll call invariant violation: Expr 3 passes Expr 5"},
            {"number": 2, "state": "closed", "title": "unrelated", "body": "no panic here"},
        ]}
        result = match_issues(snapshot, ["PostArgPromote/PostAll call invariant violation: Expr 67 passes Expr 70"])
        self.assertEqual([i["number"] for i in next(iter(result.values()))["issues"]], [1])


class ManifestTests(unittest.TestCase):
    def test_empty_selection_replaces_a_stale_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            row = comparison_row("test", {"Base": ("validated", "validated")})
            first = write_run(root / "first", [row])
            second = write_run(root / "second", [row])
            output = root / "selected.json"
            write_json(output, [CASE])
            args = parser().parse_args(["compare", str(first), str(second), "--select",
                                        "a=validated,b!=validated", "--output", str(output)])
            with patch("sys.stdout", io.StringIO()):
                run_command(args)
            self.assertEqual(read_json(output), [])

    def test_subset_rebases_relative_paths(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "a" / "adapters").mkdir(parents=True)
            (root / "a" / "adapters" / "x.py").write_text("")
            write_json(root / "a" / "cases.json", [
                {"id": "py-1", "adapter": "adapters/x.py", "oracle": {"kind": "compile_only"}}, CASE,
            ])
            write_json(root / "b.json", [CASE | {"id": "other"}])
            output = root / "c" / "d" / "subset.json"
            count = subset_manifests([root / "a" / "cases.json", root / "b.json"], output, ids=["other"], patterns=["py-*"])
            cases = read_json(output)
            self.assertEqual(count, 2)
            copied = (output.parent / cases[0]["adapter"]).resolve()
            self.assertNotEqual(copied, (root / "a/adapters/x.py").resolve())
            self.assertEqual(copied.read_text(), "")
            with self.assertRaisesRegex(ReviewError, "not found"):
                subset_manifests([root / "b.json"], output, ids=["missing"])
            # The same ID with the same content (provenance aside) is merged; different content is an error.
            write_json(root / "b2.json", [CASE | {"id": "other", "origin": "elsewhere"}])
            self.assertEqual(subset_manifests([root / "b.json", root / "b2.json"], output, patterns=["*"]), 1)
            write_json(root / "b3.json", [CASE | {"id": "other", "entry": "Other()"}])
            with self.assertRaisesRegex(ReviewError, "different content"):
                subset_manifests([root / "b.json", root / "b3.json"], output, patterns=["*"])


class ExecutionTests(unittest.TestCase):
    STDERR = (
        "thread '<unnamed>' (1234) panicked at source/compiler/qsc_x/src/a.rs:12:9:\n"
        "first message\nnote: run with RUST_BACKTRACE\n"
        "thread '<unnamed>' (1234) panicked at source/compiler/qsc_x/src/a.rs:12:9:\n"
        "first message\n"
        "Traceback (most recent call last):\n  File \"x.py\"\npyo3_runtime.PanicException: first message\n"
    )

    def test_panic_parsing_deduplicates(self):
        panics = parse_panics(self.STDERR)
        self.assertEqual(panics, [{"path": "source/compiler/qsc_x/src/a.rs", "line": 12, "column": 9,
                                   "message": "first message"}])
        self.assertEqual(last_exception(self.STDERR), "pyo3_runtime.PanicException: first message")

    def test_enclosing_function(self):
        text = "impl A {\n    pub(crate) fn outer(\n        x: u8,\n    ) {\n        let y = 1;\n    }\n}\nfn other() {}\n"
        self.assertEqual(enclosing_function(text, 5), "outer")
        self.assertEqual(enclosing_function(text, 8), "other")
        self.assertIsNone(enclosing_function(text, 1))

    def test_reproduction_verdict_precedes_exit_code(self):
        scenarios = [
            ("REPRODUCED\n", 0, "reproduces"),
            ("REPRODUCED: Adaptive differs\n", 1, "reproduces"),
            ("NOT REPRODUCED\n", 1, "not reproduced"),
            ("NOT REPRODUCED\n", 0, "not reproduced"),
            ("REPRODUCED\nNOT REPRODUCED\n", 1, "not reproduced"),
            ("NOT REPRODUCED\nREPRODUCED\n", 0, "reproduces"),
            ("", 0, "not reproduced"),
            ("Traceback: failure\n", 1, "exit 1"),
            ("", -11, "killed by SIGSEGV"),
            ("", "timeout", "timeout"),
            ("", "resource_exhausted", "resource_exhausted"),
            ("example: NOT REPRODUCED\n", 1, "exit 1"),
        ]
        for stdout, exit_code, expected in scenarios:
            with self.subTest(stdout=stdout, exit_code=exit_code):
                self.assertEqual(reproduction_status(stdout, exit_code), expected)

    def test_exec_and_recheck_preserve_verdict_outside_stdout_tail(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            script = root / "repro.py"
            script.write_text("")
            stdout = "REPRODUCED: original trigger\n" + "detail\n" * 500
            build = {"overlay": str(root), "worktree": str(root)}
            with patch("harness.execution.preflight", return_value={}), patch(
                "harness.execution.build_revision", return_value=build
            ), patch("harness.execution.supervise", return_value={
                "status": "ok", "returncode": 0, "stdout": stdout, "stderr": "",
            }):
                rows = exec_script({"venv": str(root)}, script, [("candidate", "a" * 40)],
                                   "release", root / "exec", 5)
            self.assertNotIn("REPRODUCED", rows[0]["stdout_tail"])
            self.assertEqual(rows[0]["reproduction"], "reproduces")
            with patch("harness.evidence.exec_script", return_value=rows), patch(
                "harness.evidence.prepare_builds", return_value={}
            ):
                table = evidence.recheck_scripts({}, [script], [], "release", root / "exec")
            output = io.StringIO()
            with patch("sys.stdout", output):
                evidence.print_recheck(table, ["candidate"])
            self.assertIn("reproduces", output.getvalue())

    def test_exec_reports_memory_exhaustion(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            script = root / "repro.py"
            script.write_text("import os, signal\nos.kill(os.getpid(), signal.SIGKILL)\n")
            (root / "venv/bin").mkdir(parents=True)
            (root / "venv/bin/python").symlink_to(sys.executable)
            build = {"overlay": str(root), "worktree": str(root)}
            with patch("harness.execution.preflight", return_value={}), patch(
                "harness.execution.build_revision", return_value=build
            ), patch("harness.common.oom_kills", side_effect=[0, 1]):
                rows = exec_script({"venv": str(root / "venv")}, script,
                                   [("candidate", "a" * 40)], "release", root / "exec", 30)
        self.assertEqual((rows[0]["exit"], rows[0]["reproduction"]), ("resource_exhausted", "resource_exhausted"))

    def test_timeout_terminates_the_process_group(self):
        code = ("import subprocess,sys,time\n"
                "child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'])\n"
                "print(child.pid, flush=True)\ntime.sleep(60)\n")
        with tempfile.TemporaryDirectory() as directory:
            result = supervise([sys.executable, "-c", code], env=os.environ.copy(), cwd=directory, timeout=0.5)
        self.assertEqual(result["status"], "timeout")
        pid = int(result["stdout"].strip())
        try:
            stat = Path(f"/proc/{pid}/stat")
            self.assertTrue(not stat.exists() or stat.read_text().split()[2] == "Z")
        finally:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

    def test_timeout_allows_nested_supervisor_cleanup(self):
        with tempfile.TemporaryDirectory() as directory:
            pidfile = Path(directory) / "child.pid"
            child = f"import os,pathlib,time; pathlib.Path({str(pidfile)!r}).write_text(str(os.getpid())); time.sleep(60)"
            parent = (
                "import os,signal,sys\n"
                f"sys.path.insert(0, {str(KIT)!r})\n"
                "from harness.common import supervise\n"
                "def interrupted(signum, frame):\n    raise SystemExit(128 + signum)\n"
                "signal.signal(signal.SIGTERM, interrupted)\n"
                f"supervise([sys.executable, '-c', {child!r}], env=os.environ.copy(), cwd={directory!r}, timeout=60)\n"
            )
            result = supervise([sys.executable, "-c", parent], env=os.environ.copy(), cwd=directory, timeout=0.5)
            self.assertEqual(result["status"], "timeout")
            pid = int(pidfile.read_text())
            try:
                stat = Path(f"/proc/{pid}/stat")
                self.assertTrue(not stat.exists() or stat.read_text().split()[2] == "Z")
            finally:
                try:
                    os.kill(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass


class ExtractionTests(unittest.TestCase):
    def test_hook_insertion(self):
        text = "fn helper<T: Into<u8>>(source: &str, expected: (u8, u8)) -> Result<(), String> where T: Copy {\n    body();\n}\n"
        patched = insert_at_function_start(text, "helper", "hook();")
        self.assertIn("{\n    hook();\n    body();", patched)
        with self.assertRaisesRegex(ReviewError, "exactly one"):
            insert_at_function_start(text + text, "helper", "hook();")
        with self.assertRaisesRegex(ReviewError, "exactly one"):
            insert_at_function_start(text, "missing", "hook();")

    def test_instrument_edits_owned_files(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "src").mkdir()
            (root / "src/utils.rs").write_text("fn check(source: &str) {\n}\n")
            spec = {"helper_file": "src/utils.rs", "helper_code": "\n// helper\n",
                    "hooks": [{"file": "src/utils.rs", "function": "check", "code": "dump(source);"}]}
            self.assertEqual(instrument(root, spec), ["src/utils.rs"])
            self.assertEqual((root / "src/utils.rs").read_text(), "fn check(source: &str) {\n    dump(source);\n}\n\n// helper\n")

    def test_dump_conversion(self):
        main = "@EntryPoint() operation Main() : Int { 1 }"
        lines = [
            json.dumps({"kind": "semantic", "test": "a::b", "source": main, "expected": {"type": "int", "value": 1}}),
            json.dumps({"kind": "semantic", "test": "a::c", "source": main, "expected": {"type": "int", "value": 1}}),
            json.dumps({"kind": "semantic", "test": "a::d", "source": "operation Other() : Unit {}",
                        "expected": {"type": "unit"}}),
            json.dumps({"kind": "semantic", "test": "a::e", "source": "x", "expected": None}),
            json.dumps({"kind": "qir_int", "test": "a::f", "source": main.replace("1 }", "2 }"),
                        "expected": {"type": "tuple", "items": [{"type": "double_bits", "value": 4607182418800017408}]}}),
            json.dumps({"kind": "semantic", "test": "a::g", "source": main.replace("1 }", "3 }"), "expected": {"type": "int", "value": 3}}),
            json.dumps({"kind": "semantic", "test": "a::h", "source": main.replace("1 }", "3 }"), "expected": {"type": "int", "value": 4}}),
        ]
        cases, stats = convert_dump(lines, "c" * 40, "crate")
        self.assertEqual(stats, {"records": 7, "unsupported_value": 1, "no_entry": 1, "conflict": 1})
        self.assertEqual(len(cases), 2)
        doubles = [c for c in cases if c["id"].startswith("t-qir_int-")]
        self.assertEqual(doubles[0]["oracle"]["expected"], {"type": "tuple", "items": [encode(1.0)]})
        validate(cases, read_json(KIT / "cases.schema.json"))


class AdapterReductionTests(unittest.TestCase):
    ADAPTER = (
        'SRC = """\noperation A() : Unit {}\noperation B() : Unit {}\n"""\n\n'
        "def prepare(ctx):\n    ctx.eval(SRC)\n    c = ctx.code\n"
        "    f = c.Wrap(c.Pick([c.A(), c.B()]))\n    return (c.Run, (f,))\n"
    )

    def test_variants_unwrap_calls_and_drop_elements(self):
        variants = list(adapter_variants(render_adapter(__import__("ast").parse(self.ADAPTER))))
        expressions = {line.strip() for v in variants for line in v.splitlines() if line.strip().startswith("f =")}
        self.assertIn("f = c.Pick([c.A(), c.B()])", expressions)
        self.assertIn("f = c.Wrap([c.A(), c.B()])", expressions)
        self.assertIn("f = c.Wrap(c.Pick([c.B()]))", expressions)
        for variant in variants:
            compile(variant, "<variant>", "exec")

    def test_qsharp_constants_round_trip(self):
        self.assertEqual(qsharp_constants(self.ADAPTER), ["SRC"])
        reduced = replace_constant(self.ADAPTER, "SRC", "operation A() : Unit {}\n")
        self.assertIn('SRC = """operation A() : Unit {}\n"""', reduced)
        self.assertNotIn("operation B", reduced)


class ReductionPredicateTests(unittest.TestCase):
    def test_adapter_reduction_exports_the_tested_project_bundle(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            original = root / "original"
            original.mkdir()
            shutil.copytree(KIT / "examples/project", original / "project")
            shutil.copytree(KIT / "examples/dependency", original / "dependency")
            (original / "adapter.py").write_text("def prepare(ctx):\n    return 'Example.Main()', ()\n")
            write_json(original / "cases.json", [{"id": "test", "adapter": "adapter.py", "project_root": "project",
                                                 "oracle": {"kind": "compile_only"}}])
            config = review_config(root)
            output = root / "output/reduced.json"
            with patch("harness.investigate.preflight", return_value={}), patch(
                "harness.execution.build_revision", return_value={"sha": "candidate"}
            ), patch("harness.investigate.stage", return_value={"status": "panic", "message": "target"}):
                attempts, adapter = reduce_adapter(config, original / "cases.json", "test", output,
                                                   "panic", "Base", "target", 1, False)
            self.assertEqual(attempts, 1)
            self.assertTrue(adapter.is_file())
            shutil.rmtree(original)
            cases, _ = load_cases(output, config, root / "replay")
            project = Path(cases[0]["project_root"])
            dependency = read_json(project / "qsharp.json")["dependencies"]["Dependency"]["path"]
            self.assertTrue((project / dependency / "src/MeasureOne.qs").is_file())

    def test_nonmatching_compile_skips_simulator_and_reference(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for compiled in ({"status": "ok", "qir": "unused QIR"},
                             {"status": "panic", "message": "different signature"}):
                predicate = ReductionPredicate(review_config(root), {}, CASE, root, "panic", "Base",
                                               "target signature", 1, True)
                with patch("harness.execution.build_revision", return_value={"sha": "candidate"}) as build, patch(
                    "harness.investigate.stage", return_value=compiled
                ) as execute, patch("harness.investigate.run_case") as run:
                    self.assertFalse(predicate("variant"))
                    self.assertFalse(predicate("variant"))
                    self.assertFalse(predicate("budget exhausted"))
                self.assertEqual(predicate.tested, 1)
                self.assertEqual(execute.call_count, 1)
                self.assertEqual(execute.call_args.args[3], "compile")
                self.assertEqual(build.call_count, 1)
                run.assert_not_called()

    def test_source_and_adapter_share_signature_and_reference_checks(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for adapter in (False, True):
                for preserve in (False, True):
                    with self.subTest(adapter=adapter, preserve=preserve):
                        case = CASE | {"oracle": {"kind": "deterministic", "expected": ONE}}
                        if adapter:
                            case["adapter"] = "original.py"
                        predicate = ReductionPredicate(review_config(root), {}, case, root / f"{adapter}-{preserve}",
                                                       "panic", "Base", "target", 10, preserve)
                        stages = [{"status": "panic", "message": "target"},
                                  {"status": "ok", "values": [ONE, ONE]}]
                        with patch("harness.execution.build_revision", side_effect=lambda config, sha, mode, tools: {
                            "sha": sha,
                        }) as build, patch("harness.investigate.stage", side_effect=stages) as execute, patch(
                            "harness.investigate.run_case", return_value=good()
                        ) as run:
                            self.assertTrue(predicate("replacement"))
                        self.assertEqual([call.args[3] for call in execute.call_args_list],
                                         ["compile", "simulate"] if preserve else ["compile"])
                        self.assertEqual(run.call_count, int(preserve))
                        self.assertEqual(build.call_count, 2 if preserve else 1)

    def test_wrong_result_reduction_keeps_full_semantic_validation(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            case = CASE | {"oracle": {"kind": "deterministic", "expected": ONE}}
            predicate = ReductionPredicate(review_config(root), {}, case, root, "wrong_result", "Base", "", 10, True)
            with patch("harness.execution.build_revision", return_value={"sha": "selected"}), patch(
                "harness.investigate.run_case", side_effect=[good(ZERO), good()]
            ) as run, patch("harness.investigate.stage") as execute:
                self.assertTrue(predicate("variant"))
            self.assertEqual(run.call_count, 2)
            execute.assert_not_called()

    def test_preexisting_wrong_result_reduction_requires_simulator_to_keep_the_oracle(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            case = CASE | {"oracle": {"kind": "deterministic", "expected": ONE}}
            miscompiled = good(ONE)
            miscompiled["profiles"]["Base"]["runner"]["values"] = [ZERO, ZERO]
            for result, expected in ((good(ZERO), False), (miscompiled, True)):
                with self.subTest(expected=expected):
                    predicate = ReductionPredicate(review_config(root), {}, case, root / str(expected),
                                                   "wrong_result", "Base", "", 10, False)
                    with patch("harness.execution.build_revision", return_value={"sha": "selected"}), patch(
                        "harness.investigate.run_case", return_value=result
                    ) as run:
                        self.assertEqual(predicate("variant"), expected)
                    self.assertEqual(run.call_count, 1)

    def test_wrong_result_variants_keep_the_original_failure(self):
        def miscompiled(value=ZERO):
            result = good(ONE)
            result["profiles"]["Base"]["runner"]["values"] = [value, value]
            return result

        case = CASE | {"oracle": {"kind": "deterministic", "expected": ONE}}
        drifted = good(ZERO)  # the deletion changed the program: its simulator no longer gives ONE
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            # A validated reference is not consulted for a variant that changed the program.
            predicate = ReductionPredicate(review_config(root), {}, case, root / "preserve", "wrong_result", "Base",
                                           "", 10, True)
            with patch("harness.execution.build_revision", return_value={"sha": "selected"}), patch(
                "harness.investigate.run_case", side_effect=[miscompiled(), good(), drifted]
            ) as run:
                self.assertTrue(predicate("original"))
                self.assertFalse(predicate("drifted"))
            self.assertEqual(run.call_count, 3)
            # --keep-observed also rejects a different wrong output.
            other = {"type": "int", "value": 7}
            predicate = ReductionPredicate(review_config(root), {}, case, root / "observed", "wrong_result", "Base",
                                           "", 10, False, keep_observed=True)
            with patch("harness.execution.build_revision", return_value={"sha": "selected"}), patch(
                "harness.investigate.run_case", side_effect=[miscompiled(), miscompiled(other), miscompiled()]
            ):
                self.assertEqual([predicate("original"), predicate("other"), predicate("same")], [True, False, True])


class GeneratorTests(unittest.TestCase):
    def test_generated_cases_are_valid_and_deterministic(self):
        with tempfile.TemporaryDirectory() as first, tempfile.TemporaryDirectory() as second:
            cases = callable_chains.generate(first, 12, 8, 6, seed=3, profiles=["Adaptive_RIF"])
            callable_chains.generate(second, 12, 8, 6, seed=3, profiles=["Adaptive_RIF"])
            self.assertEqual((Path(first) / "cases.json").read_text(), (Path(second) / "cases.json").read_text())
            validate(cases, read_json(KIT / "cases.schema.json"))
            loaded, _ = load_cases(Path(first) / "cases.json", {"input": {}, "profiles": ["Base"],
                                                                 "limits": {"shots": 2, "seed": 1}}, first)
            self.assertEqual(len(loaded), 26)
            for case in cases:
                validate_value(case["oracle"]["expected"])
                if "adapter" in case:
                    compile((Path(first) / case["adapter"]).read_text(), case["adapter"], "exec")

    def test_model_inverse_and_composition(self):
        tag = callable_chains.M.tag(5, 1, "c")
        identity = callable_chains.M.ident()
        self.assertEqual(tag.then(tag.adj()).perm, identity.perm)
        self.assertEqual(tag.then(tag.adj()).phase, 0)
        self.assertNotEqual(tag.adj().phase, tag.phase)


class StatecheckTests(unittest.TestCase):
    @staticmethod
    def qir(*calls):
        body = "\n".join(f"  call void @__quantum__qis__{c}" for c in calls)
        return (f"define void @main() #0 {{\n{body}\n  ret void\n}}\n"
                'attributes #0 = { "entry_point" "required_num_qubits"="2" }\n')

    Q1 = "%Qubit* inttoptr (i64 1 to %Qubit*)"

    def test_unmeasured_qubit_left_flipped_is_reported(self):
        q1 = self.Q1
        result = statecheck(self.qir("x__body(%Qubit* null)", f"h__body({q1})", f"s__body({q1})", f"s__body({q1})",
                                     f"h__body({q1})", "mresetz__body(%Qubit* null, %Result* null)"))
        self.assertEqual(result["p1"], [1.0, 1.0])
        self.assertEqual(result["measured"], [0])
        self.assertEqual(result["dirty_unmeasured"], [1])

    def test_adjoint_uncomputes(self):
        q1 = self.Q1
        result = statecheck(self.qir(f"h__body({q1})", f"s__adj({q1})", f"s__body({q1})", f"h__body({q1})"))
        self.assertEqual(result["dirty_unmeasured"], [])

    def test_branching_qir_is_rejected(self):
        with self.assertRaisesRegex(ReviewError, "straight-line"):
            statecheck("br i1 %0, label %a, label %b\n\"required_num_qubits\"=\"1\"")

    def test_hexadecimal_rotation_and_premeasurement_state(self):
        qir = self.qir("h__body(%Qubit* null)", "rz__body(double 0x400921FB54442D18, %Qubit* null)",
                       "h__body(%Qubit* null)", "mresetz__body(%Qubit* null, %Result* null)")
        result = statecheck(qir)
        self.assertEqual(result["p1"], [1.0, 0.0])
        self.assertEqual(result["state_point"], "before_terminal_measurements")
        self.assertEqual(result["dirty_unmeasured"], [])
        self.assertEqual(statecheck(qir.replace("0x400921FB54442D18", "3.141592653589793"))["p1"], [1.0, 0.0])

    def test_unused_helper_is_rejected_instead_of_executed(self):
        helper = "define void @unused() {\n call void @__quantum__qis__x__body(%Qubit* null)\n ret void\n}\n"
        with self.assertRaisesRegex(ReviewError, "one defined entry"):
            statecheck(helper + self.qir())

    def test_unsupported_control_flow_and_calls_are_rejected(self):
        instructions = [
            "br label %next\nnext:",
            "switch i64 0, label %next [i64 1, label %next]\nnext:",
            "call void @other()",
            "call void @__quantum__rt__qubit_release(%Qubit* null)",
        ]
        for instruction in instructions:
            with self.subTest(instruction=instruction), self.assertRaises(ReviewError):
                statecheck(self.qir().replace("  ret void", f"  {instruction}\n  ret void"))

    def test_midcircuit_measurements_and_resets_are_rejected(self):
        for calls in (
            ("mresetz__body(%Qubit* null, %Result* null)", "x__body(%Qubit* null)"),
            ("x__body(%Qubit* null)", "reset__body(%Qubit* null)"),
        ):
            with self.subTest(calls=calls), self.assertRaises(ReviewError):
                statecheck(self.qir(*calls))

    def test_dynamic_malformed_or_aliased_operands_are_rejected(self):
        calls = [
            "x__body(%Qubit* %q)",
            "x__body(%Qubit* inttoptr (i64 2 to %Qubit*))",
            "cx__body(%Qubit* null, %Qubit* null)",
            "rz__body(double %angle, %Qubit* null)",
            "rz__body(double 3.141592653589793)",
        ]
        for call in calls:
            with self.subTest(call=call), self.assertRaises(ReviewError):
                statecheck(self.qir(call))


class ExtraRecordTests(unittest.TestCase):
    def test_strings_are_typed_simulator_values(self):
        self.assertEqual(encode("<Range> 2..1"), {"type": "string", "value": "<Range> 2..1"})
        validate_value({"type": "string", "value": "Foo"})
        with self.assertRaises(ReviewError):
            validate_value({"type": "string", "value": 1})


class BuildFreshnessTests(unittest.TestCase):
    def test_refresh_timestamps_skips_git_metadata(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "src").mkdir()
            (root / "src/lib.rs").write_text("")
            (root / ".git").write_text("gitdir: elsewhere")
            os.utime(root / "src/lib.rs", (1, 1))
            os.utime(root / ".git", (1, 1))
            refresh_timestamps(root)
            self.assertGreater((root / "src/lib.rs").stat().st_mtime, 1)
            self.assertEqual((root / ".git").stat().st_mtime, 1)

    def test_native_build_reuse_follows_build_identity(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            builds, scratch, sha = root / "build-store", root / "scratch", "a" * 40
            worktree = builds / "worktrees" / sha
            package = worktree / "source/qdk_package/qdk"
            package.mkdir(parents=True)
            (package / "__init__.py").write_text("")
            config = {"build_dir": str(builds), "work_dir": str(scratch),
                      "repository": str(root), "venv": "/opt/qdk-venv"}

            def cargo(args, *, cwd, env, stdout, stderr):
                self.assertEqual(Path(cwd), worktree)
                self.assertEqual(Path(env["CARGO_TARGET_DIR"]), builds / "cargo-target")
                native = Path(env["CARGO_TARGET_DIR"]) / "release/libqdk.so"
                native.parent.mkdir(parents=True, exist_ok=True)
                native.write_bytes(b"native fixture")
                return subprocess.CompletedProcess(args, 0)

            def git(repo, *args):
                if args == ("rev-parse", "HEAD"):
                    return sha
                self.assertEqual(args, ("status", "--porcelain"))
                return ""

            tools = {"rustc": "rustc 1", "runner": "qir-runner 0.9.0", "packages": [["pytest", "8"]]}
            with patch("harness.builds.git", side_effect=git), patch(
                "harness.builds.subprocess.run", side_effect=cargo
            ) as compile_build, patch("sys.stdout", io.StringIO()):
                build = build_revision(config, sha, "release", tools)
                # Runner and package changes affect results, not the native overlay.
                newer_environment = tools | {"runner": "qir-runner 0.9.7", "packages": [["pytest", "9"]]}
                self.assertEqual(build_revision(config, sha, "release", newer_environment), build)
                self.assertEqual(compile_build.call_count, 1)
                rebuilt = build_revision(config, sha, "release", tools | {"rustc": "rustc 2"})
            self.assertEqual(compile_build.call_count, 2)
            self.assertNotEqual(rebuilt["overlay"], build["overlay"])
            for overlay in (build["overlay"], rebuilt["overlay"]):
                self.assertEqual(Path(overlay).parent, builds / "builds")
                self.assertTrue(Path(overlay).name.startswith(f"{sha}-release-"))
                self.assertTrue((Path(overlay) / "qdk/_native.abi3.so").is_file())
            self.assertTrue((builds / "build.lock").is_file())
            self.assertFalse(scratch.exists())

    def test_offline_cache_failures_are_named(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            builds, sha = root / "build-store", "a" * 40
            (builds / "worktrees" / sha).mkdir(parents=True)
            config = {"build_dir": str(builds), "repository": str(root), "venv": "/opt/qdk-venv"}

            def cargo(args, *, cwd, env, stdout, stderr):
                stdout.write("error: failed to download `indoc v2.0.7`\n\nCaused by:\n"
                             "  attempting to make an HTTP request, but --offline was specified\n")
                return subprocess.CompletedProcess(args, 101)

            with patch("harness.builds.git", side_effect=lambda repo, *args: sha if args[0] == "rev-parse" else ""), \
                    patch("harness.builds.subprocess.run", side_effect=cargo), patch("sys.stdout", io.StringIO()):
                with self.assertRaisesRegex(ReviewError, "missing from the offline Cargo cache"):
                    build_revision(config, sha, "release", {})
            self.assertEqual(list((builds / "builds").glob("*")) if (builds / "builds").exists() else [], [])

    def test_discovery_uses_the_build_lock(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            builds, scratch = root / "build-store", root / "scratch"
            checkout = root / "checkout"
            (checkout / "samples/estimation").mkdir(parents=True)
            (checkout / "samples/Main.qs").write_text("operation Main() : Result { Zero }")
            for slow in ("ShorRE", "EkeraHastadFactoring", "Dynamics"):
                (checkout / f"samples/estimation/{slow}.qs").write_text("operation Main() : Unit {}")
            config = {"build_dir": str(builds), "work_dir": str(scratch), "refs": {"candidate": "a" * 40}}

            def checkout_revision(config, sha):
                self.assertTrue((builds / "build.lock").is_file())
                self.assertFalse((scratch / "build.lock").exists())
                return checkout

            with patch("harness.discovery.checkout_revision", side_effect=checkout_revision):
                found, pending, skipped = discover_samples(config, scratch / "samples.json")
                self.assertEqual((found, pending, skipped), (1, 0, 3))
                recorded = read_json(scratch / "samples.discovery.json")["skipped"]
                self.assertEqual([entry["origin"] for entry in recorded],
                                 ["estimation/Dynamics.qs", "estimation/EkeraHastadFactoring.qs", "estimation/ShorRE.qs"])
                self.assertIn("--include-slow", recorded[0]["reason"])
                self.assertEqual(discover_samples(config, scratch / "all.json", include_slow=True), (4, 0, 0))

    def test_extraction_separates_native_target_from_dump_and_log(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            builds, scratch, sha = root / "build-store", root / "scratch", "a" * 40
            worktree = builds / "extract" / sha
            worktree.mkdir(parents=True)
            config = {"build_dir": str(builds), "work_dir": str(scratch),
                      "repository": str(root), "venv": "/opt/qdk-venv", "limits": {"jobs": 2}}
            record = {"kind": "semantic", "test": "test", "source": "operation Main() : Int { 1 }",
                      "expected": {"type": "int", "value": 1}}
            outcome = {"status": 0, "log": "test result: ok\n"}

            def cargo(args, cwd, env, log, timeout):
                self.assertEqual(Path(cwd), worktree)
                self.assertEqual(Path(env["CARGO_TARGET_DIR"]), builds / "extract-target")
                # The review's job limit bounds both the build and the test threads.
                self.assertEqual(args, ["cargo", "test", "--locked", "-j", "2", "-p", "qsc_fir_transforms", "--lib",
                                        "--", "--test-threads=2"])
                # Another extraction must wait while this one has its worktree instrumented.
                with (builds / "extract.lock").open("w") as other, self.assertRaises(BlockingIOError):
                    fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)
                dump = Path(env["REVIEW_DUMP"])
                self.assertEqual(dump.parent, scratch / "extract")
                dump.write_text(json.dumps(record) + "\n")
                Path(log).write_text(outcome["log"])
                return outcome["status"]

            with patch("harness.extraction.git", side_effect=lambda repo, *args: sha if args == (
                "rev-parse", "HEAD"
            ) else ""), patch("harness.extraction.instrument", return_value=["test.rs"]), patch(
                "harness.extraction.run_logged", side_effect=cargo
            ), patch("sys.stdout", io.StringIO()):
                count, _, status, incomplete = extract_tests(config, sha, "qsc_fir_transforms", scratch / "cases.json")
                self.assertEqual((count, status, incomplete), (1, 0, None))
                self.assertTrue((scratch / "extract" / f"{sha[:12]}-qsc_fir_transforms.log").is_file())
                # A test binary that dies takes the tests that had not run with it; say so.
                outcome.update(status=101, log="thread 'deep' has overflowed its stack\n"
                                               "(signal: 6, SIGABRT: process abort signal)\n")
                _, _, status, incomplete = extract_tests(config, sha, "qsc_fir_transforms", scratch / "cases.json")
                self.assertEqual((status, incomplete), (101, "the test binary was killed (SIGABRT)"))
                self.assertEqual(read_json(scratch / "cases.extraction.json")["incomplete"], incomplete)

    def test_logged_commands_are_stopped_with_their_process_group(self):
        self.assertEqual(incomplete_reason("timeout", ""), "cargo test timed out")
        self.assertIsNone(incomplete_reason(101, "test a::b ... FAILED\ntest result: FAILED. 1 failed\n"))
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            # The command leaves a child behind; both must be gone after the timeout.
            code = ("import subprocess, sys, time\n"
                    "child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'])\n"
                    "print(child.pid, flush=True)\ntime.sleep(60)\n")
            status = run_logged([sys.executable, "-c", code], root, dict(os.environ), root / "log", timeout=1)
            self.assertEqual(status, "timeout")
            pid = int((root / "log").read_text().split()[0])
            for _ in range(50):
                try:
                    os.kill(pid, 0)
                except ProcessLookupError:
                    break
                threading.Event().wait(0.1)
            else:
                self.fail("the timed-out command's child process is still running")
            self.assertEqual(run_logged([sys.executable, "-c", "raise SystemExit(3)"], root, dict(os.environ),
                                        root / "log", timeout=30), 3)


class RunOrderingTests(unittest.TestCase):
    def test_excluded_matrix_does_not_build_revisions(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            config = review_config(root)
            config["input"]["exclusions"] = [{"match": "*", "reason": "explicitly excluded"}]
            write_json(root / "cases.json", [CASE])
            with patch("harness.runner.preflight", return_value={}), patch(
                "harness.runner.build_revision", side_effect=AssertionError("excluded cases must not build")
            ) as build:
                run = create_run(config, root / "cases.json", "release")
            build.assert_not_called()
            self.assertEqual(read_json(run / "manifest.json")["builds"], {})
            self.assertEqual((run / "results.jsonl").read_text(), "")

    def test_simulator_only_intermediate_pr_failure_is_reported(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            config = review_config(root)
            config["refs"]["layer1"] = "c" * 40
            write_json(root / "cases.json", [CASE | {"oracle": {"kind": "deterministic", "expected": ONE}}])

            def execute(config, build, case, directory):
                result = good()
                if build["sha"] == config["refs"]["layer1"]:
                    result["simulator"] = {"status": "panic", "message": "layer-only simulator failure"}
                return result

            with patch("harness.runner.preflight", return_value={}), patch(
                "harness.runner.build_revision", side_effect=lambda config, sha, mode, tools: {"sha": sha}
            ), patch("harness.runner.run_case", side_effect=execute), patch("sys.stdout", io.StringIO()):
                run = create_run(config, root / "cases.json", "release")
            hazards = summarize_run(run)["layer_hazards"]["layer1"]
            self.assertEqual(hazards[0]["profile"], "Unrestricted")
            self.assertEqual(hazards[0]["examples"], ["test"])

    def test_results_are_rewritten_in_manifest_order(self):
        import time

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cases = [CASE | {"id": f"c{i}"} for i in range(4)]
            write_json(root / "cases.json", cases)
            config = {"work_dir": str(root / "work"), "refs": {"reference": "r", "candidate": "c"},
                      "input": {}, "profiles": ["Base"], "limits": {"jobs": 4, "shots": 2, "seed": 1},
                      "keep_qir": False}

            def slow_first(config, build, case, directory):
                time.sleep(0.3 if case["id"] == "c0" else 0)
                return good()

            with patch("harness.runner.preflight", return_value={}), patch(
                "harness.runner.build_revision", return_value={"sha": "x", "mode": "release"}
            ), patch("harness.runner.run_case", side_effect=slow_first), patch("sys.stdout", io.StringIO()) as out:
                run = create_run(config, root / "cases.json", "release")
            order = [json.loads(line)["case"] for line in (run / "results.jsonl").read_text().splitlines()]
            self.assertEqual(order, ["c0", "c1", "c2", "c3"])
            self.assertIn("[4/4] c0", out.getvalue())


class RolesAndCacheTests(unittest.TestCase):
    def test_layers_previous_and_cache_defaults(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = Path(directory) / "repo"
            repo.mkdir()
            path = repo / "review.json"
            write_json(path, {"reference": "old", "candidate": "new", "previously_reviewed": "prev",
                              "layers": ["l-one", "l-two"], "report": "out/ian20261023.md"})
            with patch("harness.common.git", return_value=str(repo)), patch(
                "harness.common.resolve_ref", side_effect=lambda repo, ref: ref + "-sha"
            ), patch.dict(os.environ, {}, clear=False):
                os.environ.pop("REVIEW_KIT_CACHE", None)
                config = load_config(path)
            self.assertEqual(config["refs"]["layer1"], "l-one-sha")
            self.assertEqual(config["layers"][1], {"role": "layer2", "ref": "l-two", "sha": "l-two-sha"})
            self.assertEqual(ordered_roles(config["refs"]),
                             ["previously_reviewed", "reference", "layer1", "layer2", "candidate"])
            self.assertEqual(select_roles(config, []), ["reference", "candidate"])
            self.assertEqual(select_roles(config, ["layer2"]), ["reference", "layer2", "candidate"])
            with self.assertRaisesRegex(ReviewError, "no layer9"):
                select_roles(config, ["layer9"])
            self.assertEqual(config["name"], "ian20261023")
            self.assertEqual(config["cache_dir"], "/work/cache/compiler-review-kit")
            self.assertEqual(config["cache_budget_mb"], 50)


def result(status="ok", seconds=0.5, digest="q", values=None, message=""):
    compiled = {"status": status, "seconds": seconds, "message": message}
    if status == "ok":
        compiled["qir_digest"] = digest
    record = {"compile": compiled}
    if status == "ok":
        record["runner"] = {"status": "ok", "values": values or [ONE, ONE]}
    return {"sha": "x", "simulator": {"status": "ok", "values": [ONE, ONE]}, "profiles": {"Adaptive": record}}


class NewSummaryTests(unittest.TestCase):
    def test_silent_lost_layers_outliers_identity_and_pipeline_gaps(self):
        candidate = "b" * 40
        rows = [
            {"case": "silent", "results": {"reference": result("panic", message="boom 7"),
                                           "candidate": result(values=[ZERO, ZERO])},
             "comparison": [{"profile": "Adaptive", "reference": "panic", "candidate": "wrong_result",
                             "verdict": "pre_existing_or_changed_failure"}],
             "previous": [{"profile": "Adaptive", "reference": "validated", "candidate": "wrong_result",
                           "verdict": "regression_candidate"}],
             "layers": {"layer1": {"Adaptive": "validated"}}},
            {"case": "hazard", "results": {"reference": result(seconds=0.5, digest="a"),
                                           "candidate": result(seconds=2.0, digest="a")},
             "comparison": [{"profile": "Adaptive", "reference": "validated", "candidate": "validated",
                             "verdict": "validated_unchanged"}],
             "layers": {"layer1": {"Adaptive": "wrong_result"}}},
            {"case": "gap", "results": {"reference": result("panic"), "candidate": result("panic", message="x")},
             "comparison": [{"profile": "Adaptive", "reference": "panic", "candidate": "panic",
                             "verdict": "pre_existing_or_changed_failure"}]},
        ]
        with tempfile.TemporaryDirectory() as directory:
            run = write_run(directory, rows, refs={"reference": "a" * 40, "candidate": candidate})
            cases = read_json(Path(run) / "cases.json")
            cases[2]["origin"] = f"{candidate[:12]} qsc_fir_transforms test mod::my_test (extracted)"
            write_json(Path(run) / "cases.json", cases)
            summary = summarize_run(run)
        self.assertEqual([item["case"] for item in summary["silenced"]], ["silent"])
        self.assertEqual(summary["silenced"][0]["signature"], "boom N")
        self.assertEqual([item["case"] for item in summary["lost_fixes"]], ["silent"])
        self.assertEqual(summary["layer_hazards"]["layer1"][0]["examples"], ["hazard"])
        self.assertEqual(summary["compile_outliers"][0]["case"], "hazard")
        self.assertEqual(summary["compile_outliers"][0]["ratio"], 4.0)
        self.assertEqual(summary["qir_identity"], {"identical": 1})  # only "hazard" compiled at both endpoints
        self.assertEqual(summary["pipeline_gaps"][0]["test"], "mod::my_test")

    def test_hierarchy_groups_count_each_program_once(self):
        statuses = {"Base": ("validated", "validated"), "Adaptive_RI": ("validated", "validated"),
                    "Adaptive_RIF": ("validated", "validated"), "Adaptive": ("rejected", "rejected")}
        with tempfile.TemporaryDirectory() as directory:
            run = write_run(directory, [comparison_row("one", statuses, "Qdk.Qsc.X")])
            groups = summarize_run(run)["hierarchy"]["candidate_groups"]
        self.assertEqual(len(groups), 1)
        self.assertEqual((groups[0]["lower"], groups[0]["count"]), ("Adaptive_RIF", 1))

    def test_compare_marks_silent_worsening(self):
        with tempfile.TemporaryDirectory() as directory:
            old = write_run(Path(directory) / "a", [comparison_row("c", {"Base": ("panic", "panic")})])
            row = comparison_row("c", {"Base": ("panic", "panic")})
            row["comparison"][0]["candidate"] = "wrong_result"
            new = write_run(Path(directory) / "b", [row])
            self.assertEqual(compare_runs(old, new)["changes"][0]["direction"], "worse (silent)")


class TableTests(unittest.TestCase):
    def test_values_and_cells(self):
        value = {"type": "tuple", "items": [ONE, {"type": "array", "items": [ZERO]}, {"type": "bool", "value": True},
                                            {"type": "double", "value": (0.5).hex()}]}
        self.assertEqual(format_value(value), "(1, [0], true, 0.5)")
        record = {"compile": {"status": "ok"}, "runner": {"status": "ok", "values": [ZERO, ONE]}}
        self.assertEqual(table_cell(record, ONE), "**0x1/1x1**")
        panic = {"compile": {"status": "panic", "message": "first line\nsecond"}}
        self.assertEqual(table_cell(panic, ONE), "PANIC: first line")
        rejected = {"compile": {"status": "diagnostic", "message": "Qdk.Qsc.CapabilitiesCk.UseOfDynamicQubit\n x"}}
        self.assertEqual(table_cell(rejected, ONE), "DIAGNOSTIC: Qdk.Qsc.CapabilitiesCk.UseOfDynamicQubit")

    def test_run_table_orders_roles_and_filters(self):
        rows = [{"case": "same", "results": {"candidate": result(), "reference": result()}, "comparison": []},
                {"case": "differs", "results": {"candidate": result(values=[ZERO]), "reference": result()},
                 "comparison": []}]
        with tempfile.TemporaryDirectory() as directory:
            cases = [CASE | {"id": row["case"], "oracle": {"kind": "deterministic", "expected": ONE}} for row in rows]
            run = write_run(directory, rows, cases=cases)
            lines = run_table(run, profiles=["Adaptive"], only_diff=True)
        self.assertEqual(lines[0], "## differs  expected=1")
        self.assertTrue(lines[1].lstrip().startswith("reference"))
        self.assertIn("Adaptive=**0**", lines[2])


class TimingTests(unittest.TestCase):
    def test_medians_ratios_and_failures(self):
        def sweep(compile_seconds, status="ok"):
            row = {"status": status, "context": 0.1, "load": 0.2, "compile": compile_seconds}
            return {"results": {"c": {"Adaptive": row}, "d": {"Adaptive": {"status": "panic", "message": "m"}}}}
        sweeps = {"ref": [sweep(1.0), sweep(3.0), sweep(2.0)], "cand": [sweep(4.0), sweep(4.0), sweep(5.0)]}
        rows = aggregate(sweeps, ["ref", "cand"])
        by_case = {row["case"]: row for row in rows}
        self.assertEqual(by_case["c"]["revisions"]["ref"]["compile"], 2.0)
        self.assertEqual(by_case["d"]["revisions"]["cand"]["status"], "panic")
        self.assertEqual(len(by_case["d"]["revisions"]["cand"]["samples"]), 3)
        self.assertEqual(by_case["c"]["revisions"]["ref"]["spread"]["compile"],
                         {"min": 1.0, "max": 3.0, "stdev": 1.0})
        self.assertEqual(ratios(rows, "ref", "cand"), [
            {"case": "c", "profile": "Adaptive", "baseline": 2.0, "value": 4.0, "ratio": 2.5, "pairs": 3}])

    def test_tiny_measurements_are_not_rounded_to_zero(self):
        def sweep(value):
            return {"results": {"c": {"Base": {"status": "ok", "context": value, "load": value, "compile": value}}}}
        rows = aggregate({"ref": [sweep(1e-8)], "candidate": [sweep(3e-8)]}, ["ref", "candidate"])
        self.assertEqual(rows[0]["revisions"]["ref"]["compile"], 1e-8)
        self.assertIsNone(rows[0]["revisions"]["ref"]["spread"]["compile"]["stdev"])
        self.assertAlmostEqual(ratios(rows, "ref", "candidate")[0]["ratio"], 3.0)

    def test_partial_samples_survive_a_later_worker_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            config = review_config(root)
            write_json(root / "cases.json", [CASE])
            build = {"sha": "a" * 40, "overlay": str(root / "overlay"), "worktree": str(root)}
            row = {"status": "ok", "context": 0.1, "load": 0.2, "compile": 0.3}
            first = {"status": "ok", "seconds": 1.0, "stderr": "", "stdout": "\n".join([
                json.dumps({"case": "test", "profile": "Base", "row": row}), json.dumps({"status": "ok", "qdk": "q"}),
            ])}
            stopped = {"status": "interrupted", "seconds": 1.0, "stdout": "", "stderr": "", "message": "stopped"}
            with patch("harness.timing.preflight", return_value={}), patch(
                "harness.timing.prepare_builds", return_value={"a" * 40: build}
            ), patch("harness.timing.supervise", side_effect=[first, stopped]), patch("sys.stdout", io.StringIO()):
                with self.assertRaisesRegex(ReviewError, "Timing worker failed: interrupted"):
                    run_timing(config, root / "cases.json", [("reference", "a" * 40)], ["Base"], 2, "release")
            saved = read_json(next((root / "work/timing").iterdir()) / "timing.json")
            self.assertEqual(saved["status"], "failed")
            self.assertEqual(saved["rows"][0]["revisions"]["reference"]["samples"][0]["compile"], 0.3)
            self.assertEqual([worker["status"] for worker in saved["workers"]], ["ok", "interrupted"])
            with patch("sys.stdout", io.StringIO()) as output:
                print_timing(saved)
            self.assertIn("no performance ratios", output.getvalue())

    def test_a_case_that_kills_its_worker_does_not_end_the_timing_run(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "qdk").mkdir()
            (root / "qdk/__init__.py").write_text(
                "import os, signal\n"
                "class TargetProfile:\n    Base = 'Base'\n"
                "class Context:\n"
                "    def __init__(self, **options): pass\n"
                "    def set_classical_seed(self, seed): pass\n"
                "    set_quantum_seed = set_classical_seed\n"
                "    def eval(self, source): self.source = source\n"
                "    def compile(self, entry, *args):\n"
                "        if 'Boom' in self.source: os.kill(os.getpid(), signal.SIGSEGV)\n"
            )
            native = root / "qdk/_native.py"
            native.write_text("")
            build = {"sha": "a" * 40, "overlay": str(root), "native_path": str(native),
                     "native_digest": file_digest(native)}
            config = review_config(root) | {"venv": str(Path(sys.executable).parent.parent)}
            cases = [CASE | {"id": name, "source": f"operation {name}() : Unit {{}}"} for name in ("A", "Boom", "C")]
            write_json(root / "cases.json", cases)
            with patch("harness.timing.preflight", return_value={}), patch(
                "harness.timing.prepare_builds", return_value={"a" * 40: build}
            ), patch("sys.stdout", io.StringIO()) as progress:
                _, summary = run_timing(config, root / "cases.json", [("reference", "a" * 40)], ["Base"], 2, "release")
            self.assertEqual(summary["status"], "complete")
            by_case = {row["case"]: row["revisions"]["reference"] for row in summary["rows"]}
            self.assertEqual((by_case["Boom"]["status"], [sample["status"] for sample in by_case["Boom"]["samples"]]),
                             ("crash", ["crash", "skipped"]))
            self.assertIn("killed by SIGSEGV", by_case["Boom"]["message"])
            self.assertEqual([len(by_case[name]["samples"]) for name in ("A", "C")], [2, 2])
            self.assertIn("compile", by_case["C"])
            # Two workers in the first repeat (before and after the crash), one in the second.
            self.assertEqual([(w["repeat"], w["status"], w["completed"]) for w in summary["workers"]],
                             [(0, "crash", 1), (0, "ok", 1), (1, "ok", 2)])
            self.assertIn("1 killed their worker", progress.getvalue())
            with patch("sys.stdout", io.StringIO()) as output:
                print_timing(summary)
            self.assertIn("Boom [Base] reference: crash: process killed by SIGSEGV", output.getvalue())

    def test_timing_worker_caps_memory_and_verifies_the_overlay(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "qdk").mkdir()
            (root / "qdk/__init__.py").write_text(
                "import os, resource\n"
                "open(os.environ['LIMIT_FILE'], 'w').write(str(resource.getrlimit(resource.RLIMIT_AS)[0]))\n"
            )
            native = root / "qdk/_native.py"
            native.write_text("")
            build = {"overlay": str(root), "native_path": str(native), "native_digest": file_digest(native)}
            env = dict(os.environ, PYTHONPATH=str(root), LIMIT_FILE=str(root / "limit"))
            worker_command = [sys.executable, str(KIT / "harness/timing_worker.py")]
            payload = {"cases": [], "pairs": [], "build": build, "memory_mb": 4096}
            result = isolated(worker_command, payload=payload, env=env, cwd=directory, timeout=30)
            self.assertEqual(result["status"], "ok")
            self.assertEqual(int((root / "limit").read_text()), 4096 * 1024 * 1024)
            stale = payload | {"build": build | {"native_digest": "other"}}
            result = isolated(worker_command, payload=stale, env=env, cwd=directory, timeout=30)
            self.assertEqual(result["status"], "infrastructure_error")
            self.assertIn("digest differs", result["stderr"])


class VariantTests(unittest.TestCase):
    def test_variants_share_case_stages_and_profile_selection(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            path = root / "variants.py"
            path.write_text("PROFILES = ['Adaptive']\nVARIANTS = [{'name': 'v', 'entry': 'Main()'}]\n")
            config = review_config(root)
            config["profiles"] = ["Adaptive_RI"]
            config["input"]["profiles"] = ["Adaptive_RI"]
            scenarios = [(None, ["Adaptive_RI"]), (["Base"], ["Base"])]
            for requested, expected in scenarios:
                calls = []

                def execute(config, build, case, directory):
                    calls.append(case["profiles"])
                    return {"simulator": good()["simulator"],
                            "profiles": {p: good()["profiles"]["Base"] for p in case["profiles"]}}

                with self.subTest(requested=requested), patch("harness.runner.preflight", return_value={}), patch(
                    "harness.runner.build_revision", return_value={}
                ), patch("harness.runner.run_case", side_effect=execute), patch("sys.stdout", io.StringIO()):
                    directory, columns = run_variants(config, path, [("candidate", "a" * 40)], requested, "release")
                self.assertEqual(calls, [expected])
                self.assertEqual(list(columns[0]["variants"][0]["result"]["profiles"]), expected)
                self.assertTrue((directory / "results.jsonl").is_file())
                frozen = read_run_cases(directory)[0]
                self.assertTrue(Path(frozen["adapter"]).is_file())
                self.assertFalse(Path(read_json(directory / "manifest.json")["cases_path"]).exists())

    def test_matrix_marks_wrong_and_differences(self):
        def column(label, value):
            return {"label": label, "sha": label * 8, "panics": [], "variants": [
                {"name": "v", "expected": "1", "result": {
                    "simulator": {"status": "ok", "values": [ONE]},
                    "profiles": {"Adaptive": {"compile": {"status": "ok"},
                                             "runner": {"status": "ok", "values": [ONE if value == "1" else ZERO]}}},
                }}]}
        lines = variant_lines([column("a", "1"), column("b", "0")])
        self.assertIn("Adaptive=1", lines[1])
        self.assertIn("Adaptive=**0**", lines[2])
        self.assertIn("differs between revisions: 1 (v)", lines[-1])

    def test_simulator_only_changes_are_not_filtered_out(self):
        reference, candidate = good(), good()
        candidate["simulator"] = {"status": "panic", "message": "simulator failed"}
        columns = [{"label": label, "sha": label * 8, "panics": [], "variants": [
            {"name": "v", "expected": "1", "result": result},
        ]} for label, result in (("a", reference), ("b", candidate))]
        self.assertIn("differs between revisions: 1 (v)", variant_lines(columns)[-1])
        with tempfile.TemporaryDirectory() as directory:
            row = {"case": "test", "results": {"reference": reference, "candidate": candidate}, "comparison": []}
            run = write_run(directory, [row])
            self.assertTrue(run_table(run, only_diff=True))

    def test_expectations_must_be_written_as_printed(self):
        self.assertEqual(canonical_printed("[1,0]", "v"), "[1, 0]")
        self.assertEqual(canonical_printed(" ( 5 , true, [ ], 1.50, () ) ", "v"), "(5, true, [], 1.5, ())")
        for wrong in ("One", "[One, Zero]", "True", "(1, 2", "1 2", "", 1):
            with self.subTest(wrong=wrong), self.assertRaisesRegex(ReviewError, "results as 0 or 1"):
                canonical_printed(wrong, "variant v")
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "v.py"
            path.write_text("VARIANTS = [{'name': 'a', 'entry': 'Main()', 'expected': 'One'}]\n")
            with self.assertRaisesRegex(ReviewError, "variant a: expected value 'One' contains 'One'"):
                load_variants(path)
            path.write_text("VARIANTS = [{'name': 'a', 'entry': 'Main()', 'expected': '[1,0]'}]\n")
            self.assertEqual(load_variants(path)[1][0]["expected"], "[1, 0]")
            issues = Path(directory) / "issues.py"
            _, examples = load_definitions(KIT / "examples" / "issues.py")
            issues.write_text(f"ISSUES = {[dict(examples[0], expected='One')]!r}\n")
            with self.assertRaisesRegex(ReviewError, "issue loop_result_slot: expected value 'One'"):
                load_definitions(issues)

    def test_openqasm_variants_become_stand_alone_cases(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            path = root / "variants.py"
            path.write_text("VARIANTS = [{'name': 'q', 'openqasm': 'OPENQASM 3.0;', 'expected': '[1, 0]'}]\n")
            seen = []

            def execute(config, build, case, directory):
                seen.append(case)
                return good()

            with patch("harness.runner.preflight", return_value={}), patch(
                "harness.runner.build_revision", return_value={}
            ), patch("harness.runner.run_case", side_effect=execute), patch("sys.stdout", io.StringIO()):
                run_variants(review_config(root), path, [("candidate", "a" * 40)], None, "release")
            self.assertEqual((seen[0]["openqasm"], "adapter" in seen[0], "source" in seen[0]),
                             ("OPENQASM 3.0;", False, False))
            path.write_text("VARIANTS = [{'name': 'q', 'openqasm': 'x', 'body': 'y'}]\n")
            with self.assertRaisesRegex(ReviewError, "stand-alone program"):
                load_variants(path)

    def test_variant_files_need_unique_names(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "v.py"
            path.write_text("VARIANTS = [{'name': 'a'}, {'name': 'a'}]\n")
            with self.assertRaisesRegex(ReviewError, "unique"):
                load_variants(path)
            self.assertEqual(len(load_variants(KIT / "examples" / "variants.py")[1]), 4)


class IssueDraftTests(unittest.TestCase):
    def test_repro_profiles_follow_defaults_and_explicit_selection(self):
        _, issues = load_definitions(KIT / "examples" / "issues.py")
        for profiles, expected in ((None, ["Base", "Adaptive_RIF", "Adaptive"]),
                                   (["Adaptive_RI"], ["Adaptive_RI"])):
            with self.subTest(profiles=profiles):
                tree = ast.parse(render(issues[0], profiles))
                value = next(node.value for node in tree.body if isinstance(node, ast.Assign)
                             and any(isinstance(target, ast.Name) and target.id == "PROFILES"
                                     for target in node.targets))
                self.assertEqual(ast.literal_eval(value), expected)

    def test_render_and_markdown_from_executions(self):
        _, issues = load_definitions(KIT / "examples" / "issues.py")
        issue = issues[0]
        script = render(issue)
        self.assertIn("Exits 0 when the bug no longer reproduces.", script)
        self.assertIn("Reproduces (exit 1) when Adaptive return something other than 1.", script)
        self.assertLess(len(script.splitlines()), 160)
        self.assertNotIn("review-stage", script)
        self.assertNotRegex(script, r"__[A-Z_]+__")
        results = {
            "main": {"exit": 0, "sha": "a" * 40, "rows": {"simulator": ["1"], "Adaptive": ["0"]},
                     "panics": [], "reproduction": "reproduces"},
            "cand": {"exit": 0, "sha": "b" * 40, "rows": {"simulator": ["1"], "Adaptive": ["panics: oops: detail"]},
                     "reproduction": "reproduces",
                     "panics": [{"path": "source/compiler/qsc_x/src/a.rs", "line": 3, "function": "f"}]},
        }
        issue = dict(issue, kind="Panic at {panic:cand}.")
        text = issue_markdown(issue, ["main", "cand"], {"main": "`main`", "cand": "PR"}, results, script)
        self.assertIn("| Adaptive | **`0`** | **panics: `oops`** |", text)
        self.assertIn("[`qsc_x/src/a.rs:3`](https://github.com/microsoft/qdk/blob/" + "b" * 40, text)
        self.assertIn("cand: panics: oops: detail", text)

    def test_definitions_are_validated(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "issues.py"
            path.write_text("ISSUES = [{'slug': 'x'}]\n")
            with self.assertRaisesRegex(ReviewError, "lacks"):
                load_definitions(path)

    def test_slugs_columns_and_openqasm_issues(self):
        _, examples = load_definitions(KIT / "examples" / "issues.py")
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "issues.py"
            hyphenated = dict(examples[0], slug="loop-result-slot")
            path.write_text(f"ISSUES = {[hyphenated]!r}\nCOLUMNS = {{'reference': '`main`'}}\n")
            self.assertEqual(load_definitions(path)[1][0]["slug"], "loop-result-slot")
            for columns in ("['main', 'PR']", "{'reference': 1}"):
                path.write_text(f"ISSUES = {[hyphenated]!r}\nCOLUMNS = {columns}\n")
                with self.subTest(columns=columns), self.assertRaisesRegex(ReviewError, "COLUMNS must map"):
                    load_definitions(path)
            path.write_text(f"ISSUES = {[dict(hyphenated, slug='Bad Slug')]!r}\n")
            with self.assertRaisesRegex(ReviewError, "Invalid slug"):
                load_definitions(path)
            qasm = {key: value for key, value in hyphenated.items() if key != "source"} | {
                "openqasm": "OPENQASM 3.0;\nqubit q;\n"}
            path.write_text(f"ISSUES = {[qasm]!r}\n")
            issue = load_definitions(path)[1][0]
            script = render(issue)
            self.assertIn('OPENQASM = """OPENQASM 3.0;\nqubit q;\n"""', script)
            self.assertIn('return "qasm_import.Program()", ()', script)
            results = {"candidate": {"exit": 1, "sha": "a" * 40, "panics": [], "reproduction": "reproduces",
                                     "rows": {"simulator": ["1"], "Adaptive": ["0"]}}}
            text = report_markdown(issue, ["candidate"], {"candidate": "PR"}, results, script)
            self.assertIn("```qasm\nOPENQASM 3.0;\nqubit q;\n```", text)
            self.assertNotIn("```qsharp", text)
            path.write_text(f"ISSUES = {[dict(qasm, source='operation Main() : Unit {{}}')]!r}\n")
            with self.assertRaisesRegex(ReviewError, "stand-alone program"):
                load_definitions(path)

    def test_rendered_repro_exits_zero_only_when_not_reproduced(self):
        _, issues = load_definitions(KIT / "examples" / "issues.py")
        scenarios = [("1", ["Adaptive"], 0, "NOT REPRODUCED"), ("0", ["Adaptive"], 1, "REPRODUCED:"),
                     ("1", ["Adaptive_RI"], 2, "INCONCLUSIVE:"), ("incomplete: timeout", ["Adaptive"], 2, "INCONCLUSIVE:"),
                     ("crashes: compiler process killed by SIGSEGV", ["Adaptive"], 1, "REPRODUCED:")]
        qdk = ModuleType("qdk")
        qdk.Context = qdk.TargetProfile = None
        for value, affected, expected_exit, verdict in scenarios:
            with self.subTest(value=value), patch.dict(sys.modules, {"qdk": qdk}), patch(
                "sys.stdout", io.StringIO()
            ) as output:
                namespace = {"__name__": "review_repro"}
                exec(compile(render(dict(issues[0], affected=affected)), "<repro>", "exec"), namespace)
                namespace["row"] = lambda profile, form, directory: [value]
                self.assertEqual(namespace["main"](), expected_exit)
                self.assertTrue(output.getvalue().splitlines()[-1].startswith(verdict))

    def test_rendered_repro_survives_a_compiler_crash(self):
        _, issues = load_definitions(KIT / "examples" / "issues.py")
        with tempfile.TemporaryDirectory() as directory:
            ran = run_repro(Path(directory), render(dict(issues[0], expected="(1, [true, 1.5])")))
            rows = json.loads(next(line for line in ran.stdout.splitlines() if line.startswith("JSON: "))[6:])
            self.assertEqual(rows["simulator"], ["(1, [true, 1.5])"])
            self.assertEqual(rows["Base"], ["does not compile: Qdk.Qsc.Test.Rejected (https://aka.ms/x)"])
            self.assertEqual(rows["Adaptive"], ["crashes: compiler process killed by SIGSEGV"])
            self.assertEqual(ran.stdout.splitlines()[-1], "REPRODUCED: Adaptive differ from (1, [true, 1.5])")
            self.assertEqual(ran.returncode, 1)

    def test_rendered_repro_reads_runner_records_and_optional_inputs(self):
        _, issues = load_definitions(KIT / "examples" / "issues.py")
        issue = dict(issues[0], project={"src/Lib.qs": "namespace Lib {}"})
        script = render(issue, limits={"memory_mb": 2048, "compile_seconds": 7})
        qdk = ModuleType("qdk")
        qdk.Context = qdk.TargetProfile = None
        namespace = {"__name__": "review_repro"}
        with patch.dict(sys.modules, {"qdk": qdk}):
            exec(compile(script, "<repro>", "exec"), namespace)
        self.assertEqual(namespace["FILES"], {"project/qsharp.json": "{}", "project/src/Lib.qs": "namespace Lib {}"})
        self.assertEqual((namespace["PROJECT_ROOT"], namespace["TIMEOUT"]), ("project", 7))
        self.assertIn("resource.setrlimit(resource.RLIMIT_AS, (2048 << 20, 2048 << 20))", script)
        self.assertNotIn("resource", render(issues[0]))
        self.assertNotIn("PROJECT_ROOT", render(issues[0]))
        output = frame("OUTPUT\tTUPLE\t2\t0_t", "OUTPUT\tRESULT\t1\t1_r", "OUTPUT\tARRAY\t2\t2_a",
                       "OUTPUT\tBOOL\ttrue\t3_b", "OUTPUT\tDOUBLE\t1.5\t4_d") + frame("OUTPUT\tTUPLE\t0\t0_t")
        self.assertEqual(namespace["runner_shots"](output), ["(1, [true, 1.5])", "()"])
        with self.assertRaisesRegex(ReviewError, "redefines names used by the script: main"):
            render(dict(issues[0], build="def main(ctx):\n    return 'Main()', ()\n\nFORMS = [('', main)]"))

    def test_layouts_shapes_and_one_file_per_issue(self):
        _, issues = load_definitions(KIT / "examples" / "issues.py")
        issue = issues[0]
        columns = {"reference": "main", "candidate": "PR"}
        results = {label: {"exit": code, "sha": "a" * 40, "panics": [], "reproduction": status,
                           "rows": {"simulator": ["1"], "Adaptive": [value]}}
                   for label, code, status, value in (("reference", 1, "reproduces", "0"),
                                                      ("candidate", 0, "not reproduced", "1"))}
        labels = list(results)
        text = report_markdown(issue, labels, columns, results, "pass", shots=8)
        self.assertTrue(text.startswith(f"# {issue['title']}\n\n> **Unverified draft:** the repro does not reproduce"))
        for field in ("Expected / observed", "Affected profiles/builds", "Introduced by", "Related issues",
                      "Client impact", "Cause/confidence"):
            self.assertIn(f"**{field}:**", text)
        self.assertIn("8 shots each.", text)
        self.assertNotIn("## Reproduce", text)
        fixed = dict(issue, shape="fixed", fixed_by="PR")
        self.assertIsNone(shape_mismatch(fixed, labels, results))
        self.assertIn("**Fixed by:** PR", report_markdown(fixed, labels, columns, results, "pass"))
        self.assertIn("must not reproduce", shape_mismatch(dict(issue, shape="not_reproduced"), labels, results))
        marker = "Exits 0 when the bug no longer reproduces"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            definitions = root / "issues.py"
            base = {key: issue[key] for key in ("title", "kind", "affects", "found_in", "related", "description",
                                                "correct")}
            performance = dict(base, slug="slow", shape="performance", regression="yes", cause="quadratic",
                               script=f'"""{marker}."""\nprint("N=800: 9.1s")\nprint("REPRODUCED")  # or NOT REPRODUCED\n')
            definitions.write_text(f"HEADER = '# Drafts'\nISSUES = {[issue, performance]!r}\n")

            def execute(config, script, targets, mode, output, timeout, builds=None):
                log = output / f"{script.stem}.log"
                log.write_text('JSON: {"simulator": ["1"], "Adaptive": ["0"]}\n')
                return [{"label": label, "sha": sha, "exit": 1, "panics": [], "log": str(log),
                         "reproduction": "reproduces", "stdout_tail": "N=800: 9.1s\nREPRODUCED\n"}
                        for label, sha in targets]

            config = review_config(root)
            with patch("harness.issue_drafts.exec_script", side_effect=execute), patch(
                "harness.issue_drafts.preflight", return_value={}
            ), patch("harness.execution.build_revision", return_value={
                "native_digest": "n", "package_digest": "p", "identity": {},
            }):
                output, status, warnings = draft_issues(config, definitions, root / "drafts")
                combined, _, _ = draft_issues(config, definitions, root / "all.md", layout="template")
            self.assertEqual((sorted(path.name for path in output.iterdir()), warnings),
                             (["index.md", "loop_result_slot.md", "slow.md"], []))
            self.assertIn("| [slow.md](slow.md) |", (output / "index.md").read_text())
            slow = (output / "slow.md").read_text()
            self.assertIn("== candidate (bbbbbbbb): reproduces\nN=800: 9.1s\nREPRODUCED", slow)
            self.assertIn(marker, slow)
            self.assertIn("2 shots each.", (output / "loop_result_slot.md").read_text())
            self.assertIn("## Outputs", combined.read_text())
            definitions.write_text(f"ISSUES = {[dict(performance, script='print(1)')]!r}\n")
            with self.assertRaisesRegex(ReviewError, "custom script must print"):
                load_definitions(definitions)
            definitions.write_text(f"ISSUES = {[dict(issue, shape='fixed')]!r}\n")
            with self.assertRaisesRegex(ReviewError, "lacks fixed_by"):
                load_definitions(definitions)

    def test_draft_status_uses_verdict_instead_of_exit_code(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            log = root / "repro.log"
            log.write_text('JSON: {"Adaptive": ["0"]}\n')
            rows = [
                {"label": label, "sha": "a" * 40, "exit": exit_code, "panics": [],
                 "log": str(log), "reproduction": status}
                for label, exit_code, status in (
                    ("legacy", 0, "reproduces"), ("current", 1, "reproduces"),
                    ("error", 1, "exit 1"), ("absent", 0, "not reproduced"),
                )
            ]
            config = {"work_dir": str(root / "work"), "input": {},
                      "limits": DEFAULT_LIMITS,
                      "profiles": ["Base", "Adaptive_RIF", "Adaptive"],
                      "refs": {row["label"]: row["sha"] for row in rows}}
            with patch("harness.issue_drafts.exec_script", return_value=rows), patch(
                "harness.issue_drafts.preflight", return_value={}
            ), patch("harness.execution.build_revision", return_value={
                "native_digest": "n", "package_digest": "p", "identity": {},
            }):
                _, status, _ = draft_issues(config, KIT / "examples" / "issues.py", root / "issues.md",
                                            revisions=list(config["refs"]))
            self.assertEqual(status["loop_result_slot"],
                             {row["label"]: row["reproduction"] for row in rows})

    def test_cache_reuse_requires_the_same_targets_mode_and_build(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            config = review_config(root)
            tools = {"runner": "first"}

            def execute(config, script, targets, mode, output, timeout, builds=None):
                rows = []
                for label, sha in targets:
                    log = output / f"{label}.log"
                    log.write_text('JSON: {"simulator": ["1"], "Base": ["0"]}\n')
                    rows.append({"label": label, "sha": sha, "exit": 1, "panics": [],
                                 "log": str(log), "reproduction": "reproduces"})
                return rows

            def build(config, sha, mode, current_tools):
                return {"native_digest": sha + mode, "package_digest": "p", "identity": {}}

            with patch("harness.issue_drafts.preflight", side_effect=lambda config: dict(tools)), patch(
                "harness.execution.build_revision", side_effect=build
            ), patch("harness.issue_drafts.exec_script", side_effect=execute) as run:
                args = (config, KIT / "examples/issues.py", root / "issues.md")
                draft_issues(*args)
                draft_issues(*args, cached=True)
                self.assertEqual(run.call_count, 1)
                config["refs"]["candidate"] = "c" * 40
                draft_issues(*args, cached=True)
                self.assertEqual(run.call_count, 2)
                draft_issues(*args, cached=True, mode="debug")
                self.assertEqual(run.call_count, 3)
                tools["runner"] = "second"
                draft_issues(*args, cached=True, mode="debug")
                self.assertEqual(run.call_count, 4)
            self.assertIn("candidate (`cccccccc`)", (root / "issues.md").read_text())


class FrozenInputTests(unittest.TestCase):
    def test_distinct_identical_packages_are_not_aliased(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in ("one", "two"):
                write_project({"src/Type.qs": "namespace Types { newtype T = Int; }"}, root / name)
            write_project({"qsharp.json": json.dumps({"dependencies": {
                "A": {"path": "../one"}, "B": {"path": "../two"},
            }})}, root / "project")
            original = CASE | {"project_root": str(root / "project")}
            bundle_cases([original], root, root / "bundle")
            copied = read_case_manifest(root / "bundle/cases.json")[0]
            self.assertEqual(case_identity(original), case_identity(copied))
            project = Path(copied["project_root"])
            dependencies = read_json(project / "qsharp.json")["dependencies"]
            self.assertNotEqual(dependencies["A"]["path"], dependencies["B"]["path"])

    def test_export_and_cache_replay_without_originals_or_run_directory(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            original = root / "original"
            original.mkdir()
            shutil.copytree(KIT / "examples/project", original / "project")
            shutil.copytree(KIT / "examples/dependency", original / "dependency")
            (original / "program.qs").write_text("operation Main() : Result { One }")
            (original / "adapter.py").write_text("def prepare(ctx):\n    return 'Main()', ()\n")
            cases = [{"id": name, "source_file": "program.qs", "adapter": "adapter.py",
                      "project_root": "project", "oracle": {"kind": "deterministic", "expected": ONE}}
                     for name in ("first", "second")]
            write_json(original / "cases.json", cases)
            config = review_config(root)

            def execute(config, build, case, directory):
                return good(ONE if build["sha"] == config["refs"]["reference"] else ZERO)

            with patch("harness.runner.preflight", return_value={}), patch(
                "harness.runner.build_revision", side_effect=lambda config, sha, mode, tools: {"sha": sha}
            ), patch("harness.runner.run_case", side_effect=execute), patch("sys.stdout", io.StringIO()):
                run = create_run(config, original / "cases.json", "release")
            frozen = read_run_cases(run)
            self.assertEqual(frozen[0]["project_root"], frozen[1]["project_root"])
            expected = {case["id"]: case_identity(case) for case in frozen}
            (original / "program.qs").write_text("operation Main() : Result { Zero }")
            shutil.rmtree(original)
            with patch("sys.stdout", io.StringIO()):
                run_command(SimpleNamespace(command="report", run=run, output=root / "report.md", overwrite=False))
            self.assertTrue((root / "cache/review/runs" / run.name / "summary.json").is_file())
            exported = root / "exports/cases.json"
            export_run_cases(run, ["first", "second"], exported)
            saved, _, _, _ = evidence.save_evidence(config, runs=[run])
            relocated = root / "relocated-cache" / config["name"]
            relocated.parent.mkdir()
            shutil.move(saved, relocated)
            shutil.rmtree(root / "work")
            config["cache_dir"] = str(relocated.parent)
            manifests, _, _ = evidence.recheck_inputs(config)
            for index, manifest in enumerate([exported, *manifests]):
                reloaded, _ = load_cases(manifest, config, root / f"replay-{index}")
                self.assertEqual({case["id"]: case_identity(case) for case in reloaded}, expected)
                project = Path(reloaded[0]["project_root"])
                dependency = read_json(project / "qsharp.json")["dependencies"]["Dependency"]["path"]
                self.assertFalse(Path(dependency).is_absolute())
                self.assertTrue((project / dependency / "src/MeasureOne.qs").is_file())

    def test_changed_frozen_input_and_same_id_different_cases_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            row = comparison_row("test", {"Base": ("validated", "validated")})
            run = write_run(root / "first", [row])
            cases = read_case_manifest(run / "cases.json")
            changed = cases[0] | {"source": "operation Main() : Result { One }"}
            other = write_run(root / "second", [row], cases=[changed])
            with self.assertRaisesRegex(ReviewError, "inputs or execution settings differ"):
                compare_runs(run, other)
            wider = write_run(root / "third", [row], cases=[cases[0] | {"profiles": ["Base", "Adaptive"]}])
            self.assertEqual(compare_runs(run, wider)["common"], 1)
            write_json(run / "cases.json", [changed])
            with self.assertRaisesRegex(ReviewError, "Frozen inputs changed"):
                read_run_cases(run)

    def test_report_repro_embeds_exact_inputs_and_is_recoverable(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            inputs = root / "inputs"
            inputs.mkdir()
            source = 'operation Main() : Result { Message("say \\"hi\\" __PROFILES__"); One }'
            adapter = inputs / "adapter.py"
            adapter.write_text("SOURCE = 'not the case source'\ndef prepare(ctx):\n    return 'Main()', (SOURCE,)\n")
            shutil.copytree(KIT / "examples/project", inputs / "project")
            shutil.copytree(KIT / "examples/dependency", inputs / "dependency")
            case = CASE | {"source": source, "adapter": str(adapter), "project_root": str(inputs / "project"),
                           "language_features": ["v2-preview-syntax"],
                           "oracle": {"kind": "deterministic", "expected": ONE}}
            script = source_repro(case)
            shutil.rmtree(inputs)
            qdk = ModuleType("qdk")
            qdk.Context = qdk.TargetProfile = None
            namespace = {"__name__": "review_repro"}
            with patch.dict(sys.modules, {"qdk": qdk}):
                exec(compile(script, "<repro>", "exec"), namespace)
            self.assertEqual(namespace["SOURCE"], source)
            self.assertEqual(namespace["build"](None), ("Main()", ("not the case source",)))
            self.assertEqual((namespace["EXPECTED"], namespace["AFFECTED"], namespace["SHOTS"]),
                             ("1", ["simulator", "Base"], 2))
            self.assertIn('options["language_features"] = ["v2-preview-syntax"]', script)
            project = Path(namespace["PROJECT_ROOT"])
            manifest = json.loads(namespace["FILES"][str(project / "qsharp.json")])
            dependency = os.path.normpath(project / manifest["dependencies"]["Dependency"]["path"])
            self.assertIn(os.path.join(dependency, "src/MeasureOne.qs"), namespace["FILES"])
            for observed, status in (("1", 0), ("0", 1), ("incomplete: timeout", 2)):
                namespace["row"] = lambda profile, form, directory: [observed]
                with patch("sys.stdout", io.StringIO()) as output:
                    self.assertEqual(namespace["main"](), status)
                verdict = {0: "NOT REPRODUCED", 1: "REPRODUCED:", 2: "INCONCLUSIVE:"}[status]
                self.assertIn(verdict, output.getvalue())
            report = root / "report.md"
            report.write_text("```python\n" + script + "\n```\n")
            self.assertEqual(len(evidence.report_scripts(report, root / "extracted")), 1)


class EvidenceTests(unittest.TestCase):
    def test_quiet_stack_cases_are_not_cached_but_failures_are(self):
        rows = []
        for name, simulator, candidate in (
            ("quiet", "ok", "validated"),
            ("layer-failure", "panic", "validated"),
            ("regression", "ok", "panic"),
        ):
            row = comparison_row(name, {"Base": ("validated", candidate)})
            row["layers"] = {"layer1": {"Base": "validated", "Unrestricted": simulator}}
            rows.append(row)
        with tempfile.TemporaryDirectory() as directory:
            run = write_run(directory, rows)
            cases, _ = evidence.interesting_cases(run)
        self.assertEqual([case["id"] for case in cases], ["layer-failure", "regression"])

    def test_bundle_save_prune_and_recheck_inputs(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "m" / "adapters").mkdir(parents=True)
            (root / "m" / "adapters" / "a.py").write_text("def prepare(ctx):\n    return 'Main()', ()\n")
            (root / "proj" / "src").mkdir(parents=True)
            (root / "proj" / "qsharp.json").write_text("{}")
            write_json(root / "m" / "cases.json", [
                CASE | {"id": "one", "project_root": "../proj"}, CASE | {"id": "two", "project_root": "../proj"},
                {"id": "py", "adapter": "adapters/a.py", "oracle": {"kind": "compile_only"}},
            ])
            (root / "repro.py").write_text('"""T\\n\\nExits 0 while the bug reproduces: X."""\n')
            cache = root / "cache"
            (cache / "old").mkdir(parents=True)
            write_json(cache / "old/evidence.json", {"name": "old", "findings": {}, "runs": {}, "files": []})
            (cache / "old" / "big").write_bytes(b"x" * 3 * 1024 * 1024)
            os.utime(cache / "old", (1, 1))
            config = {"cache_dir": str(cache), "name": "now", "cache_budget_mb": 2, "refs": {"reference": "r"},
                      "report": str(root / "report.md"), "input": {}, "work_dir": str(root / "work")}
            saved, size, total, removed = evidence.save_evidence(config, findings=[root / "m" / "cases.json"],
                                                                 files=[root / "repro.py"])
            bundled = read_json(saved / "findings" / "m-cases" / "cases.json")
            self.assertEqual(len({c.get("project_root") for c in bundled[:2]}), 1)
            self.assertTrue((saved / "findings/m-cases" / bundled[2]["adapter"]).is_file())
            self.assertEqual(removed, ["old"])
            manifests, scripts, source = evidence.recheck_inputs(config)
            self.assertEqual(len(manifests), 1)
            self.assertEqual([p.name for p in scripts], ["repro.py"])
            merged = root / "merged.json"
            self.assertEqual(evidence.merged_manifest(manifests * 2, merged), 3)
            self.assertTrue(Path(read_case_manifest(merged)[2]["adapter"]).is_absolute())

    def test_same_named_files_are_cached_apart_and_never_replaced(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            config = review_config(root)
            scratch = Path(config["work_dir"])
            marker = '"""{}\n\nExits 0 when the bug no longer reproduces."""\n'
            contents = {"probe-4033/report.md": "4033", "probe-4032/report.md": "4032",
                        "gen13/generator.json": '{"seed": 13}', "gen17/generator.json": '{"seed": 17}',
                        "i4033/repro.py": marker.format(4033), "i4032/repro.py": marker.format(4032)}
            for name, text in contents.items():
                (scratch / name).parent.mkdir(parents=True, exist_ok=True)
                (scratch / name).write_text(text)
            saved, *_ = evidence.save_evidence(config, files=[scratch / name for name in contents])
            for name, text in contents.items():
                self.assertEqual((saved / "files" / name).read_text(), text)
            self.assertEqual(len(evidence.recheck_inputs(config)[1]), 2)

            # Re-saving the same source updates its entry.
            (scratch / "gen13/generator.json").write_text('{"seed": 14}')
            evidence.save_evidence(config, files=[scratch / "gen13/generator.json"])
            self.assertEqual((saved / "files/gen13/generator.json").read_text(), '{"seed": 14}')

            # A different file that would land on an occupied entry is refused.
            (root / "elsewhere/gen13").mkdir(parents=True)
            (root / "elsewhere/gen13/generator.json").write_text('{"seed": 99}')
            with self.assertRaisesRegex(ReviewError, "already holds"):
                evidence.save_evidence(config, files=[root / "elsewhere/gen13/generator.json"])
            self.assertEqual((saved / "files/gen13/generator.json").read_text(), '{"seed": 14}')

            # So are collisions within one save, before anything is written.
            for parent in ("x", "y"):
                (root / parent / "probe").mkdir(parents=True)
                (root / parent / "probe/report.md").write_text(parent)
            with self.assertRaisesRegex(ReviewError, "would both be cached"):
                evidence.save_evidence(config, files=[root / "x/probe/report.md", root / "y/probe/report.md"])
            self.assertFalse((saved / "files/probe").exists())
            for parent in ("p", "q"):
                write_json(root / parent / "m/cases.json", [CASE | {"id": parent}])
            with self.assertRaisesRegex(ReviewError, "would both be cached as m-cases"):
                evidence.save_evidence(config, findings=[root / "p/m/cases.json", root / "q/m/cases.json"])
            self.assertFalse((saved / "findings/m-cases").exists())

    def test_oversized_current_review_warns_without_pointless_evictions(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            config = review_config(root)
            config["cache_budget_mb"] = 1
            old = root / "cache/old"
            write_json(old / "evidence.json", {"name": "old", "findings": {}, "runs": {}, "files": []})
            (old / "small").write_bytes(b"x" * 100)
            payload = root / "large.bin"
            payload.write_bytes(b"x" * (2 * 1024 * 1024))
            with patch("sys.stderr", io.StringIO()) as output:
                saved, size, total, removed = evidence.save_evidence(config, files=[payload])
            self.assertTrue(saved.is_dir() and old.is_dir())
            self.assertGreater(size, 1024 * 1024)
            self.assertGreater(total, 1024 * 1024)
            self.assertEqual(removed, [])
            self.assertIn("above", output.getvalue())
            self.assertIn("protected", output.getvalue())

    def test_budget_pruning_does_not_delete_unrecognized_directories(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            config = review_config(root)
            config["cache_budget_mb"] = 1
            unrelated = root / "cache/unrelated"
            unrelated.mkdir(parents=True)
            (unrelated / "large").write_bytes(b"x" * (2 * 1024 * 1024))
            with patch("sys.stderr", io.StringIO()) as output:
                _, _, total, removed = evidence.save_evidence(config)
            self.assertTrue((unrelated / "large").is_file())
            self.assertEqual(removed, [])
            self.assertGreater(total, 1024 * 1024)
            self.assertIn("Unrecognized entries", output.getvalue())
            for name in ("", "..", "../outside", "/tmp/outside"):
                with self.subTest(name=name), self.assertRaisesRegex(ReviewError, "safe path component"):
                    evidence.review_dir(config, name)

    def test_report_fallback_extracts_marked_scripts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            report = root / "report.md"
            report.write_text('# R\n\n```python\n"""Bug one\n\nExits 0 while the bug reproduces: A."""\n```\n\n'
                              '```python\n"""Bug two\n\nExits 0 when the bug no longer reproduces."""\n```\n\n'
                              '```python\nprint("not a repro")\n```\n')
            config = {"cache_dir": str(root / "cache"), "name": "gone", "work_dir": str(root / "work")}
            manifests, scripts, source = evidence.recheck_inputs(config, report=report)
            self.assertEqual((manifests, [p.name for p in scripts]), ([], ["01_bug_one.py", "02_bug_two.py"]))
            self.assertIn("embedded", source)
            with self.assertRaisesRegex(ReviewError, "No evidence"):
                evidence.recheck_inputs(config)

    def test_recheck_merge_rejects_conflicting_same_id(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            write_json(root / "first.json", [CASE])
            write_json(root / "second.json", [CASE | {"source": "operation Main() : Result { One }"}])
            with self.assertRaisesRegex(ReviewError, "different content"):
                evidence.merged_manifest([root / "first.json", root / "second.json"], root / "merged.json")


class DiffScanTests(unittest.TestCase):
    DIFF = """diff --git a/source/compiler/x/src/lib.rs b/source/compiler/x/src/lib.rs
--- a/source/compiler/x/src/lib.rs
+++ b/source/compiler/x/src/lib.rs
@@ -10,2 +10,6 @@ impl X {
-    #[diagnostic(code("Qdk.Qsc.X.Moved"))]
-    #[diagnostic(code("Qdk.Qsc.X.Gone"))]
+    #[error("cannot do the thing")]
+    #[diagnostic(code("Qdk.Qsc.X.New"))]
+    #[diagnostic(code("Qdk.Qsc.X.Moved"))]
+        let v = map.get(k).expect("value should exist");
--- a/source/compiler/x/src/tests.rs
+++ b/source/compiler/x/src/tests.rs
@@ -1,0 +1,1 @@
+    panic!("in a test");
"""

    def test_added_removed_and_panic_sites(self):
        found = scan_diff_text(self.DIFF)
        self.assertEqual([(c["code"], c["line"]) for c in found["codes_added"]], [("Qdk.Qsc.X.New", 11)])
        self.assertEqual([c["code"] for c in found["codes_removed"]], ["Qdk.Qsc.X.Gone"])
        self.assertEqual(found["errors_added"][0]["message"], "cannot do the thing")
        self.assertEqual([(p["kind"], p["message"], p["line"]) for p in found["panics_added"]],
                         [(".expect", "value should exist", 13)])

    def test_deleted_files_keep_their_old_diagnostic_paths(self):
        diff = '''diff --git a/source/compiler/x/src/old.rs b/source/compiler/x/src/old.rs
deleted file mode 100644
--- a/source/compiler/x/src/old.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-#[diagnostic(code("Qdk.Qsc.X.Removed"))]
-#[error("removed diagnostic")]
diff --git a/source/compiler/x/src/new.rs b/source/compiler/x/src/new.rs
new file mode 100644
--- /dev/null
+++ b/source/compiler/x/src/new.rs
@@ -0,0 +1 @@
+#[diagnostic(code("Qdk.Qsc.X.Added"))]
'''
        found = scan_diff_text(diff)
        self.assertEqual(found["codes_removed"],
                         [{"code": "Qdk.Qsc.X.Removed", "path": "source/compiler/x/src/old.rs"}])
        self.assertEqual(found["errors_removed"],
                         [{"message": "removed diagnostic", "path": "source/compiler/x/src/old.rs"}])
        self.assertEqual(found["codes_added"],
                         [{"code": "Qdk.Qsc.X.Added", "path": "source/compiler/x/src/new.rs", "line": 1}])


class NewGeneratorTests(unittest.TestCase):
    def test_chain_families_and_typed_binding(self):
        with tempfile.TemporaryDirectory() as directory:
            cases = callable_chains.generate(directory, 120, 40, 60, seed=11, profiles=["Adaptive"])
            text = json.dumps(cases) + "".join(p.read_text() for p in (Path(directory) / "adapters").glob("*.py"))
        for marker in ("MkAll", "ArrBox", "MkRep", "PyCapBox", "PyMkRep", "c.PyMkBox(f)"):
            self.assertIn(marker, text)
        self.assertIn("let f : (Qubit[] => Unit is Adj + Ctl) = ", text)
        layout = [c["source"] for c in cases if c["id"].startswith("gl-")]
        self.assertFalse(any("operation Rep" in source and "(Int, Qubit[]) =>" in source.split("operation Rep")[1][:60]
                             for source in layout))
        self.assertEqual(callable_chains.power(callable_chains.M.tag(1, 1), 2).perm,
                         callable_chains.M.ident().perm)

    def test_dynamic_recursion_cases(self):
        with tempfile.TemporaryDirectory() as first, tempfile.TemporaryDirectory() as second:
            cases = dynamic_recursion.generate(first, 30, 15, 8, seed=4)
            dynamic_recursion.generate(second, 30, 15, 8, seed=4)
            self.assertEqual((Path(first) / "cases.json").read_text(), (Path(second) / "cases.json").read_text())
            explicit = dynamic_recursion.generate(Path(first) / "explicit", 1, 1, 1, seed=4, profiles=["Adaptive_RI"])
        validate(cases, read_json(KIT / "cases.schema.json"))
        for case in cases:
            validate_value(case["oracle"]["expected"])
        classical = [c for c in cases if c["id"].startswith("dc-")]
        self.assertTrue(classical and all("Base" not in c["profiles"] for c in classical))
        self.assertTrue(all("Adaptive_RI" not in c["profiles"] for c in cases))
        self.assertTrue(all(c["profiles"] == ["Adaptive_RI"] for c in explicit))
        self.assertTrue(any("Hop(" in c["source"] for c in cases))


if __name__ == "__main__":
    unittest.main()

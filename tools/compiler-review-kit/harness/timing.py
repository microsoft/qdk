# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

"""Isolated, interleaved, paired compile timing across revisions."""

from datetime import datetime, timezone
import fnmatch
import json
from pathlib import Path
import statistics
import tempfile

from harness.builds import worker_environment
from harness.cases import load_cases
from harness.common import KIT, ReviewError, preflight, supervise, write_json
from harness.execution import prepare_builds

PHASES = ("context", "load", "compile")
# A case that kills its worker this way is recorded as failed, and the sweep continues without it.
SURVIVABLE = ("crash", "resource_exhausted", "timeout")


def run_sweep(config, build, cases, profiles, directory, lost=(), results=None, workers=None):
    """Time every case and profile at one revision; returns (results by case and profile, worker records).

    The worker reports each pair as it finishes. When the process dies, the pair that was running is
    recorded with that failure and a new worker continues after it, so one crashing or
    memory-exhausting case costs its own samples, not the whole timing run. Pairs in `lost` (which
    killed a worker in an earlier repeat at this revision) are not attempted again. Supplied
    `results` and `workers` are filled as the sweep proceeds, so they survive an abandoned sweep.
    """
    command = [str(Path(config["venv"]) / "bin/python"), str(KIT / "harness/timing_worker.py")]
    pending = [(case["id"], profile) for case in cases for profile in profiles if profile in case["profiles"]]
    results, workers = {} if results is None else results, [] if workers is None else workers
    for case_id, profile in [pair for pair in pending if pair in lost]:
        results.setdefault(case_id, {})[profile] = {"status": "skipped",
                                                    "message": "killed its worker in an earlier repeat"}
    pending = [pair for pair in pending if pair not in lost]
    while pending:
        payload = {"cases": cases, "pairs": pending, "build": build, "memory_mb": config["limits"]["memory_mb"]}
        observed = supervise(command, input_text=json.dumps(payload), env=worker_environment(config, build),
                             cwd=str(directory), timeout=config["limits"]["compile_seconds"] * max(1, len(pending)))
        finished, done = 0, False
        for line in observed["stdout"].splitlines():
            try:
                record = json.loads(line)
            except json.JSONDecodeError:
                break
            expected = list(pending[finished]) if finished < len(pending) else None
            if "row" in record and [record.get("case"), record.get("profile")] == expected:
                results.setdefault(record["case"], {})[record["profile"]] = record["row"]
                finished += 1
            elif record.get("status") == "ok":
                done = True
        status = observed["status"]
        workers.append({"status": status, "seconds": observed["seconds"], "completed": finished,
                        "message": observed.get("message", ""), "stderr": observed["stderr"][-2000:]})
        if status == "ok" and done and finished == len(pending):
            return results, workers
        if status not in SURVIVABLE or finished >= len(pending):
            detail = observed.get("message") or observed["stderr"] or "the worker did not report every case"
            raise ReviewError(f"Timing worker failed: {status} {detail[-2000:]}")
        case_id, profile = pending[finished]
        results.setdefault(case_id, {})[profile] = {
            "status": status, "message": observed.get("message") or observed["stderr"].strip()[-500:],
        }
        pending = pending[finished + 1:]
    return results, workers


def aggregate(sweeps, labels):
    """Keep every repeat and compute unrounded medians/spread for successful series."""
    table = {}
    for label in labels:
        for repeat, sweep in enumerate(sweeps[label]):
            for case_id, profiles in sweep.get("results", {}).items():
                for profile, row in profiles.items():
                    table.setdefault((case_id, profile), {}).setdefault(label, []).append(
                        {"repeat": repeat, **row}
                    )
    rows = []
    for (case_id, profile), by_label in sorted(table.items()):
        row = {"case": case_id, "profile": profile, "revisions": {}}
        for label in labels:
            samples = by_label.get(label, [])
            entry = row["revisions"][label] = {"samples": samples}
            failed = next((sample for sample in samples if sample["status"] != "ok"), None)
            if samples and failed is None:
                entry.update({phase: statistics.median(sample[phase] for sample in samples) for phase in PHASES})
                entry["spread"] = {}
                for phase in PHASES:
                    values = [sample[phase] for sample in samples]
                    entry["spread"][phase] = {
                        "min": min(values), "max": max(values),
                        "stdev": statistics.stdev(values) if len(values) > 1 else None,
                    }
            else:
                entry.update(status=failed["status"] if failed else "missing",
                             message=failed.get("message", "") if failed else "")
        rows.append(row)
    return rows


def ratios(rows, baseline, label, phase="compile"):
    """Median of paired repeat ratios, not a ratio of rounded medians."""
    out = []
    for row in rows:
        a, b = row["revisions"].get(baseline, {}), row["revisions"].get(label, {})
        if phase in a and phase in b and a[phase] > 0:
            reference = {sample["repeat"]: sample[phase] for sample in a["samples"]}
            candidate = {sample["repeat"]: sample[phase] for sample in b["samples"]}
            paired = [candidate[repeat] / reference[repeat] for repeat in sorted(reference.keys() & candidate.keys())
                      if reference[repeat] > 0]
            if not paired:
                continue
            out.append({"case": row["case"], "profile": row["profile"], "baseline": a[phase], "value": b[phase],
                        "ratio": statistics.median(paired), "pairs": len(paired)})
    return out


def run_timing(config, cases_path, targets, profiles, repeats, mode, patterns=()):
    if repeats < 1:
        raise ReviewError("--repeats must be positive")
    labels = [label for label, _ in targets]
    if len(set(labels)) != len(labels):
        raise ReviewError("Timing targets must have unique labels")
    tools = preflight(config)
    root = Path(config["work_dir"]) / "timing"
    root.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix=datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ-"), dir=root))
    cases, skipped = load_cases(cases_path, config, directory / "inputs")
    if patterns:
        cases = [case for case in cases if any(fnmatch.fnmatch(case["id"], p) for p in patterns)]
    if not cases:
        raise ReviewError("No cases selected")
    profiles = profiles or config["profiles"]
    prepared = prepare_builds(config, targets, mode, tools=tools)
    builds = [(label, prepared[sha]) for label, sha in targets]
    sweeps = {label: [] for label in labels}
    lost = {label: set() for label in labels}
    summary = {
        "targets": [{"label": label, "sha": build["sha"]} for label, build in builds],
        "mode": mode, "repeats": repeats, "profiles": profiles, "cases": len(cases), "skipped": skipped,
        "tools": tools, "status": "running", "workers": [], "ratio_method": "median_of_paired_ratios",
    }

    def save():
        summary["rows"] = aggregate(sweeps, labels)
        write_json(directory / "timing.json", summary)

    save()
    try:
        for repeat in range(repeats):
            # Rotate so no revision always runs first (warm caches) or last (load spikes).
            order = builds[repeat % len(builds):] + builds[:repeat % len(builds)]
            for label, build in order:
                results, workers = {}, []
                try:
                    run_sweep(config, build, cases, profiles, directory, lost[label], results, workers)
                finally:
                    sweeps[label].append({"results": results})
                    summary["workers"] += [{"label": label, "repeat": repeat, **worker} for worker in workers]
                    save()
                killed = {(case_id, profile) for case_id, rows in results.items() for profile, row in rows.items()
                          if row["status"] in SURVIVABLE}
                lost[label] |= killed
                print(f"[{repeat + 1}/{repeats}] {label}: {len(cases)} cases"
                      + (f"; {len(killed)} killed their worker and are recorded as failed" if killed else ""),
                      flush=True)
        summary["status"] = "complete"
    except BaseException:
        summary["status"] = "failed"
        raise
    finally:
        save()
    return directory, summary


def print_timing(summary, show=15, outlier=1.5):
    if summary["status"] != "complete":
        print(f"Timing run {summary['status']}; partial samples retained, no performance ratios reported.")
        return
    labels = [target["label"] for target in summary["targets"]]
    baseline = labels[0]
    print(f"{summary['cases']} cases x {len(summary['profiles'])} profiles, {summary['repeats']} interleaved repeats; "
          f"unrounded medians and paired ratios; baseline {baseline}")
    for label in labels[1:]:
        for phase in PHASES:
            pairs = ratios(summary["rows"], baseline, label, phase)
            if pairs:
                values = [pair["ratio"] for pair in pairs]
                print(f"  {label} / {baseline} {phase:7}: median ratio {statistics.median(values):.2f} "
                      f"(min {min(values):.2f}, max {max(values):.2f}, n={len(values)})")
        worst = sorted((p for p in ratios(summary["rows"], baseline, label) if p["ratio"] >= outlier),
                       key=lambda p: -p["ratio"])
        print(f"  {label}: {len(worst)} compile outliers >= {outlier}x")
        for pair in worst[:show]:
            row = next(row for row in summary["rows"] if (row["case"], row["profile"]) == (pair["case"], pair["profile"]))
            ranges = [row["revisions"][revision]["spread"]["compile"] for revision in (baseline, label)]
            spread = " -> ".join(f"[{value['min']:.6g}, {value['max']:.6g}]" for value in ranges)
            print(f"    {pair['ratio']:6.2f}x {pair['case']} [{pair['profile']}] "
                  f"{pair['baseline']:.6g}s -> {pair['value']:.6g}s; n={pair['pairs']}; ranges {spread}s")
    failures = [(row, label) for row in summary["rows"] for label in labels if "status" in row["revisions"][label]]
    if failures:
        print(f"  {len(failures)} case/profile/revision combinations did not complete (excluded from ratios):")
        for row, label in failures[:show]:
            entry = row["revisions"][label]
            message = (entry.get("message") or "").strip().splitlines()
            print(f"    {row['case']} [{row['profile']}] {label}: {entry['status']}"
                  + (f": {message[0][:120]}" if message else ""))

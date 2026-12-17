# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

"""Times context creation, loading and compilation of each case at one revision.

One process runs a whole sweep, but prints a JSON line as each case and profile finishes, so
the controller knows which one was running if the process is killed.
"""

import contextlib
import io
import json
from pathlib import Path
import sys
import time


def measure(case, profile, qdk):
    from harness.worker import failure, load_case

    if not hasattr(qdk.TargetProfile, profile):
        return {"status": "unsupported_profile"}
    try:
        start = time.perf_counter()
        ctx = qdk.Context(
            target_profile=getattr(qdk.TargetProfile, profile),
            project_root=case.get("project_root"),
            language_features=case.get("language_features"),
        )
        created = time.perf_counter()
        ctx.set_classical_seed(case["seed"])
        ctx.set_quantum_seed(case["seed"])
        entry, args = load_case(ctx, case)
        loaded = time.perf_counter()
        ctx.compile(entry, *args)
        compiled = time.perf_counter()
        return {"status": "ok", "context": created - start, "load": loaded - created, "compile": compiled - loaded}
    except BaseException as error:  # PanicException derives from BaseException
        return failure(error)


def main():
    from harness.worker import cap_memory, import_overlay

    job = json.load(sys.stdin)
    output = sys.stdout
    with contextlib.redirect_stdout(io.StringIO()):  # Q# Message output must not corrupt the JSON lines
        cap_memory(job["memory_mb"])
        qdk = import_overlay(job["build"])
        cases = {case["id"]: case for case in job["cases"]}
        for case_id, profile in job["pairs"]:
            row = measure(cases[case_id], profile, qdk)
            print(json.dumps({"case": case_id, "profile": profile, "row": row}), file=output, flush=True)
    print(json.dumps({"status": "ok", "qdk": qdk.__file__}), file=output, flush=True)


if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    main()

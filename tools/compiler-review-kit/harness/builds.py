# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

"""Pinned Linux native overlays; Python sources always match the native build."""

from contextlib import contextmanager
import fcntl
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from harness.common import (
    ReviewError,
    build_identity,
    digest,
    file_digest,
    git,
    read_json,
    tree_digest,
    write_json,
)

OFFLINE_MARKERS = ("--offline was specified", "you're using offline mode", "offline mode (via")
BACKPORT_HINT = "see 'Revisions the sandbox cannot build' in agent-reference.md"


@contextmanager
def locked(path):
    """Hold an exclusive advisory lock on a shared build-directory file."""
    with Path(path).open("w") as stream:
        fcntl.flock(stream, fcntl.LOCK_EX)
        yield


def offline_failure(log, sha, action):
    """A clear error when Cargo failed only because the offline cache lacks crates."""
    text = Path(log).read_text(errors="replace")
    if any(marker in text for marker in OFFLINE_MARKERS):
        return ReviewError(
            f"{action} at {sha[:12]} needs crates missing from the offline Cargo cache; "
            f"the sandbox image must provide them ({BACKPORT_HINT}). See {log}"
        )
    return None


def missing_crates(lockfile, cargo_home):
    """Registry crates a Cargo.lock needs that an offline Cargo cache lacks; None when there is no cache to check."""
    cache = Path(cargo_home) / "registry/cache"
    if not cache.is_dir():
        return None
    cached = {path.name[:-len(".crate")] for path in cache.glob("*/*.crate")}
    needed = set()
    for package in lockfile.split("[[package]]")[1:]:
        name = re.search(r'^name = "([^"]+)"', package, re.M)
        version = re.search(r'^version = "([^"]+)"', package, re.M)
        if name and version and re.search(r'^source = "(registry|sparse)\+', package, re.M):
            needed.add(f"{name.group(1)}-{version.group(1)}")
    return sorted(needed - cached)


def offline_gaps(config):
    """Per role, the crates its revision's lockfile needs but an offline sandbox cannot fetch.

    Checked before any build, so an unbuildable endpoint is known at `check` time rather than after
    the review is planned around it. Empty when Cargo may use the network.
    """
    if os.environ.get("CARGO_NET_OFFLINE", "").lower() not in ("1", "true"):
        return {}
    home = os.environ.get("CARGO_HOME") or str(Path.home() / ".cargo")
    gaps, by_sha = {}, {}
    for role, sha in config["refs"].items():
        if sha not in by_sha:
            try:
                by_sha[sha] = missing_crates(git(config["repository"], "show", f"{sha}:Cargo.lock"), home)
            except ReviewError:
                by_sha[sha] = None  # no lockfile at this revision: the build reports its own error
        if by_sha[sha]:
            gaps[role] = by_sha[sha]
    return gaps


def checkout_revision(config, sha):
    worktree = Path(config["build_dir"]) / "worktrees" / sha
    if not worktree.exists():
        worktree.parent.mkdir(parents=True, exist_ok=True)
        git(config["repository"], "worktree", "add", "--detach", str(worktree), sha)
    elif git(worktree, "rev-parse", "HEAD") != sha:
        raise ReviewError(f"Unexpected worktree at {worktree}")
    if git(worktree, "status", "--porcelain"):
        raise ReviewError(f"Refusing to use a modified worktree: {worktree}")
    return worktree


def refresh_timestamps(worktree):
    """Make every checked-out file newer than any artifact in a shared Cargo target.

    Cargo hashes path dependencies by their workspace-relative path, so the same crate
    from two worktrees maps to the same artifact name. Its freshness check compares
    source mtimes with that artifact; a worktree created before another revision was
    built would otherwise reuse the other revision's stale artifacts (seen as E0061
    argument-count errors). Third-party dependencies remain shared and cached.
    """
    worktree = Path(worktree)
    for path in worktree.rglob("*"):
        if ".git" in path.relative_to(worktree).parts or path.is_symlink() or not path.is_file():
            continue
        os.utime(path, None)


def verify_build(build):
    root = Path(build["overlay"])
    if tree_digest(root / "qdk") != build["package_digest"]:
        raise ReviewError(f"Build package changed: {root}")
    worktree = Path(build["worktree"])
    if git(worktree, "rev-parse", "HEAD") != build["sha"]:
        raise ReviewError(f"Build worktree revision changed: {worktree}")
    if git(worktree, "status", "--porcelain"):
        raise ReviewError(f"Build worktree has tracked modifications: {worktree}")
    return build


def build_revision(config, sha, mode, tools):
    """Overlays are keyed by build identity, so a toolchain change builds alongside older overlays."""
    work = Path(config["build_dir"])
    work.mkdir(parents=True, exist_ok=True)
    identity = build_identity(tools)
    with locked(work / "build.lock"):
        root = work / "builds" / f"{sha}-{mode}-{digest(identity)[:12]}"
        manifest = root / "manifest.json"
        if manifest.exists():
            cached = read_json(manifest)
            if (cached["sha"], cached["mode"], cached["identity"]) != (sha, mode, identity):
                raise ReviewError(f"Build identity differs from its cache path: {root}")
            return verify_build(cached)
        worktree = checkout_revision(config, sha)
        target = work / "cargo-target"
        refresh_timestamps(worktree)
        env = dict(
            os.environ,
            PYO3_PYTHON=str(Path(config["venv"]) / "bin/python"),
            CARGO_TARGET_DIR=str(target),
            CARGO_INCREMENTAL="0",
        )
        args = ["cargo", "build", "--locked", "-p", "qdk", "--lib"]
        if mode == "release":
            args.append("--release")
        log = work / f"build-{root.name}.log"
        print(f"Building {sha[:12]} ({mode}); log: {log}", flush=True)
        with log.open("w") as stream:
            proc = subprocess.run(args, cwd=worktree, env=env, stdout=stream, stderr=stream)
        if proc.returncode:
            raise offline_failure(log, sha, "Building") or ReviewError(f"Build failed ({proc.returncode}); see {log}")
        native = target / mode / "libqdk.so"
        if not native.is_file():
            raise ReviewError(f"Build produced no {native}")
        root.parent.mkdir(parents=True, exist_ok=True)
        staging = Path(tempfile.mkdtemp(prefix="overlay-", dir=root.parent))
        try:
            package = worktree / "source/qdk_package/qdk"
            shutil.copytree(
                package,
                staging / "qdk",
                ignore=shutil.ignore_patterns("__pycache__", "*.pyc", "_native*.so"),
            )
            shutil.copy2(native, staging / "qdk/_native.abi3.so")
            build = {
                "sha": sha,
                "mode": mode,
                "identity": identity,
                "overlay": str(root),
                "worktree": str(worktree),
                "native_digest": file_digest(staging / "qdk/_native.abi3.so"),
                "package_digest": tree_digest(staging / "qdk"),
                "command": args,
                "environment": {"CARGO_INCREMENTAL": "0", "timestamps": "refreshed before build"},
                "log": str(log),
            }
            write_json(staging / "manifest.json", build)
            staging.rename(root)
        except BaseException:
            shutil.rmtree(staging, ignore_errors=True)
            raise
        return build


def worker_environment(config, build):
    env = dict(os.environ)
    for key in ("PYTHONPATH", "QDK_LIB_OVERRIDE_MICROSOFT_QDK"):
        env.pop(key, None)
    env.update(
        PYTHONPATH=build["overlay"],
        PYTHONNOUSERSITE="1",
    )
    if build.get("worktree"):
        env["QDK_LIB_OVERRIDE_MICROSOFT_QDK"] = build["worktree"]
    return env

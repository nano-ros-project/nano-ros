"""Where each generated cmake image builds, as the CLI answers it.

A `[[workspace_fixture]]` row naming an `image` on the cmake road builds into
the directory `nros build` picks: `build/<coordinate>/cmake`, where the
coordinate carries a hash of the image's configuration (`-cfg<hash>`). That is
a fact of the CLI's planner (`cmake_build_dir_for`), so the manifest asks it
rather than restating it: `nros dev image facts --all --json --workspace <dir>`
plans every image of a workspace without writing anything and reports each
one's `cmake_build_dir`, before any configure.

The answer is cached under the checkout's ignored `build/`, PER WORKSPACE,
keyed on the CLI's source stamp, on the size and mtime of every tracked file of
that workspace, and on those of the inputs every workspace shares (the board
packages and the SDK index). A miss costs one query per workspace that missed,
and the misses run side by side.

GitHub #7903 -- the key covered the whole set of workspaces asked about, so a
set that grew by one (a scaffold row whose project the lane's build had just
written) re-queried all 79, one after another: 5.5 s on an idle host, and in a
gate at load 54 under a worktree delete's I/O the one caller holding the run's
shared answer took 60 s, while every fixture-resolving test of the run waited
on it and timed out.

Concurrent callers share ONE miss. A test run starts many processes that ask
this at once (every `nros-tests` fixture-table test reads the manifest), and on
a fresh checkout each found no cache and made every query itself -- 70 CLI
calls per process. So the check, the queries and the write happen under an
exclusive `flock` on `<cache>.lock`: the first caller fills the cache, and the
rest wait for it and read it.

When the question cannot be asked -- no in-tree CLI, or one stale against its
sources -- the answer is UNKNOWN, never a guess and never a smaller table:
`dirs()` returns `(None, reason)` and every consumer treats such a row as
unattributable, so it is always built and always run (fail closed).
"""

from __future__ import annotations

import fcntl
import hashlib
import json
import os
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CACHE = ROOT / "build" / "fixture-cmake-build-dirs.json"
# Tracked inputs outside the workspaces: the board descriptors the image's
# board resolves through, and the index the platform rows live in.
SHARED_INPUTS = ("packages/boards", "nros-sdk-index.toml")


def _cli_and_stamp(cli: str | None) -> tuple[str | None, str]:
    """The CLI and its source stamp, or `(None, reason)`."""
    if cli is None:
        from source_locate import nros_cli_bin

        cli = nros_cli_bin(checkout_only=True)
        if not cli:
            return None, "no in-tree nros CLI (`just setup-cli`)"
    try:
        r = subprocess.run([cli, "source-stamp"], capture_output=True, text=True, cwd=ROOT)
    except OSError as e:
        return None, f"cannot run {cli}: {e}"
    if r.returncode != 0:
        return None, (
            "the in-tree nros CLI is stale against its sources "
            f"({(r.stdout + r.stderr).strip()}); rebuild it with `just setup-cli`"
        )
    return cli, r.stdout.strip()


def _inputs_keys(workspaces: list[str]) -> tuple[str, dict[str, str]]:
    """`(shared key, {workspace: its own key})`, from ONE `git ls-files` over
    them all. A workspace outside the checkout has no tracked files here, so
    its key names only its path."""
    inside = [w for w in workspaces if not Path(w).is_absolute() or Path(w).is_relative_to(ROOT)]
    r = subprocess.run(
        ["git", "ls-files", "-z", "--", *sorted(set(inside) | set(SHARED_INPUTS))],
        capture_output=True, cwd=ROOT, check=True,
        env={k: v for k, v in os.environ.items() if not k.startswith("GIT_")},
    )
    files = sorted(p for p in r.stdout.decode().split("\0") if p)

    def under(rel: str, top: str) -> bool:
        return rel == top or rel.startswith(top.rstrip("/") + "/")

    def digest(rels) -> str:
        h = hashlib.sha256()
        for rel in rels:
            try:
                st = (ROOT / rel).stat()
            except FileNotFoundError:
                h.update(f"{rel}\0-\n".encode())
                continue
            h.update(f"{rel}\0{st.st_size}\0{st.st_mtime_ns}\n".encode())
        return h.hexdigest()

    shared = digest(f for f in files if any(under(f, t) for t in SHARED_INPUTS))
    own = {w: w + ":" + digest(f for f in files if under(f, w)) for w in workspaces}
    return shared, own


def query(cli: str, workspace: str) -> dict[str, dict]:
    """`qualified -> {driver, cmake_build_dir}` for every image of one
    workspace, straight from the CLI. Raises on a refusal."""
    r = subprocess.run(
        [cli, "dev", "image", "facts", "--all", "--json", "--workspace", str(ROOT / workspace)],
        capture_output=True, text=True, cwd=ROOT,
    )
    if r.returncode != 0:
        raise RuntimeError(
            f"`nros dev image facts --all --json --workspace {workspace}` failed: "
            f"{(r.stderr or r.stdout).strip()}"
        )
    return {
        f["qualified"]: {"driver": f["driver"], "cmake_build_dir": f["cmake_build_dir"]}
        for f in json.loads(r.stdout)
    }


def dirs(workspaces: list[str], cli: str | None = None, cache: Path | None = CACHE):
    """`({workspace: {qualified: facts}}, None)`, or `(None, reason)` when the
    CLI cannot be asked. `cli` and `cache` are parameters for the self-test."""
    cli, stamp = _cli_and_stamp(cli)
    if cli is None:
        return None, stamp
    workspaces = sorted(set(workspaces))
    if cache is None:
        return _query_all(cli, workspaces), None
    lock = _lock(cache)
    try:
        return _dirs_locked(cli, workspaces, stamp, cache), None
    finally:
        if lock is not None:
            lock.close()


def _query_all(cli: str, workspaces: list[str]) -> dict[str, dict]:
    """`query` for each workspace, side by side: each is its own CLI process,
    so a host whose disk or CPU is slow overlaps their waits."""
    if len(workspaces) < 2:
        return {w: query(cli, w) for w in workspaces}
    from concurrent.futures import ThreadPoolExecutor

    with ThreadPoolExecutor(max_workers=min(8, len(workspaces), os.cpu_count() or 1)) as pool:
        return dict(zip(workspaces, pool.map(lambda w: query(cli, w), workspaces)))


def _lock(cache: Path):
    """An exclusive `flock` on `<cache>.lock`, held until the file is closed,
    or None when it cannot be taken (no writable `build/`): then the caller
    computes alone, as it did before the lock existed."""
    try:
        cache.parent.mkdir(parents=True, exist_ok=True)
        f = open(cache.with_suffix(".lock"), "a")
    except OSError:
        return None
    try:
        fcntl.flock(f, fcntl.LOCK_EX)
    except OSError:
        f.close()
        return None
    return f


def _dirs_locked(cli: str, workspaces: list[str], stamp: str, cache: Path):
    shared, own = _inputs_keys(workspaces)
    base = f"{stamp}:{shared}"
    entries: dict[str, dict] = {}
    try:
        doc = json.loads(cache.read_text())
        # A new CLI or an edited shared input invalidates every entry.
        if doc.get("base") == base:
            entries = doc.get("workspaces", {})
    except (OSError, ValueError):
        pass
    hit = {w: entries[w]["facts"] for w in workspaces
           if entries.get(w, {}).get("key") == own[w] and "facts" in entries[w]}
    missed = [w for w in workspaces if w not in hit]
    if not missed:
        return hit
    fresh = _query_all(cli, missed)
    for w, facts in fresh.items():
        entries[w] = {"key": own[w], "facts": facts}
    try:
        tmp = cache.with_suffix(f".{os.getpid()}.tmp")
        tmp.write_text(json.dumps({"base": base, "workspaces": entries}, indent=1, sort_keys=True))
        tmp.replace(cache)
    except OSError:
        pass
    return {**hit, **fresh}

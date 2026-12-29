#!/usr/bin/env python3
"""check-committed-blobs -- no commit on a branch adds build output or a large blob.

Why it exists. In May a single commit added about 27,000 files of cargo
`target/` output, and the next commit removed them. The final tree was
clean, so every check that reads a TREE passed. But a merge keeps every
commit, and the pack carried the build output (888 MiB) until a history
rewrite removed it on 2026-12-29: every commit id from April on changed,
main was force-pushed, and every open branch had to be rebased.
`**/target/` reached .gitignore only in August, and neither `git add -f`
nor a build directory with a new name is stopped by it.

What it checks. Every commit in `<base>..HEAD`, and in each one the blobs it
ADDS or CHANGES (its diff against its first parent), not the final tree. A
blob is refused when:

  size        it is larger than 1 MiB;
  binary      its content is a compiled object: ELF, an `ar` archive
              (`!<arch>`), Mach-O or PE; or its name ends in one of
              BINARY_SUFFIXES;
  build dir   its path has a build-output segment (`target/`, `target-*/`,
              `cargo-target/`, `CMakeFiles/`, `build/`), or it is a file CMake
              or Ninja writes into a build tree (CMakeCache.txt, build.ninja, ...).

An entry of `.config/committed-blob-allowlist.txt` (an exact path, then a TAB
and the reason) lets that path through every rule. A directory entry (ending
in `/`) is allowed only for a source directory named build/; no entry may be a
glob or cover target/, target-*/, cargo-target/ or CMakeFiles/, so one line
can never hide a build tree. An entry with no reason is refused, and so is a
stale one (no file at HEAD matches it).

The base. In CI it is `$NROS_SUBMODULE_PIN_BASELINE`, the commit
`scripts/ci/pin-baseline.sh provide` names for the event: the pull request's
base, the merge group's `base_sha`, or `before` for a push. That step also
deepens the shallow checkout until the base is connected to HEAD. Elsewhere
the base is the merge base of HEAD with origin/main. When the base is not
known, is not an ancestor of HEAD, or a blob in the range is not in this
clone, the gate answers NOT VERIFIED (issue 1476): a truncated history can
only hide commits, so it is never read as a pass or a refusal.

Run:  python3 scripts/check/check-committed-blobs.py [--base <rev>] [--self-test]
Gate: `just check committed-blobs` (the fast line, so pre-push and CI run it).
"""

from __future__ import annotations

import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts" / "lib"))

import check_skip  # noqa: E402
import git_history  # noqa: E402
from git_hook_env import nros_clear_inherited_git_env  # noqa: E402

NAME = "committed-blobs"
ALLOWLIST = ".config/committed-blob-allowlist.txt"
SIZE_LIMIT = 1024 * 1024
BINARY_SUFFIXES = (".rlib", ".rmeta", ".o", ".a", ".so", ".d", ".elf", ".bin", ".exe",
                   ".dylib", ".dll", ".obj", ".pdb")
BUILD_SEGMENT = re.compile(r"^(target|target-[^/]+|cargo-target|CMakeFiles|build)$")
BUILD_FILES = {"CMakeCache.txt", "cmake_install.cmake", "build.ninja", ".ninja_log",
               ".ninja_deps"}
MAGIC = (
    (b"\x7fELF", "an ELF object"),
    (b"!<arch>\n", "an ar archive"),
    (b"\xfe\xed\xfa\xce", "a Mach-O object"),
    (b"\xfe\xed\xfa\xcf", "a Mach-O object"),
    (b"\xce\xfa\xed\xfe", "a Mach-O object"),
    (b"\xcf\xfa\xed\xfe", "a Mach-O object"),
)
ZERO = "0" * 40
SHOWN = 40  # findings printed; the May commit alone had 26,938


class Unverifiable(Exception):
    """This clone cannot answer: the gate reports NOT VERIFIED."""


def git(cwd, *args, input_bytes=None) -> bytes:
    """A git read that never fetches: an object this clone lacks is an error
    (NOT VERIFIED), not a lazy round trip to a promisor remote."""
    r = subprocess.run(["git", *args], cwd=cwd, input=input_bytes, capture_output=True,
                       env={**os.environ, **git_history.BOUNDED_ENV})
    if r.returncode != 0:
        raise Unverifiable(f"`git {' '.join(args[:3])} ...` failed: "
                           f"{r.stderr.decode(errors='replace').strip()[:300]}")
    return r.stdout


def history(cwd, *args) -> str:
    """A read over history, bounded and without lazy fetches (issue 2442)."""
    try:
        return git_history.history_git(cwd, *args).stdout
    except git_history.HistoryUnknown as e:
        raise Unverifiable(str(e)) from e


# ---- the allowlist -------------------------------------------------------------------------

def read_allowlist(text: str) -> tuple[list[tuple[str, str]], list[str]]:
    """(entries as (pattern, reason), problems)."""
    entries, problems = [], []
    for n, raw in enumerate(text.splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        pattern, _, reason = raw.partition("\t")
        if not reason.strip():
            problems.append(f"{ALLOWLIST}:{n}: `{pattern.strip()}` has no reason (path, TAB, reason)")
            continue
        pattern = pattern.strip()
        bad = entry_problem(pattern)
        if bad:
            problems.append(f"{ALLOWLIST}:{n}: `{pattern}` {bad}")
            continue
        entries.append((pattern, reason.strip()))
    return entries, problems


# An entry names one file exactly, or is a SOURCE directory named build/
# (scripts/build/, a book chapter dir, a build-script module dir). No entry
# may cover cargo or CMake output: one line must never hide a build tree.
NEVER_ALLOWED = re.compile(r"^(target|target-[^/]+|cargo-target|CMakeFiles)$")


def entry_problem(pattern: str) -> str | None:
    if any(c in pattern for c in "*?[]"):
        return "is a glob; an entry is an exact path"
    segs = [s for s in pattern.split("/") if s]
    if any(NEVER_ALLOWED.match(s) for s in segs):
        return "covers cargo or CMake build output, which no entry may"
    if pattern.endswith("/") and segs[-1:] != ["build"]:
        return "is a directory; only a source directory named build/ may be listed whole"
    return None


def allowed(path: str, entries) -> bool:
    return any(path == p or (p.endswith("/") and path.startswith(p)) for p, _ in entries)


def stale_entries(entries, head_paths: list[str]) -> list[str]:
    return [f"{ALLOWLIST}: `{p}` matches no file at HEAD; drop the line"
            for p, _ in entries if not any(allowed(h, [(p, "")]) for h in head_paths)]


# ---- the rules ----------------------------------------------------------------------------

def path_reason(path: str) -> str | None:
    parts = path.split("/")
    for seg in parts[:-1]:
        if BUILD_SEGMENT.match(seg):
            return f"it is under a build-output directory (`{seg}/`)"
    if parts[-1] in BUILD_FILES:
        return f"`{parts[-1]}` is a file CMake or Ninja writes into a build tree"
    if parts[-1].endswith(BINARY_SUFFIXES):
        return "its name is a compiled object's"
    return None


def content_reason(head: bytes) -> str | None:
    for magic, what in MAGIC:
        if head.startswith(magic):
            return f"its content is {what}"
    if head.startswith(b"MZ") and len(head) >= 0x40:
        off = int.from_bytes(head[0x3C:0x40], "little")
        if head[off:off + 4] == b"PE\0\0":
            return "its content is a PE executable"
    return None


# ---- the range ----------------------------------------------------------------------------

def added_blobs(cwd, base: str, tip: str) -> list[tuple[str, str, str]]:
    """(commit, path, blob) for every blob a commit in base..tip adds or changes."""
    out = history(cwd, "log", "-z", "--raw", "--no-abbrev", "--no-renames",
                  "--diff-merges=first-parent", "--format=commit %H", f"{base}..{tip}")
    rows, commit, tokens = [], None, out.split("\0")
    i = 0
    while i < len(tokens):
        tok = tokens[i].lstrip("\n")
        i += 1
        if tok.startswith("commit "):
            commit = tok.split()[1]
        elif tok.startswith(":"):
            _om, new_mode, _os, new_sha, _status = tok[1:].split()
            path = tokens[i]
            i += 1
            if new_sha != ZERO and new_mode not in ("160000", "040000"):
                rows.append((commit, path, new_sha))
    return rows


def blob_facts(cwd, shas: list[str]) -> dict[str, tuple[int, bytes]]:
    """sha -> (size, first bytes); raises Unverifiable for a blob not in this clone."""
    uniq = sorted(set(shas))
    if not uniq:
        return {}
    checked = git(cwd, "cat-file", "--batch-check=%(objectname) %(objecttype) %(objectsize)",
                  input_bytes=("\n".join(uniq) + "\n").encode()).decode().splitlines()
    sizes = {}
    for line in checked:
        parts = line.split()
        if len(parts) < 3 or parts[1] != "blob":
            raise Unverifiable(f"blob {parts[0][:12]} is not in this clone ({line.strip()})")
        sizes[parts[0]] = int(parts[2])
    small = [s for s in uniq if sizes[s] <= SIZE_LIMIT]
    facts = {s: (sizes[s], b"") for s in uniq}
    if small:
        stream = git(cwd, "cat-file", "--batch", input_bytes=("\n".join(small) + "\n").encode())
        pos = 0
        for _ in small:
            nl = stream.index(b"\n", pos)
            sha, _typ, size = stream[pos:nl].decode().split()
            body = stream[nl + 1: nl + 1 + int(size)]
            facts[sha] = (int(size), body[:4096])
            pos = nl + 1 + int(size) + 1
    return facts


def findings(rows, facts, entries) -> list[str]:
    out = []
    for commit, path, sha in rows:
        if allowed(path, entries):
            continue
        size, head = facts[sha]
        why = path_reason(path)
        if why is None and size > SIZE_LIMIT:
            why = f"it is {size / 1048576:.1f} MiB (over the {SIZE_LIMIT // 1048576} MiB limit)"
        if why is None:
            why = content_reason(head)
        if why is not None:
            out.append(f"{commit[:10]} adds {path}: {why}")
    return out


def check(cwd, base: str, tip: str = "HEAD") -> list[str]:
    """Findings for base..tip; raises Unverifiable when this clone cannot answer."""
    # Only a YES is a range to read. A NO from a truncated clone is "cannot
    # tell" (issue 1476), and a base off HEAD's history names no range at all.
    related = git_history.ancestry(cwd, base, tip)
    if related is not True:
        why = "cannot tell here (this clone is shallow)" if related is None else "it is not"
        raise Unverifiable(f"is the base {base[:10]} an ancestor of {tip}? {why}")
    text = (Path(cwd) / ALLOWLIST).read_text() if (Path(cwd) / ALLOWLIST).exists() else ""
    entries, problems = read_allowlist(text)
    head_paths = history(cwd, "ls-tree", "-r", "--name-only", "-z", tip).split("\0")
    problems += stale_entries(entries, [p for p in head_paths if p])
    rows = added_blobs(cwd, base, tip)
    return problems + findings(rows, blob_facts(cwd, [r[2] for r in rows]), entries)


def default_base(cwd) -> str:
    env = os.environ.get("NROS_SUBMODULE_PIN_BASELINE", "").strip()
    if env:
        return env
    main = git_history.main_ref()
    r = subprocess.run(["git", "merge-base", "HEAD", main], cwd=cwd, capture_output=True, text=True)
    if r.returncode != 0 or not r.stdout.strip():
        why = "this clone is shallow" if git_history.is_truncated(cwd) else f"no {main} here"
        raise Unverifiable(f"no merge base with {main} ({why}; `git fetch --unshallow origin main`)")
    return r.stdout.strip()


REMEDY = """
  A commit on this branch adds build output or a large blob. Deleting it in a
  later commit does not help: a merge keeps every commit, and with it the blob
  (in May, 27,000 files of cargo target/ that took a history rewrite to remove).
  Rewrite the branch so no commit adds it, then do one of:
    - unstage it and remove it from the commit (`git rm --cached <path>`,
      then `git rebase -i` to drop or edit the commit that added it);
    - add its directory or pattern to .gitignore, if it is build output;
    - or, if it really belongs in the repository, add the path (a directory
      ends in `/`), a TAB and the reason to """ + ALLOWLIST + "."


# ---- self-test ----------------------------------------------------------------------------

def _repo(tmp: Path) -> Path:
    r = tmp / "r"
    env = {"GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t",
           "GIT_COMMITTER_EMAIL": "t@t"}
    os.environ.update(env)
    subprocess.run(["git", "init", "-q", "-b", "main", str(r)], check=True)
    (r / "README").write_text("x\n")
    _commit(r, "base")
    return r


def _commit(r: Path, msg: str) -> str:
    subprocess.run(["git", "-C", str(r), "add", "-A", "-f", "."], check=True)
    subprocess.run(["git", "-C", str(r), "commit", "-q", "--allow-empty", "-m", msg], check=True)
    return subprocess.run(["git", "-C", str(r), "rev-parse", "HEAD"], check=True,
                          capture_output=True, text=True).stdout.strip()


def self_test() -> int:
    failures = []
    cases = [0]

    def expect(label, got, want_findings):
        cases[0] += 1
        if bool(got) != want_findings:
            failures.append(f"{label}: expected {'a refusal' if want_findings else 'a pass'}, "
                            f"got {got or 'none'}")

    big = os.urandom(2 * 1024 * 1024)
    with tempfile.TemporaryDirectory() as td:
        r = _repo(Path(td))
        base = subprocess.run(["git", "-C", str(r), "rev-parse", "HEAD"], capture_output=True,
                              text=True).stdout.strip()
        # 1. A 2 MiB blob added, then deleted: the final tree is clean, the range is not.
        (r / "data.bin2").write_bytes(big)
        _commit(r, "add big")
        (r / "data.bin2").unlink()
        _commit(r, "revert big")
        expect("a 2 MiB blob added then reverted", check(r, base), True)
        # 2. The same content, allowlisted by path with a reason, passes ... only while the
        #    path exists at HEAD (otherwise the entry is stale), so keep it this time.
        (r / "data.bin2").write_bytes(big)
        (r / ".config").mkdir()
        (r / ALLOWLIST).write_text("data.bin2\ta test vector\n")
        _commit(r, "allowlisted big")
        base2 = subprocess.run(["git", "-C", str(r), "rev-parse", "HEAD~1"], capture_output=True,
                               text=True).stdout.strip()
        expect("the 2 MiB blob, allowlisted", check(r, base2), False)
        # 3. A stale entry, and an entry with no reason, are refused.
        (r / ALLOWLIST).write_text("data.bin2\ta test vector\ngone.bin\tonce here\n")
        tip = _commit(r, "stale entry")
        expect("a stale allowlist entry", check(r, f"{tip}~1"), True)
        (r / ALLOWLIST).write_text("data.bin2\n")
        tip = _commit(r, "no reason")
        expect("an allowlist entry without a reason", check(r, f"{tip}~1"), True)
        for entry, label in (("data*\tglob", "a glob entry"),
                             ("pkg/target/debug/x.rlib\tno", "an entry under target/"),
                             ("pkg/\tno", "a directory entry not named build/")):
            (r / ALLOWLIST).write_text("data.bin2\ta test vector\n" + entry + "\n")
            tip = _commit(r, label)
            expect(label, check(r, f"{tip}~1"), True)
        (r / ALLOWLIST).write_text("data.bin2\ta test vector\n")
        clean_base = _commit(r, "restore list")
        # 4. A cargo target/ directory added, then deleted.
        (r / "pkg" / "target" / "debug" / "deps").mkdir(parents=True)
        (r / "pkg" / "target" / "debug" / "deps" / "libx-1.rmeta").write_bytes(b"rust")
        (r / "pkg" / "target" / "debug" / "x.d").write_text("x: y\n")
        _commit(r, "oops target")
        subprocess.run(["git", "-C", str(r), "rm", "-q", "-r", "pkg/target"], check=True)
        _commit(r, "revert target")
        expect("a target/ dir added then reverted", check(r, clean_base), True)
        # 5. A clean range passes.
        (r / "src.rs").write_text("fn main() {}\n")
        tip = _commit(r, "clean")
        expect("a clean range", check(r, f"{tip}~1"), False)
        # 6. Compiled content under an innocent name, and a new build/ dir.
        (r / "notes.txt").write_bytes(b"\x7fELF\x02\x01\x01" + b"\0" * 64)
        tip = _commit(r, "elf as txt")
        expect("ELF content named .txt", check(r, f"{tip}~1"), True)
        (r / "notes.txt").write_bytes(b"!<arch>\n" + b"x" * 64)
        tip = _commit(r, "ar as txt")
        expect("an ar archive named .txt", check(r, f"{tip}~1"), True)
        (r / "ex" / "build" / "CMakeFiles").mkdir(parents=True)
        (r / "ex" / "build" / "CMakeFiles" / "x.txt").write_text("x\n")
        tip = _commit(r, "cmake build dir")
        expect("a CMake build dir", check(r, f"{tip}~1"), True)
        # 7. A base that is not an ancestor cannot be judged: NOT VERIFIED, not a verdict.
        cases[0] += 1
        try:
            check(r, "0123456789abcdef0123456789abcdef01234567")
            failures.append("an unknown base: expected NOT VERIFIED, got a verdict")
        except Unverifiable:
            pass
        # 8. The rules themselves, so a regex edit that stops matching is caught here.
        cases[0] += 1
        for p in ("a/target/debug/x", "target-arm/y", "cargo-target/z", "b/CMakeFiles/c",
                  "e/build/f", "g/CMakeCache.txt", "h.rlib", "i.so", "j.o"):
            if path_reason(p) is None:
                failures.append(f"path rule: `{p}` was not refused")
        for p in ("src/targets.rs", "scripts/builder.sh", "docs/target.md", "a/so.rs"):
            if path_reason(p) is not None:
                failures.append(f"path rule: `{p}` was refused")
        # 9. The entry rules on their own: in a range, such an entry is often
        #    also stale, which would hide a broken rule behind the stale check.
        for text, want in (("data*\tr", "glob"), ("a/target/x.rlib\tr", "build output"),
                           ("a/CMakeFiles/x\tr", "build output"), ("src/\tr", "directory"),
                           ("scripts/build/\tr", None), ("a/b.bin\tr", None)):
            cases[0] += 1
            _entries, probs = read_allowlist(text)
            got = probs[0] if probs else None
            if (want is None) != (got is None) or (want and want not in got):
                failures.append(f"allowlist entry `{text.split(chr(9))[0]}`: expected "
                                f"{want or 'acceptance'}, got {got or 'acceptance'}")
        cases[0] += 1
        mz = bytearray(b"MZ" + b"\0" * 0x3A + (0x40).to_bytes(4, "little") + b"PE\0\0")
        if content_reason(bytes(mz)) is None:
            failures.append("content rule: a PE header was not recognised")
        if content_reason(b"MZ is a text line") is not None:
            failures.append("content rule: text starting with MZ was refused")
    if failures:
        print("check-committed-blobs: SELF-TEST FAILED:")
        for f in failures:
            print("  " + f)
        return 1
    print(f"check-committed-blobs --self-test: OK ({cases[0]} cases)")
    return 0


def main(argv: list[str]) -> int:
    # The self-test builds throwaway repositories; an inherited GIT_DIR (a hook
    # in a linked worktree) would aim them at the caller's (issue 0986).
    nros_clear_inherited_git_env()
    if self_test() != 0:
        return 1
    if "--self-test" in argv:
        return 0
    cwd = ROOT
    try:
        base = argv[argv.index("--base") + 1] if "--base" in argv else default_base(cwd)
        base = git(cwd, "rev-parse", "--verify", f"{base}^{{commit}}").decode().strip()
        problems = check(cwd, base)
    except Unverifiable as e:
        return check_skip.unverified(NAME, str(e))
    if problems:
        print(f"check-committed-blobs: REFUSED, {len(problems)} finding(s) in {base[:10]}..HEAD:",
              file=sys.stderr)
        for p in problems[:SHOWN]:
            print("  " + p, file=sys.stderr)
        if len(problems) > SHOWN:
            print(f"  ... and {len(problems) - SHOWN} more", file=sys.stderr)
        print(REMEDY, file=sys.stderr)
        return 1
    print(f"check-committed-blobs: OK ({base[:10]}..HEAD adds no build output or blob over "
          f"{SIZE_LIMIT // 1048576} MiB)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

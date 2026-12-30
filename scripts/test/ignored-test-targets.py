#!/usr/bin/env python3
"""The cargo test targets of a workspace that hold an `#[ignore]`d test.

GitHub #8199 -- `just test-ignored` ran the `packages/cli` workspace's 23
ignored tests by building all 129 of its test binaries, `nros-cli-core`'s
4,000-test lib harness among them, which holds none. That compile (13:35 on
the host-tests runner) put the "workspace unit tests" job at its 45-minute
limit. This lists only the targets an ignored test lives in, read from the
source, so a new ignored test anywhere is picked up rather than listed by
hand.

A target holds an ignored test when one of its tracked `.rs` files has an
`#[ignore]` (or `#[ignore = "..."]`) attribute, or a `cfg_attr(..., ignore)`,
at the start of a line. A doc comment that names the attribute does not
count. Where the file sits decides the target:

    <crate>/src/main.rs, <crate>/src/bin/**  -> --bins
    <crate>/src/**                            -> --lib
    <crate>/tests/<name>.rs                   -> --test <name>
    <crate>/tests/<name>/main.rs              -> --test <name>
    <crate>/tests/<dir>/<other>.rs            -> --tests (its target is unknown)

Output: one line per package, `<package>\\t<cargo target args...>`, sorted.
`--exclude-test <name>` drops a `--test <name>` target that another lane owns.

Usage:
  ignored-test-targets.py <workspace-dir> [--exclude-test NAME ...]
  ignored-test-targets.py --self-test
"""

from __future__ import annotations

import re
import subprocess
import sys
import tempfile
import os
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "lib"))
from git_hook_env import nros_clear_inherited_git_env  # noqa: E402

try:
    import tomllib
except ModuleNotFoundError:  # Python < 3.11
    import tomli as tomllib  # type: ignore[no-redef]

ATTR = re.compile(r"^\s*#\[(ignore\b|cfg_attr\(.*\bignore\b)")


def holds_ignore(text: str) -> bool:
    return any(ATTR.match(line) for line in text.splitlines())


def target_of(rel: Path) -> tuple[str, str] | None:
    """(kind, name) of the target a crate-relative path belongs to."""
    parts = rel.parts
    if parts[0] == "src":
        if rel == Path("src/main.rs") or (len(parts) > 2 and parts[1] == "bin"):
            return ("--bins", "")
        return ("--lib", "")
    if parts[0] == "tests":
        if len(parts) == 2:
            return ("--test", rel.stem)
        if len(parts) == 3 and parts[2] == "main.rs":
            return ("--test", parts[1])
        return ("--tests", "")
    return None


def tracked_rs(workspace: Path) -> list[Path]:
    out = subprocess.run(["git", "-C", str(workspace), "ls-files", "-z", "--", "*.rs"],
                         capture_output=True, check=True,
                         env=nros_clear_inherited_git_env(dict(os.environ))).stdout
    return [workspace / p for p in out.decode().split("\0") if p]


def crate_of(path: Path, workspace: Path) -> tuple[str, Path] | None:
    """(package name, crate dir) of the nearest Cargo.toml with a [package]."""
    for d in path.parents:
        if d == workspace.parent:
            return None
        manifest = d / "Cargo.toml"
        if manifest.is_file():
            pkg = tomllib.loads(manifest.read_text()).get("package")
            if pkg:
                return pkg["name"], d
    return None


def targets(workspace: Path, exclude_tests: set[str]) -> dict[str, list[str]]:
    found: dict[str, set[tuple[str, str]]] = {}
    for path in tracked_rs(workspace):
        if not holds_ignore(path.read_text(errors="replace")):
            continue
        crate = crate_of(path, workspace)
        if crate is None:
            continue
        name, root = crate
        t = target_of(path.relative_to(root))
        if t is None or (t[0] == "--test" and t[1] in exclude_tests):
            continue
        found.setdefault(name, set()).add(t)
    args: dict[str, list[str]] = {}
    for name, ts in found.items():
        if ("--tests", "") in ts:
            ts = {t for t in ts if t[0] != "--test"}
        args[name] = [a for kind, tname in sorted(ts) for a in ((kind, tname) if tname else (kind,))]
    return dict(sorted(args.items()))


def self_test() -> int:
    failures = 0

    def check(what, got, want):
        nonlocal failures
        if got != want:
            print(f"ignored-test-targets self-test: {what}: got {got!r}, want {want!r}")
            failures += 1

    check("attribute", holds_ignore("    #[ignore]\nfn t() {}"), True)
    check("attribute with reason", holds_ignore('#[ignore = "needs ros"]'), True)
    check("cfg_attr", holds_ignore("#[cfg_attr(not(feature = \"x\"), ignore)]"), True)
    check("doc comment", holds_ignore("/// `#[ignore]`d: run with --ignored"), False)
    check("lib", target_of(Path("src/generator/mod.rs")), ("--lib", ""))
    check("bin", target_of(Path("src/bin/tool.rs")), ("--bins", ""))
    check("test file", target_of(Path("tests/parity_test.rs")), ("--test", "parity_test"))
    check("test dir", target_of(Path("tests/big/main.rs")), ("--test", "big"))
    check("test module", target_of(Path("tests/big/helper.rs")), ("--tests", ""))
    with tempfile.TemporaryDirectory() as tmp:
        ws = Path(tmp)
        files = {
            "Cargo.toml": "[workspace]\nmembers = ['a', 'b']\n",
            "a/Cargo.toml": "[package]\nname = 'alpha'\n",
            "a/src/lib.rs": "#[test]\n#[ignore]\nfn x() {}\n",
            "a/tests/one.rs": "#[test]\n#[ignore = \"r\"]\nfn y() {}\n",
            "a/tests/owned.rs": "#[test]\n#[ignore]\nfn z() {}\n",
            "a/tests/plain.rs": "/// `#[ignore]` named in a doc comment\n#[test]\nfn w() {}\n",
            "b/Cargo.toml": "[package]\nname = 'beta'\n",
            "b/src/lib.rs": "#[test]\nfn v() {}\n",
        }
        for rel, text in files.items():
            p = ws / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(text)
        # A git hook runs this with GIT_DIR / GIT_INDEX_FILE set; they would aim
        # the scratch repository at the real one.
        env = nros_clear_inherited_git_env(dict(os.environ))
        subprocess.run(["git", "-C", tmp, "init", "-q"], check=True, env=env)
        subprocess.run(["git", "-C", tmp, "add", "-A"], check=True, env=env)
        check("workspace", targets(ws, {"owned"}), {"alpha": ["--lib", "--test", "one"]})
    print("ignored-test-targets self-test: " + ("ok" if not failures else f"FAILED ({failures})"))
    return 1 if failures else 0


def main(argv: list[str]) -> int:
    if argv == ["--self-test"]:
        return self_test()
    if not argv or argv[0].startswith("-"):
        print(__doc__.strip().splitlines()[-2], file=sys.stderr)
        return 2
    workspace = Path(argv[0]).resolve()
    exclude = {argv[i + 1] for i, a in enumerate(argv[:-1]) if a == "--exclude-test"}
    for name, args in targets(workspace, exclude).items():
        print("\t".join([name, *args]))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

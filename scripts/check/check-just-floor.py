#!/usr/bin/env python3
"""The `just` floor holds: CI installs a `just` the justfiles parse with.

GitHub #7224. The root justfile and the `check` module say `set lazy`, which
needs just >= 1.48.0. `scripts/lib/just-floor.sh` holds that floor and the
check `activate.sh`, `scripts/bootstrap.sh` and the runner doctor run on the
`just` they find. This gate holds the three facts the floor depends on:

- the root justfile still says `set lazy`; if it stops, the floor should
  move with it, not linger as a requirement nobody has;
- the version CI installs (`scripts/ci/install-just.sh`, `JUST_VERSION`)
  meets the floor;
- the shell helper reads versions the way the floor means, and names an
  old `just`, the floor and the remedy. These are its negative controls, run
  on every invocation.
"""

import os
import re
import subprocess
import sys
import tempfile

ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
LIB = os.path.join(ROOT, "scripts", "lib", "just-floor.sh")


def sh(script, *args):
    """Run `script` in POSIX sh with the floor helper sourced."""
    return subprocess.run(
        ["sh", "-c", '. "$0"; ' + script, LIB, *args],
        capture_output=True, text=True, check=False,
    )


def floor():
    out = sh('printf %s "$NROS_JUST_MIN_VERSION"')
    if out.returncode != 0 or not out.stdout:
        raise SystemExit(f"check-just-floor: could not read the floor from {LIB}: {out.stderr.strip()}")
    return out.stdout


def version_ok(version):
    return sh('nros_just_version_ok "$1"', version).returncode == 0


def problem_for(reported):
    """What the helper says about a `just` that reports `reported`."""
    with tempfile.TemporaryDirectory() as d:
        stub = os.path.join(d, "just")
        with open(stub, "w") as fh:
            fh.write(f'#!/bin/sh\necho "{reported}"\n')
        os.chmod(stub, 0o755)
        return sh('nros_just_floor_problem "$1"', stub).stdout.strip()


def self_test(floor_version):
    fails = []
    for version, want in (
        (floor_version, True), ("1.50.0", True), ("1.57.0", True), ("2.0.0", True),
        # Numeric, not lexical: 1.100 is newer than 1.48.
        ("1.100.0", True),
        ("1.47.1", False), ("1.46.0", False), ("0.9.9", False),
        ("1.48", False), ("garbage", False), ("", False),
    ):
        if version_ok(version) != want:
            fails.append(f"version '{version}' read as {'ok' if not want else 'too old'}, want {'ok' if want else 'too old'}")
    said = problem_for("just 1.40.0")
    for part in ("just 1.40.0", f"{floor_version} or newer", "cargo install just"):
        if part not in said:
            fails.append(f"an old just is reported without '{part}': '{said}'")
    quiet = problem_for("just 99.0.0")
    if quiet:
        fails.append(f"a new enough just is reported: '{quiet}'")
    return fails


def main():
    floor_version = floor()
    fails = self_test(floor_version)

    with open(os.path.join(ROOT, "justfile"), encoding="utf8") as fh:
        if not re.search(r"^set lazy$", fh.read(), re.MULTILINE):
            fails.append("the root justfile no longer says `set lazy`: lower the floor in "
                         "scripts/lib/just-floor.sh with it, or restore the setting")
    with open(os.path.join(ROOT, "scripts", "ci", "install-just.sh"), encoding="utf8") as fh:
        m = re.search(r"^JUST_VERSION=(\S+)$", fh.read(), re.MULTILINE)
    if not m:
        fails.append("scripts/ci/install-just.sh: no `JUST_VERSION=` line to read CI's pin from")
    elif not version_ok(m.group(1)):
        fails.append(f"scripts/ci/install-just.sh pins just {m.group(1)}, below the floor {floor_version}")

    if fails:
        print("check-just-floor: FAIL", file=sys.stderr)
        for f in fails:
            print(f"  - {f}", file=sys.stderr)
        return 1
    print(f"check-just-floor: OK (floor {floor_version}, CI pin {m.group(1)})")
    return 0


if __name__ == "__main__":
    sys.exit(main())

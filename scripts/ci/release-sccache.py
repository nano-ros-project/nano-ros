#!/usr/bin/env python3
"""Install the index-pinned sccache on a bare release runner.

The release build job runs on a hosted runner with no nros CLI yet (it is
building it), so `nros setup --tool sccache` is not available. This reads
`[tool.sccache]`'s dist row for the host from `nros-sdk-index.toml`,
downloads it, checks its sha256 against the index, unpacks it into DEST and
prints the directory holding the `sccache` binary (for `$GITHUB_PATH`).

Python 3.10 on ubuntu-22.04 has no `tomllib`, so the row is read by line: a
`dist.<host> = { url = "…", sha256 = "…", … }` inline table inside the
`[tool.sccache]` section, which is the shape the index uses for every dist.

Usage: release-sccache.py DEST
       release-sccache.py --self-test
"""

from __future__ import annotations

import hashlib
import os
import platform
import re
import subprocess
import sys
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
INDEX = os.path.join(ROOT, "nros-sdk-index.toml")
ROW = re.compile(r'^dist\.(?P<host>[a-z0-9_-]+)\s*=\s*\{\s*url\s*=\s*"(?P<url>[^"]+)"\s*,'
                 r'\s*sha256\s*=\s*"(?P<sha>[0-9a-f]{64})"')


def host_key() -> str:
    arch = {"x86_64": "x86_64", "aarch64": "arm64", "arm64": "arm64"}[platform.machine()]
    return f"linux-{arch}"


def dist_row(text: str, tool: str, host: str) -> tuple[str, str]:
    """(url, sha256) of `[tool.<tool>]`'s `dist.<host>` row."""
    section = None
    for line in text.splitlines():
        head = re.match(r"^\[([^\]]+)\]\s*(#.*)?$", line)
        if head:
            section = head.group(1)
            continue
        if section != f"tool.{tool}":
            continue
        m = ROW.match(line)
        if m and m.group("host") == host:
            return m.group("url"), m.group("sha")
    raise SystemExit(f"release-sccache: no dist.{host} row under [tool.{tool}] in the index")


def install(dest: str) -> str:
    url, sha = dist_row(open(INDEX, encoding="utf-8").read(), "sccache", host_key())
    os.makedirs(dest, exist_ok=True)
    archive = os.path.join(dest, os.path.basename(url))
    with urllib.request.urlopen(url, timeout=120) as r, open(archive, "wb") as f:
        f.write(r.read())
    got = hashlib.sha256(open(archive, "rb").read()).hexdigest()
    if got != sha:
        raise SystemExit(f"release-sccache: {url} has sha256 {got}, the index pins {sha}")
    subprocess.run(["tar", "--zstd", "-xf", archive, "-C", dest], check=True)
    os.remove(archive)
    for d, _, files in os.walk(dest):  # walk-ok: the unpacked download, not the checkout
        if "sccache" in files and os.path.basename(d) == "bin":
            return d
    raise SystemExit(f"release-sccache: no bin/sccache in {url}")


def self_test() -> int:
    text = (
        '[tool.other]\n'
        f'dist.linux-x86_64 = {{ url = "https://x/other", sha256 = "{"0" * 64}" }}\n'
        '[tool.sccache]\n'
        'version = "1"\n'
        f'dist.linux-x86_64 = {{ url = "https://x/a.tar.zst", sha256 = "{"a" * 64}", floor = {{ none = "s" }} }}\n'
        f'dist.linux-arm64 = {{ url = "https://x/b.tar.zst", sha256 = "{"b" * 64}" }}\n'
        '[tool.sccache.source]\n'
        f'dist.linux-x86_64 = {{ url = "https://x/wrong", sha256 = "{"c" * 64}" }}\n'
    )
    errors = []
    if dist_row(text, "sccache", "linux-x86_64") != ("https://x/a.tar.zst", "a" * 64):
        errors.append("the x86_64 row of [tool.sccache], not another section's")
    if dist_row(text, "sccache", "linux-arm64") != ("https://x/b.tar.zst", "b" * 64):
        errors.append("the arm64 row")
    try:
        dist_row(text, "sccache", "macos-arm64")
        errors.append("a missing host refuses")
    except SystemExit:
        pass
    for e in errors:
        print(f"self-test FAILED: {e}", file=sys.stderr)
    if not errors:
        print("release-sccache self-test: OK")
    return 1 if errors else 0


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        sys.exit(self_test())
    if len(sys.argv) != 2:
        sys.exit("usage: release-sccache.py DEST | --self-test")
    if self_test() != 0:
        sys.exit(1)
    print(install(sys.argv[1]))

#!/usr/bin/env python3
"""Start tonight's nightly now, on main's tip: `just release-nightly-now`.

The nightly (RFC-0148 D1) is published by `release-nightly.yml` once
`host-tests.yml` has passed at a commit: its installed-CLI probe starts the
release the moment it passes, and the `workflow_run` trigger at the end of the
run is the fallback. So one dispatch of `host-tests.yml` on `main` is all a
nightly takes. This script makes that dispatch, and refuses when it would only
duplicate work:

* a nightly already published names main's tip (a `nros-nightly-*` release,
  draft or not, whose tag resolves to that commit), or
* a `host-tests.yml` run at main's tip is queued or in progress.

Then it prints the run's URL and when the nightly should publish: now, plus
the median time recent runs took to finish the probe (or the whole run, when
the probe does not start the release itself), plus the median length of a
recent `release-nightly.yml` run.

Usage:
  nightly-now.py [--dry-run]   refuse or dispatch; --dry-run decides only
  nightly-now.py --self-test
"""

from __future__ import annotations

import datetime as dt
import json
import statistics
import subprocess
import sys
import time

HOST_TESTS = "host-tests.yml"
NIGHTLY = "release-nightly.yml"
# The job whose pass starts the release (GitHub #7974).
PROBE_JOB = "book probe — installed track"
# How the probe job starts the release, as host-tests.yml spells it.
PROBE_STARTS_RELEASE = "gh workflow run release-nightly.yml"
NIGHTLY_PREFIX = "nros-nightly-"
# Recent history the estimate reads, and how many published nightlies are
# checked for main's tip (a nightly of the tip is necessarily recent).
HISTORY = 10
RECENT_NIGHTLIES = 10
ACTIVE = {"queued", "in_progress", "waiting", "requested", "pending"}


def gh(*args: str) -> str:
    """Run `gh`, returning stdout; a failure stops with gh's own message."""
    p = subprocess.run(["gh", *args], capture_output=True, text=True)
    if p.returncode != 0:
        sys.exit(f"release-nightly-now: `gh {' '.join(args)}` failed:\n{p.stderr.strip()}")
    return p.stdout


def gh_json(*args: str):
    return json.loads(gh(*args) or "null")


def ts(s: str) -> dt.datetime:
    return dt.datetime.fromisoformat(s.replace("Z", "+00:00"))


# ---- decisions (pure) -------------------------------------------------------

def refusal(sha: str, published: list[tuple[str, str]], runs: list[dict]) -> str | None:
    """Why not to dispatch at `sha`, or None. `published` is (tag, commit) of
    recent nightlies; `runs` are host-tests runs at `sha` (`status`, `url`)."""
    for tag, commit in published:
        if commit == sha:
            return (f"a nightly already names main's tip {sha[:10]}: {tag}. "
                    "Nothing new to publish; wait for the next commit on main.")
    for r in runs:
        if r.get("status") in ACTIVE:
            return (f"a host-tests run at main's tip {sha[:10]} is already {r['status']}: "
                    f"{r.get('url', '?')}. It starts the nightly itself when its probe passes.")
    return None


def median_seconds(spans: list[float]) -> float | None:
    return statistics.median(spans) if spans else None


def estimate(now: dt.datetime, to_start: float | None, release: float | None) -> str:
    """The expected publish time, or why none can be given."""
    if to_start is None or release is None:
        return "no estimate: too few recent runs to measure from"
    at = now + dt.timedelta(seconds=to_start + release)
    return (f"about {at:%H:%M}Z ({to_start / 60:.0f} min until the release starts, "
            f"then {release / 60:.0f} min to publish; medians of recent runs)")


# ---- GitHub reads -----------------------------------------------------------

def main_tip() -> str:
    return gh("api", "repos/{owner}/{repo}/commits/main", "--jq", ".sha").strip()


def published_nightlies() -> list[tuple[str, str]]:
    rels = gh_json("release", "list", "--limit", "60", "--json", "tagName,createdAt")
    tags = sorted(
        (r for r in rels if r["tagName"].startswith(NIGHTLY_PREFIX)),
        key=lambda r: r["createdAt"],
        reverse=True,
    )[:RECENT_NIGHTLIES]
    out = []
    for r in tags:
        commit = gh("api", f"repos/{{owner}}/{{repo}}/commits/{r['tagName']}", "--jq", ".sha")
        out.append((r["tagName"], commit.strip()))
    return out


def runs_at(sha: str) -> list[dict]:
    return gh_json("run", "list", "--workflow", HOST_TESTS, "--commit", sha,
                   "--json", "databaseId,status,url,createdAt")


def probe_starts_release() -> bool:
    text = gh("api", f"repos/{{owner}}/{{repo}}/contents/.github/workflows/{HOST_TESTS}",
              "-H", "Accept: application/vnd.github.raw", "-f", "ref=main", "-X", "GET")
    return PROBE_STARTS_RELEASE in text


def to_release_start(by_probe: bool) -> float | None:
    """Median seconds from a host-tests run's start to the release starting:
    the probe job's end when the probe starts it, else the run's end."""
    runs = gh_json("run", "list", "--workflow", HOST_TESTS, "--status", "completed",
                   "--limit", str(HISTORY * 2), "--json", "databaseId,createdAt,updatedAt")
    spans = []
    for r in runs:
        if not by_probe:
            spans.append((ts(r["updatedAt"]) - ts(r["createdAt"])).total_seconds())
        else:
            jobs = gh_json("api", f"repos/{{owner}}/{{repo}}/actions/runs/{r['databaseId']}/jobs",
                           "--jq", "[.jobs[]|{name,conclusion,completed_at}]")
            done = [j for j in jobs if j["name"] == PROBE_JOB and j["conclusion"] == "success"]
            if done:
                spans.append((ts(done[0]["completed_at"]) - ts(r["createdAt"])).total_seconds())
        if len(spans) >= HISTORY:
            break
    return median_seconds(spans)


def release_length() -> float | None:
    runs = gh_json("run", "list", "--workflow", NIGHTLY, "--status", "success",
                   "--limit", str(HISTORY), "--json", "createdAt,updatedAt")
    return median_seconds([(ts(r["updatedAt"]) - ts(r["createdAt"])).total_seconds() for r in runs])


def dispatched_run(since: dt.datetime) -> dict | None:
    """The host-tests dispatch on main created at or after `since`."""
    for _ in range(15):
        runs = gh_json("run", "list", "--workflow", HOST_TESTS, "--event", "workflow_dispatch",
                       "--branch", "main", "--limit", "5",
                       "--json", "databaseId,url,headSha,createdAt")
        new = [r for r in runs if ts(r["createdAt"]) >= since - dt.timedelta(seconds=5)]
        if new:
            return new[0]
        time.sleep(4)
    return None


def run(dry_run: bool) -> int:
    sha = main_tip()
    published = published_nightlies()
    why = refusal(sha, published, runs_at(sha))
    if why:
        print(f"release-nightly-now: refused: {why}", file=sys.stderr)
        return 1
    if dry_run:
        last = f"{published[0][0]} at {published[0][1][:10]}" if published else "none found"
        by_probe = probe_starts_release()
        when = estimate(dt.datetime.now(dt.timezone.utc), to_release_start(by_probe),
                        release_length())
        print(f"release-nightly-now: would dispatch {HOST_TESTS} on main at {sha[:10]} "
              f"(newest nightly: {last})")
        print(f"release-nightly-now: dispatched now, it should publish {when}")
        return 0
    since = dt.datetime.now(dt.timezone.utc)
    gh("workflow", "run", HOST_TESTS, "--ref", "main")
    r = dispatched_run(since)
    by_probe = probe_starts_release()
    when = estimate(since, to_release_start(by_probe), release_length())
    if r is None:
        print(f"release-nightly-now: dispatched {HOST_TESTS} on main; its run is not listed yet "
              f"(`gh run list --workflow {HOST_TESTS}`)")
    else:
        moved = "" if r["headSha"] == sha else f" (main moved: the run is at {r['headSha'][:10]})"
        print(f"release-nightly-now: {r['url']}{moved}")
    trigger = "its installed-CLI probe passes" if by_probe else "the whole run completes"
    print(f"release-nightly-now: the nightly starts when {trigger}, and should publish {when}")
    return 0


# ---- self-test --------------------------------------------------------------

def self_test(quiet: bool = False) -> int:
    """The refusal rules against known answers. Run on every invocation, before
    anything reads GitHub: a rule that stopped refusing would dispatch."""
    errors = []

    def case(desc, ok):
        if not ok:
            errors.append(desc)

    tip = "a" * 40
    case("nothing published and nothing running dispatches",
         refusal(tip, [("nros-nightly-2026-12-27", "b" * 40)],
                 [{"status": "completed", "url": "u"}]) is None)
    why = refusal(tip, [("nros-nightly-2026-12-28", tip)], [])
    case("a published nightly of the tip refuses, naming the tag",
         why is not None and "nros-nightly-2026-12-28" in why)
    for status in sorted(ACTIVE):
        why = refusal(tip, [], [{"status": status, "url": "https://x/run/1"}])
        case(f"a {status} host-tests run at the tip refuses, naming it",
             why is not None and "https://x/run/1" in why)
    case("a completed run at the tip does not refuse",
         refusal(tip, [], [{"status": "completed", "url": "u"}]) is None)
    case("the median of spans", median_seconds([60, 600, 120]) == 120)
    case("no spans, no median", median_seconds([]) is None)
    now = dt.datetime(2026, 12, 28, 10, 0, tzinfo=dt.timezone.utc)
    case("the estimate adds both medians",
         estimate(now, 3600, 1800).startswith("about 11:30Z"))
    case("no history, no estimate", estimate(now, None, 1800).startswith("no estimate"))
    for e in errors:
        print(f"self-test FAILED: {e}", file=sys.stderr)
    if not errors and not quiet:
        print("nightly-now self-test: OK")
    return 1 if errors else 0


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        sys.exit(self_test())
    if self_test(quiet=True):
        sys.exit("release-nightly-now: its own self-test failed; nothing dispatched")
    if sys.argv[1:] not in ([], ["--dry-run"]):
        sys.exit("usage: nightly-now.py [--dry-run] | --self-test")
    sys.exit(run(dry_run=sys.argv[1:] == ["--dry-run"]))

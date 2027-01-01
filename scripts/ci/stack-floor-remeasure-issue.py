#!/usr/bin/env python3
"""GitHub #8247 -- keep ONE tracking issue listing the stack-floor rows to re-measure.

The nightly `stack-floor-drift` job re-walks every row. A row is "work" when its
walk rose at least `drift_remeasure_pct` over the recorded max while still inside
`drift_rise_pct`, or fell more than `drift_fall_pct` under it. Nothing fails,
and a job summary is read by nobody: the per-cycle-bound rows drift with main's
own merges, so left alone one reaches the band and the merge queue ejects
whichever group crosses it. This turns the work list into a standing issue:

  work, no open issue       open one, its body the list and the run
  work, the same rows       nothing: the issue already says so
  work, other rows          rewrite the body, and comment so watchers hear
  no work, an open issue    comment and close it, on a run that walked every row

The row set is kept in a marker in the body, so a re-run posts nothing twice.
Never fails its caller on an API error: a notifier that goes red is ignored.

    stack-floor-remeasure-issue.py --work <work.json> [--dry-run]
    stack-floor-remeasure-issue.py --self-test

`work.json` is `stack-floor-drift.py --work-out`. Needs GITHUB_TOKEN (issues:
write) and the repository from `scripts/lib/repo_identity.py`.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts" / "lib"))

TITLE = "Stack-floor rows to re-measure (nightly drift lane)"
BOT = "github-actions[bot]"
MARK_RE = re.compile(r"<!-- stack-floor-remeasure rows=\"(?P<rows>[^\"]*)\" -->")


def marker(keys: list[str]) -> str:
    return f'<!-- stack-floor-remeasure rows="{"|".join(sorted(keys))}" -->'


def marked_rows(body: str | None) -> set[str] | None:
    m = MARK_RE.search(body or "")
    if not m:
        return None
    return {k for k in m.group("rows").split("|") if k}


def body_for(work: dict, run_url: str) -> str:
    rows = work.get("rows", [])
    out = [f"The nightly stack-floor drift lane lists {len(rows)} row(s) to re-measure "
           f"({run_url}, main at `{(work.get('rev') or '?')[:10]}`). Nothing fails yet. A rise "
           "is listed once the walk is `drift_remeasure_pct` over the row's recorded max, "
           "so it is re-measured before main's own drift reaches `drift_rise_pct` and a "
           "merge group is ejected for it. A large fall is listed because, until it is "
           "re-measured, a real rise of up to the gap passes unseen.", "",
           "Re-measure each row in one pull request: the commands are under each row. "
           "This issue is updated by the nightly run (`scripts/ci/stack-floor-remeasure-issue.py`) "
           "and closed by the first run that finds no row to re-measure.", ""]
    for r in rows:
        out += [f"### `{r['key']}`", "", "```", *(x.strip() for x in r.get("lines", [])),
                "```", ""]
    out.append(marker([r["key"] for r in rows]))
    return "\n".join(out) + "\n"


def decide(work: dict, issue: dict | None) -> str:
    """One of: none, open, update, close."""
    keys = {r["key"] for r in work.get("rows", [])}
    if not keys:
        # Close only on a run that walked every row: one that could not walk a
        # row knows nothing about it.
        return "close" if issue and work.get("complete") else "none"
    if issue is None:
        return "open"
    return "none" if marked_rows(issue.get("body")) == keys else "update"


# ---------------------------------------------------------------- GitHub part


def api(method: str, path: str, data: dict | None = None):
    token = os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN") or ""
    base = os.environ.get("GITHUB_API_URL", "https://api.github.com")
    req = urllib.request.Request(
        f"{base}/{path}", method=method,
        data=None if data is None else json.dumps(data).encode(),
        headers={"Authorization": f"Bearer {token}", "Accept": "application/vnd.github+json",
                 "Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        text = r.read().decode()
    return json.loads(text) if text else None


def find_issue(repo: str) -> dict | None:
    q = urllib.parse.urlencode({"state": "open", "creator": BOT, "per_page": 100})
    for i in api("GET", f"repos/{repo}/issues?{q}") or []:
        if i.get("title") == TITLE and "pull_request" not in i:
            return i
    return None


def main_github(work: dict, dry_run: bool) -> int:
    import repo_identity  # noqa: E402 -- scripts/lib, put on sys.path above
    repo = repo_identity.api_slug("NROS_STACK_FLOOR_REPO")
    server = os.environ.get("GITHUB_SERVER_URL", "https://github.com")
    run = os.environ.get("GITHUB_RUN_ID")
    run_url = f"{server}/{repo}/actions/runs/{run}" if run else "a local run"
    issue = find_issue(repo)
    what = decide(work, issue)
    print(f"stack-floor-remeasure-issue: {what}"
          + (f" (#{issue['number']})" if issue else ""))
    if dry_run or what == "none":
        return 0
    if what == "open":
        made = api("POST", f"repos/{repo}/issues", {"title": TITLE, "body": body_for(work, run_url)})
        print(f"opened {(made or {}).get('html_url')}")
    elif what == "update":
        n = issue["number"]
        api("PATCH", f"repos/{repo}/issues/{n}", {"body": body_for(work, run_url)})
        keys = ", ".join(f"`{r['key']}`" for r in work["rows"])
        api("POST", f"repos/{repo}/issues/{n}/comments",
            {"body": f"The rows to re-measure changed ({run_url}): now {keys}."})
    elif what == "close":
        n = issue["number"]
        api("POST", f"repos/{repo}/issues/{n}/comments",
            {"body": f"No row to re-measure on {run_url}: closing."})
        api("PATCH", f"repos/{repo}/issues/{n}", {"state": "closed"})
    return 0


def self_test() -> int:
    bad: list[str] = []

    def check(name: str, ok: bool) -> None:
        if not ok:
            bad.append(name)

    w1 = {"rev": "0123456789abcdef", "rows": [
        {"key": "talker/c/zenoh@b OPEN", "lines": ["  WORK: talker/c/zenoh@b OPEN: ROSE",
                                                   "    re-measure: set `static = 5`"]}]}
    w0 = {"rev": "x", "rows": [], "complete": True}
    b = body_for(w1, "RUN")
    check("body: names the row, its commands, the run and main",
          "### `talker/c/zenoh@b OPEN`" in b and "re-measure: set `static = 5`" in b
          and "RUN" in b and "`0123456789`" in b)
    check("body: the marker round-trips the row set",
          marked_rows(b) == {"talker/c/zenoh@b OPEN"})
    check("marker: keys sorted, so the order of rows does not matter",
          marker(["b", "a"]) == marker(["a", "b"]))
    check("decide: work and no issue opens one", decide(w1, None) == "open")
    check("decide: the same rows post nothing", decide(w1, {"body": b}) == "none")
    check("decide: other rows update",
          decide({"rows": [{"key": "other OPEN"}]}, {"body": b}) == "update")
    check("decide: a body with no marker is updated", decide(w1, {"body": "hand-edited"})
          == "update")
    check("decide: no work closes an open issue", decide(w0, {"body": b}) == "close")
    check("decide: no work and no issue does nothing", decide(w0, None) == "none")
    check("decide: no work on a run that did not walk every row keeps the issue",
          decide({**w0, "complete": False}, {"body": b}) == "none")
    for x in bad:
        print(f"stack-floor-remeasure-issue self-test: FAIL {x}", file=sys.stderr)
    print(f"stack-floor-remeasure-issue self-test: {'FAIL' if bad else 'OK'}")
    return 1 if bad else 0


def main() -> int:
    ap = argparse.ArgumentParser(description=(__doc__ or "").split("\n\n")[0])
    ap.add_argument("--work", help="stack-floor-drift.py --work-out file")
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        return self_test()
    if not args.work:
        ap.error("--work is required")
    try:
        work = json.loads(Path(args.work).read_text())
    except (OSError, ValueError) as e:
        print(f"stack-floor-remeasure-issue: no work file ({e}): nothing to say")
        return 0
    try:
        return main_github(work, args.dry_run)
    except Exception as e:  # noqa: BLE001 -- a notifier never fails its job
        print(f"::warning::stack-floor-remeasure-issue: {type(e).__name__}: {e}")
        return 0


if __name__ == "__main__":
    sys.exit(main())

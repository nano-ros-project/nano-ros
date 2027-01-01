#!/usr/bin/env python3
"""#5201 -- stop a build or gate that is filling the disk, while it runs.

The entry floor (scripts/build/disk-floor.sh) checks free space when a run
STARTS. On 2026-12-02 two full gates on newslab-118 each started above it and
then grew about 200 GiB, and /mnt/renegade reached 0 B: the second gate died
in three unrelated places with ENOSPC, and every other session on the host
lost its disk with it. This wraps a run and watches the free space DURING it:

    disk-guard.py --who <name> [--dir D]... -- <command> [args...]

Every poll it measures each `--dir` (default: the cwd and $TMPDIR). When one
drops below its floor, it prints which, how much is free, and the cleanup list
(nros_disk_floor_remedy, the entry floor's own text), then stops the run:
TERM, then KILL, to the process it started and that process's descendants,
found by parent pid from the one pid it spawned, never by name or process
group (make-stall-watchdog.py's rule, issue 0762). It exits STOPPED_RC with

    STOPPED: disk below the floor during the run -- <dir>: <n> GiB free

Otherwise it is silent and returns the command's own status (128+N for a
signal).

GitHub #7889 -- `--report <path>` (repeatable) and `--report-top <dir>`
(repeatable) add a size report: `du -sh` of each path, and the largest
entries one level under each top dir, with free space on every watched dir.
It is printed when the run starts, when it ends, and when the guard stops it,
so a run that FITS still records how much each tree grew. Nightly's build
step needs this: a GitHub-hosted runner that runs out of disk loses the
whole job log, so only a report taken before that point can say what grew.
The report deletes nothing.

GitHub #7889 -- `--report-deep <dir-or-glob>` (repeatable) adds, on a STOP
only, the 30 largest entries down to three levels under those dirs (`du -x
-d3`, globs expanded), printed and appended to $GITHUB_STEP_SUMMARY when it
is set. One level said only that `build/` held 39.8 GiB when FreertosMps2
stopped; the next stop names what inside it grew.

The floor here is a HARD floor, below the entry floor. The entry floor asks
"is there room to start?", and a run is expected to use most of what is above
it. This one asks "is the host about to run out?", so it sits where a stop
still leaves the host usable:

  NROS_DISK_GUARD_MIN_FREE_GIB      floor for the run's dirs; default 10.
                                    0 disables the guard (the command is
                                    exec'd in place).
  NROS_DISK_GUARD_MIN_FREE_TMP_GIB  floor for $TMPDIR; default 2.
  NROS_DISK_GUARD_POLL_SECS         sampling interval; default 10.

`--self-test` runs the decision logic against fake measurements, and runs a
real child that it stops, so the kill path is exercised too.
"""
import argparse
import glob
import importlib.util
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time

STOPPED_RC = 75
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))


def _watchdog():
    spec = importlib.util.spec_from_file_location(
        "make_stall_watchdog", os.path.join(HERE, "make-stall-watchdog.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _incidents():
    spec = importlib.util.spec_from_file_location(
        "disk_incidents", os.path.join(ROOT, "scripts", "lib", "disk_incidents.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _int_env(name, default):
    v = os.environ.get(name, "")
    try:
        return int(v) if v != "" else default
    except ValueError:
        print(f"disk-guard: {name}={v!r} is not a whole number; using {default}", file=sys.stderr)
        return default


GUARD_MIN_FREE_GIB_DEFAULT = 10


def guard_min_free_gib():
    """The run guard's floor for the run's dirs: NROS_DISK_GUARD_MIN_FREE_GIB,
    else the default. `trim-caches.py --start-free` adds it to a run's
    measured floor, so a host's start check and its guard read one number."""
    return _int_env("NROS_DISK_GUARD_MIN_FREE_GIB", GUARD_MIN_FREE_GIB_DEFAULT)


def free_gib(path):
    try:
        return shutil.disk_usage(path).free // (1024 ** 3)
    except OSError:
        return None


def breached(floors, measure=free_gib):
    """The first (dir, free, floor) below its floor, or None. A dir that cannot
    be measured is not a breach: the guard never stops a run on a guess."""
    for d, floor in floors:
        f = measure(d)
        if f is not None and f < floor:
            return d, f, floor
    return None


def remedy(dirpath, knob):
    try:
        out = subprocess.run(
            ["bash", "-c", 'source "$1"; nros_disk_floor_remedy "$2" "$3"', "_",
             os.path.join(HERE, "disk-floor.sh"), dirpath, knob],
            capture_output=True, text=True, timeout=60)
        return out.stdout
    except (OSError, subprocess.TimeoutExpired):
        return ""


def kill_tree(proc, wd):
    victims = [proc.pid] + wd._descendants(proc.pid)
    for p in victims:
        try:
            os.kill(p, signal.SIGTERM)
        except OSError:
            pass
    try:
        proc.wait(timeout=20)
    except subprocess.TimeoutExpired:
        pass
    for p in [proc.pid] + wd._descendants(proc.pid) + victims:
        try:
            os.kill(p, signal.SIGKILL)
        except OSError:
            pass
    proc.wait()


def du_lines(paths, top=()):
    """`du -sh` of each existing path, largest first, then the 15 largest
    entries one level under each `top` dir. One `du` per list (du takes many
    paths). It stays on each path's own filesystem, and counts a file once
    per call, so the trees named are expected not to nest; a file vanishing
    mid-walk is not the report's business."""
    def du(args, roots):
        roots = [r for r in roots if r and os.path.exists(r)]
        if not roots:
            return []
        r = subprocess.run(["du", "-xk", *args, *roots], capture_output=True, text=True)
        rows = []
        for line in r.stdout.splitlines():
            k, _, path = line.partition("\t")
            if k.isdigit():
                rows.append((int(k), path))
        return rows

    out = []
    for kib, p in sorted(du(["-s"], paths), reverse=True):
        out.append(f"  {kib / 1024 ** 2:8.1f} GiB  {p}")
    dirs = [d for d in top if d and os.path.isdir(d)]
    rows = du(["-d1"], dirs)
    for d in dirs:
        out.append(f"  largest under {d}:")
        under = [(k, p) for k, p in rows if os.path.dirname(p.rstrip("/")) == d.rstrip("/")]
        for kib, p in sorted(under, reverse=True)[:15]:
            out.append(f"    {kib / 1024 ** 2:8.1f} GiB  {p}")
    return out


DEEP_DEPTH = 3
DEEP_TOP = 30


def deep_lines(patterns):
    """The DEEP_TOP largest entries down to DEEP_DEPTH levels under each dir
    `patterns` names (globs expanded), largest first, in one `du` call."""
    roots = sorted({r for p in patterns for r in glob.glob(p) if os.path.isdir(r)})
    if not roots:
        return []
    r = subprocess.run(["du", "-xk", f"-d{DEEP_DEPTH}", *roots], capture_output=True, text=True)
    rows = []
    for line in r.stdout.splitlines():
        k, _, path = line.partition("\t")
        if k.isdigit():
            rows.append((int(k), path))
    return [f"  {kib / 1024 ** 2:8.1f} GiB  {p}" for kib, p in sorted(rows, reverse=True)[:DEEP_TOP]]


def deep_report(who, patterns):
    """On a stop: print the deep listing, and append it to the job summary."""
    lines = deep_lines(patterns)
    if not lines:
        return
    head = f"{who}: the {DEEP_TOP} largest entries, {DEEP_DEPTH} levels deep, at the stop"
    print(head, file=sys.stderr)
    for line in lines:
        print(line, file=sys.stderr)
    sys.stderr.flush()
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        try:
            with open(summary, "a") as fh:
                fh.write(f"### {head}\n\n```\n" + "\n".join(lines) + "\n```\n")
        except OSError as e:
            print(f"disk-guard: could not write the job summary: {e}", file=sys.stderr)


def report(who, when, floors, paths, top, measure=free_gib):
    if not paths and not top:
        return
    print(f"{who}: disk report, {when}", file=sys.stderr)
    for d, _ in floors:
        print(f"  free under {d}: {measure(d)} GiB", file=sys.stderr)
    for line in du_lines(paths, top):
        print(line, file=sys.stderr)
    sys.stderr.flush()


def run(who, floors, knob, cmd, poll, measure=free_gib, paths=(), top=(), deep=()):
    wd = _watchdog()
    report(who, "at the start", floors, paths, top, measure)
    proc = subprocess.Popen(cmd)
    while True:
        try:
            rc = proc.wait(timeout=poll)
            rc = rc if rc >= 0 else 128 - rc
            report(who, f"at the end (the run exited {rc})", floors, paths, top, measure)
            return rc
        except subprocess.TimeoutExpired:
            pass
        hit = breached(floors, measure)
        if hit:
            d, f, floor = hit
            report(who, "STOPPING: below the floor", floors, paths, top, measure)
            deep_report(who, deep)
            print(f"\n{who}: STOPPING — {f} GiB free under {d}, below the {floor} GiB "
                  f"floor this run may not cross (#5201). The run filled the disk; "
                  f"free space before running it again:", file=sys.stderr)
            print(remedy(d, knob), file=sys.stderr, end="")
            kill_tree(proc, wd)
            # Counted (phase-596 W4); never in the way of the stop itself.
            _incidents().record("stopped", who=who, dir=d, free_gib=f, floor_gib=floor, knob=knob)
            print(f"STOPPED: disk below the floor during the run -- {d}: {f} GiB free",
                  file=sys.stderr)
            return STOPPED_RC


def self_test():
    ok = bad = 0

    def check(name, cond):
        nonlocal ok, bad
        print(f"  {'ok  ' if cond else 'FAIL'} {name}")
        ok, bad = ok + bool(cond), bad + (not cond)

    fake = {"/a": 50, "/b": 3, "/c": None}
    m = fake.get
    check("above every floor is no breach", breached([("/a", 10)], m) is None)
    check("below its floor is a breach, naming the dir", breached([("/a", 10), ("/b", 5)], m) == ("/b", 3, 5))
    check("an unmeasurable dir is never a breach", breached([("/c", 10)], m) is None)
    # The kill path, for real: a child (and ITS child) that would run for
    # minutes, against a measurement that says the disk is full.
    with tempfile.TemporaryDirectory() as t:
        events = os.path.join(t, "incidents.jsonl")
        saved = os.environ.get("NROS_DISK_INCIDENTS_FILE")
        os.environ["NROS_DISK_INCIDENTS_FILE"] = events
        pidf = os.path.join(t, "grandchild.pid")
        cmd = ["bash", "-c", f'sleep 300 & echo $! > "{pidf}"; sleep 300']
        t0 = time.monotonic()
        rc = run("self-test", [(t, 10)], "NROS_DISK_GUARD_MIN_FREE_GIB", cmd, 0.2,
                 measure=lambda d: 1)
        check("a run that crosses the floor is stopped with STOPPED_RC", rc == STOPPED_RC)
        check("and stopped promptly", time.monotonic() - t0 < 30)
        def alive(pid):
            try:
                os.kill(pid, 0)
            except OSError:
                return False
            # A reaped zombie still answers kill(0); its state says it is dead.
            try:
                with open(f"/proc/{pid}/stat") as fh:
                    return fh.read().rsplit(")", 1)[1].split()[0] != "Z"
            except OSError:
                return False
        gpid = int(open(pidf).read().strip()) if os.path.exists(pidf) else 0
        time.sleep(0.5)
        check("its descendants are gone too (the grandchild, by pid)", gpid > 0 and not alive(gpid))
        rc = run("self-test", [(t, 10)], "NROS_DISK_GUARD_MIN_FREE_GIB",
                 ["bash", "-c", "exit 3"], 0.2, measure=lambda d: 999)
        check("an untroubled run returns its own status", rc == 3)
        # GitHub #7889 -- the size report: at the start and the end of a run
        # that fits, and on the stop, with each tree's size and the largest
        # entries under a top dir. Run through a child, so its stderr is read.
        big = os.path.join(t, "big")
        os.makedirs(os.path.join(big, "grown"))
        with open(os.path.join(big, "grown", "blob"), "wb") as fh:
            fh.write(b"\0" * (3 * 1024 * 1024))
        probe = ("import importlib.util,sys; s=importlib.util.spec_from_file_location('g', sys.argv[1]);"
                 "g=importlib.util.module_from_spec(s); s.loader.exec_module(g);"
                 "fl=[(sys.argv[2], 10)];"
                 "rc=g.run('rep', fl, 'K', ['true'], 0.2, measure=lambda d: 999,"
                 " paths=[sys.argv[3], sys.argv[2] + '/absent'], top=[sys.argv[3]]);"
                 "rc2=g.run('rep', fl, 'K', ['sleep', '30'], 0.2, measure=lambda d: 1,"
                 " paths=[sys.argv[3]]); sys.exit(0 if (rc, rc2) == (0, 75) else 1)")
        r = subprocess.run([sys.executable, "-c", probe, os.path.abspath(__file__), t, big],
                           capture_output=True, text=True,
                           env=dict(os.environ, NROS_DISK_INCIDENTS_FILE=os.path.join(t, "r.jsonl")))
        err = r.stderr
        check("a reported run that fits prints the report at its start and its end",
              r.returncode == 0 and "rep: disk report, at the start" in err
              and "rep: disk report, at the end (the run exited 0)" in err)
        check("the report sizes each tree and lists the largest entries under a top dir",
              f"GiB  {big}" in err and f"largest under {big}:" in err
              and f"GiB  {os.path.join(big, 'grown')}" in err and "absent" not in err)
        check("a stopped run prints the report before it stops",
              "rep: disk report, STOPPING: below the floor" in err)
        # GitHub #7889 -- the deep listing: on the stop only, three levels
        # under a globbed dir, into the job summary too.
        deep_leaf = os.path.join(big, "grown", "a", "b", "c")
        os.makedirs(deep_leaf)
        with open(os.path.join(deep_leaf, "blob"), "wb") as fh:
            fh.write(b"\0" * (2 * 1024 * 1024))
        summary = os.path.join(t, "summary.md")
        probe2 = ("import importlib.util,sys; s=importlib.util.spec_from_file_location('g', sys.argv[1]);"
                  "g=importlib.util.module_from_spec(s); s.loader.exec_module(g);"
                  "fl=[(sys.argv[2], 10)];"
                  "rc=g.run('deep', fl, 'K', ['true'], 0.2, measure=lambda d: 999, deep=[sys.argv[3]]);"
                  "rc2=g.run('deep', fl, 'K', ['sleep', '30'], 0.2, measure=lambda d: 1,"
                  " deep=[sys.argv[3]]); sys.exit(0 if (rc, rc2) == (0, 75) else 1)")
        r2 = subprocess.run([sys.executable, "-c", probe2, os.path.abspath(__file__), t,
                             os.path.join(t, "b*")],
                            capture_output=True, text=True,
                            env=dict(os.environ, GITHUB_STEP_SUMMARY=summary,
                                     NROS_DISK_INCIDENTS_FILE=os.path.join(t, "d.jsonl")))
        text = open(summary).read() if os.path.exists(summary) else ""
        check("a stop lists entries three levels deep under a globbed dir, once",
              r2.returncode == 0 and r2.stderr.count("levels deep, at the stop") == 1
              and f"GiB  {os.path.join(big, 'grown', 'a', 'b')}" in r2.stderr
              and f"GiB  {deep_leaf}" not in r2.stderr)
        check("and appends the same listing to the job summary",
              "levels deep, at the stop" in text and os.path.join(big, "grown", "a") in text)
        lines = open(events).read().splitlines() if os.path.exists(events) else []
        check("the stop is recorded once as a 'stopped' disk incident",
              len(lines) == 1 and '"kind": "stopped"' in lines[0] and '"who": "self-test"' in lines[0])
        if saved is None:
            os.environ.pop("NROS_DISK_INCIDENTS_FILE", None)
        else:
            os.environ["NROS_DISK_INCIDENTS_FILE"] = saved
    print(f"disk-guard self-test: {ok} ok, {bad} failed")
    return 0 if bad == 0 else 1


def main(argv):
    if argv[:1] == ["--self-test"]:
        return self_test()
    ap = argparse.ArgumentParser()
    ap.add_argument("--who", required=True)
    ap.add_argument("--dir", action="append", default=[])
    ap.add_argument("--report", action="append", default=[])
    ap.add_argument("--report-top", action="append", default=[])
    ap.add_argument("--report-deep", action="append", default=[])
    ap.add_argument("cmd", nargs=argparse.REMAINDER)
    a = ap.parse_args(argv)
    cmd = a.cmd[1:] if a.cmd[:1] == ["--"] else a.cmd
    if not cmd:
        ap.error("no command given after --")
    floor = guard_min_free_gib()
    if floor <= 0:
        os.execvp(cmd[0], cmd)
    tmp_floor = _int_env("NROS_DISK_GUARD_MIN_FREE_TMP_GIB", 2)
    floors = [(d, floor) for d in (a.dir or [os.getcwd()])]
    if not a.dir:
        floors.append((tempfile.gettempdir(), tmp_floor))
    poll = max(1, _int_env("NROS_DISK_GUARD_POLL_SECS", 10))
    return run(a.who, floors, "NROS_DISK_GUARD_MIN_FREE_GIB", cmd, poll,
               paths=a.report, top=a.report_top, deep=a.report_deep)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

#!/usr/bin/env python3
"""How much of this host a gate may use, measured once at gate start.

Issues 3124 and 3125.

3124 -- the pool. `gate-lane.sh` sized its token pool and its nextest job count
from `nproc`, i.e. it assumed an idle host. A gate host that is shared is not
idle: newslab-142 (aarch64, 80 CPUs) measured a 1-minute load of 25-40 from
other users' work with no nano-ros gate running (2026-12-05), and its full
gate's two longest build lanes (`build::check::workspace-all`,
`build::check::built-feature-sets-clippy`) ran past their 2400 s nextest
timeout three runs in a row. Alone, `workspace-all` took 545 s there.
So, when the caller has not chosen, the size is the CPUs nothing else is
using, less a headroom left to other users: max(floor, nproc - ceil(foreign)
- headroom), floor = max(4, nproc // 4), headroom = max(1, nproc // 16).

`foreign` is the mean count of RUNNABLE threads outside this gate's own
session, over twenty samples 0.5 s apart (GitHub #7950): ten seconds, so a
bursty neighbour (a container, a trainer) is not read in a lull. It was load1,
which on newslab-175 (20 CPUs, ~4.3 CPUs of measured foreign work) sized the
pool at 5-8: load1 is a one-minute decay, so it still carried the slot's own
prep (submodule clones, `setup-cli`, the previous step's tail), and on Linux
it counts tasks blocked on I/O as well. The gates then ran about two tests at
once and took 2.6-4x as long as on an idle host. A runnable-thread sample is
what is competing for a CPU NOW, and it leaves out this gate's own process
tree (its session), so nothing of ours shrinks it. The headroom keeps a
host whose foreign load reads near zero from handing the gate every core.
load1 still decides the warning and the opt-in refusal below, whose meaning
it is.

It is measured ONCE, by the outermost runner, and exported. Every lane the
gate starts afterwards, nested or sequential, inherits the numbers and does
not measure again. A lane measuring for itself would count its own gate's
earlier lanes in load1 and shrink on account of its own siblings. An explicit
NROS_GATE_TOKENS / NROS_GATE_JOBS always wins and is never touched.

3125 -- the warning. Above load1 > nproc / 2 at start, the gate says so in its
first lines and names the top consumers by USER and COMMAND NAME only: the
kernel's `comm`, never arguments or paths, which on a shared host belong to
other people. With NROS_GATE_MAX_LOAD=<n> set and load1 above it, the gate
refuses to start instead (exit 3). Opt-in, like NROS_GATE_MIN_FREE_GIB, because
a refusal by default would stop the one host that has to share.

Usage:
  gate-host-share.py exports     shell `export` lines on stdout, notes on stderr
  gate-host-share.py --self-test
"""

import math
import os
import pwd
import sys
import time
from collections import Counter

FLOOR_MIN = 4
SAMPLES = 20
SAMPLE_GAP_S = 0.5
TOP = 5


def floor_for(nproc):
    return max(FLOOR_MIN, nproc // 4)


def headroom_for(nproc):
    return max(1, nproc // 16)


def size_for(nproc, foreign):
    return max(floor_for(nproc), nproc - math.ceil(foreign) - headroom_for(nproc))


def busy(nproc, load1):
    return load1 > nproc / 2


def host_nproc():
    try:
        return len(os.sched_getaffinity(0))
    except (AttributeError, OSError):
        return os.cpu_count() or 4


def host_load1():
    with open("/proc/loadavg") as f:
        return float(f.read().split()[0])


def runnable_by_owner(samples=SAMPLES, gap=SAMPLE_GAP_S, skip_sid=None):
    """Runnable THREADS per (user, comm), averaged over a few samples.

    Reads `/proc/<pid>/task/<tid>/stat` (state, comm and session) and the
    owner's uid. Nothing else of another user's process is read, so nothing
    else can reach the log. A thread in session `skip_sid` (this gate's own
    process tree) is not counted."""
    me = os.getpid()
    names = {}
    counts = Counter()
    for i in range(samples):
        if i:
            time.sleep(gap)
        for pid in os.listdir("/proc"):
            if not pid.isdigit() or int(pid) == me:
                continue
            try:
                uid = os.stat(f"/proc/{pid}").st_uid
                tids = os.listdir(f"/proc/{pid}/task")
            except OSError:
                continue
            for tid in tids:
                try:
                    with open(f"/proc/{pid}/task/{tid}/stat") as f:
                        s = f.read()
                except OSError:
                    continue
                lp, rp = s.find("("), s.rfind(")")
                if lp < 0 or rp < 0 or s[rp + 2:rp + 3] != "R":
                    continue
                # After the comm: state ppid pgrp session ...
                if skip_sid is not None:
                    rest = s[rp + 2:].split()
                    if len(rest) > 3 and rest[3] == str(skip_sid):
                        continue
                if uid not in names:
                    try:
                        names[uid] = pwd.getpwuid(uid).pw_name
                    except KeyError:
                        names[uid] = str(uid)
                counts[(names[uid], s[lp + 1:rp])] += 1
    return {k: v / samples for k, v in counts.items()}


def top_lines(owners, n=TOP):
    rows = sorted(owners.items(), key=lambda kv: (-kv[1], kv[0]))[:n]
    # `comm` is at most 15 bytes and has no path; a '/' in it (a kernel
    # thread's `kworker/3:1`) is kept, but nothing longer can get in.
    return [f"{user} {comm[:15]} ~{v:.1f}" for (user, comm), v in rows]


def plan(env, nproc, load1, owners_fn):
    """Return (exports, notes, refuse). Pure apart from `owners_fn`, which
    returns the runnable threads OUTSIDE this gate, by (user, comm)."""
    exports, notes = {}, []
    have_t, have_j = env.get("NROS_GATE_TOKENS"), env.get("NROS_GATE_JOBS")
    if have_t and have_j:
        return exports, notes, False  # chosen, or inherited from the gate's start
    owners = owners_fn()
    foreign = sum(owners.values())
    size = size_for(nproc, foreign)
    if not have_t:
        exports["NROS_GATE_TOKENS"] = size
    if not have_j:
        exports["NROS_GATE_JOBS"] = size
    chosen = ", ".join(f"{k}={v}" for k, v in exports.items())
    notes.append(f"gate host share: nproc {nproc}, {foreign:.1f} runnable thread(s) outside "
                 f"this gate (load1 {load1:.1f}) at gate start -> {chosen} "
                 f"(free CPUs less {headroom_for(nproc)} of headroom, floor {floor_for(nproc)}; "
                 "set NROS_GATE_TOKENS / "
                 "NROS_GATE_JOBS to choose; issue 3124, GitHub #7950)")
    refuse = False
    if busy(nproc, load1):
        notes.append(f"gate host share: WARNING -- this host is already busy (load1 {load1:.1f} "
                     f"> {nproc // 2}, half of {nproc} CPUs). Long lanes may run past their "
                     "timeout; a red here can be the host's. Top runnable, by user and "
                     "command (issue 3125):")
        notes.extend("    " + ln for ln in top_lines(owners))
    limit = env.get("NROS_GATE_MAX_LOAD")
    if limit:
        try:
            lim = float(limit)
        except ValueError:
            notes.append(f"gate host share: NROS_GATE_MAX_LOAD={limit!r} is not a number")
            return exports, notes, True
        if load1 > lim:
            notes.append(f"gate host share: REFUSED -- load1 {load1:.1f} is above "
                         f"NROS_GATE_MAX_LOAD={limit}; no gate ran. Unset it to run anyway.")
            refuse = True
    return exports, notes, refuse


def exports_main():
    sid = os.getsid(0)
    exports, notes, refuse = plan(os.environ, host_nproc(), host_load1(),
                                  lambda: runnable_by_owner(skip_sid=sid))
    for n in notes:
        print(n, file=sys.stderr)
    if refuse:
        return 3
    for k, v in exports.items():
        print(f"export {k}={int(v)}")
    return 0


def self_test():
    bad = 0

    def case(name, ok):
        nonlocal bad
        print(f"  {'ok  ' if ok else 'FAIL'} {name}")
        bad += not ok

    owners_called = []

    def owners():
        owners_called.append(1)
        return {("thsxw", "python"): 8.0, ("aeon", "rustc"): 3.0, ("root", "kworker/3:1"): 1.0,
                ("thsxw", "pt_data_worker"): 6.0, ("allen", "gnome-shell"): 0.4,
                ("x", "y"): 0.1}

    def none():
        owners_called.append(1)
        return {}

    def prep_tail():
        return {("runner", "git"): 0.3}

    e, n, r = plan({}, 80, 0.0, none)
    case("an idle host gets every CPU but the headroom (80 - 80 // 16 = 75)",
         e == {"NROS_GATE_TOKENS": 75, "NROS_GATE_JOBS": 75} and not r)
    case("an idle host is not warned about", not any("WARNING" in x for x in n))
    e, n, r = plan({}, 80, 31.0, owners)
    case("a shared host gets what its foreign threads leave, less headroom (80 - 19 - 5 = 56)",
         e == {"NROS_GATE_TOKENS": 56, "NROS_GATE_JOBS": 56})
    case("the size and both measures are stated in the first note",
         "18.5 runnable" in n[0] and "load1 31.0" in n[0] and "NROS_GATE_TOKENS=56" in n[0])
    case("half busy is not yet a warning", not any("WARNING" in x for x in n))
    # GitHub #7950: load1 still carries the slot's own prep (a one-minute
    # decay) while nothing foreign runs NOW; the pool is not shrunk for it.
    e, n, r = plan({}, 20, 15.7, prep_tail)
    case("a high load1 with little runnable now keeps the CPUs (20 - ceil(0.3) - 1 = 18)",
         e["NROS_GATE_TOKENS"] == 18)
    e, n, r = plan({}, 80, 200.0, lambda: {("x", "y"): 200.0})
    case("a saturated host keeps the floor (80 // 4 = 20)", e["NROS_GATE_TOKENS"] == 20)
    case("a small host keeps the absolute floor", size_for(4, 3.5) == 4 and size_for(2, 0) == 4)
    case("the foreign count is rounded up, never down", size_for(80, 30.1) == 44)
    case("the headroom is at least one CPU", headroom_for(8) == 1 and size_for(8, 0) == 7)
    # Negative control for the double count: a gate whose own lanes are busy
    # inherits its start numbers and does not shrink.
    owners_called.clear()
    e, n, r = plan({"NROS_GATE_TOKENS": "49", "NROS_GATE_JOBS": "49"}, 80, 75.0, owners)
    case("inherited numbers are kept, however busy its own lanes make the host",
         e == {} and n == [] and not r and not owners_called)
    e, n, r = plan({"NROS_GATE_JOBS": "1"}, 80, 31.0, owners)
    case("an explicit choice is never overridden; only the unset one is sized",
         e == {"NROS_GATE_TOKENS": 56})
    owners_called.clear()
    e, n, r = plan({}, 80, 45.0, owners)
    warn = [x for x in n if "WARNING" in x]
    tops = [x.strip() for x in n if x.startswith("    ")]
    case("above half the CPUs, a warning", len(warn) == 1 and not r)
    case("the threads are sampled once for both the size and the warning", len(owners_called) == 1)
    case("it names the top consumers by user and command, largest first",
         tops[:2] == ["thsxw python ~8.0", "thsxw pt_data_worker ~6.0"] and len(tops) == TOP)
    case("only user, command and a count reach the log",
         all(len(t.split()) == 3 for t in tops))
    case("a warning alone never refuses", not r)
    e, n, r = plan({"NROS_GATE_MAX_LOAD": "40"}, 80, 45.0, owners)
    case("NROS_GATE_MAX_LOAD refuses above it", r and any("REFUSED" in x for x in n))
    e, n, r = plan({"NROS_GATE_MAX_LOAD": "60"}, 80, 45.0, owners)
    case("NROS_GATE_MAX_LOAD does not refuse below it", not r)
    e, n, r = plan({"NROS_GATE_MAX_LOAD": "lots"}, 80, 1.0, owners)
    case("a malformed NROS_GATE_MAX_LOAD refuses, naming itself", r and any("not a number" in x for x in n))
    # GitHub #7950: this gate's own process tree is not foreign. A busy child
    # in our session is counted without the skip and not with it.
    # GitHub #8015: the child names itself (its comm) with a name nothing else
    # on the host carries, and both checks look for that key alone. Matching
    # on "python" counted any other runnable python of ours, such as a sibling
    # test in another session under a loaded `just ci quick`, as "not left
    # out". The child reports once renamed, so no sleep guesses when.
    import subprocess
    spin_comm = f"nros-hs{os.getpid() % 100000}"
    spin = subprocess.Popen(
        [sys.executable, "-c",
         "import sys\n"
         "open('/proc/self/comm', 'w').write(sys.argv[1])\n"
         "print('ready', flush=True)\n"
         "while True: pass\n", spin_comm],
        stdout=subprocess.PIPE, text=True)
    try:
        spin.stdout.readline()
        key = (pwd.getpwuid(os.getuid()).pw_name, spin_comm)
        mine = key in runnable_by_owner(samples=3, gap=0.05)
        skipped = key in runnable_by_owner(samples=3, gap=0.05, skip_sid=os.getsid(0))
    finally:
        spin.kill()
        spin.wait()
    case("a runnable thread of our own session is seen without the skip", mine)
    case("and left out with it", not skipped)
    # The live readers run, so the probes this host would use are exercised.
    live = runnable_by_owner(samples=1, gap=0)
    case("the live reader returns (user, comm) keys", all(len(k) == 2 for k in live))
    case("the live load and nproc are read", host_nproc() >= 1 and host_load1() >= 0)
    if bad:
        print(f"gate-host-share: SELF-TEST FAILED ({bad} case(s))", file=sys.stderr)
        return 1
    print("gate-host-share: self-test OK (sizing from foreign runnable threads, own session "
          "left out, inherited numbers kept, busy-host warning by user and command, opt-in refusal)")
    return 0


if __name__ == "__main__":
    arg = sys.argv[1] if len(sys.argv) > 1 else ""
    if arg == "--self-test":
        sys.exit(self_test())
    if arg == "exports":
        sys.exit(exports_main())
    print(__doc__, file=sys.stderr)
    sys.exit(2)

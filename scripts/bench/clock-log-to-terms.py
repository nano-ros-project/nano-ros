#!/usr/bin/env python3
"""Write a board's clock terms from a host-stamped console log (#7830).

ros-contract states a target's own clock against real time as two terms of the
platform file, `measured.<target>.clock` (rlm #177):

  * `drift`: the most the clock gains or loses per second of real time, as a
    duration (`61us` is 61 ppm);
  * `granularity`: the clock's reading step, a reading being the true local
    time truncated by at most this much.

A silence monitor's detection is charged `+ e` with
`e = (bound + g)*r/(1 - r) + g` (ros-contract `clock_error_ms`), so both must
be stated before a detection is verified. This script writes them, as a YAML
fragment for the board's platform file, plus a JSON of every window it judged.

# Input

A console log whose every line was stamped on the HOST as it arrived:

    <host_ns> <the board's line>

`<host_ns>` is the host's CLOCK_MONOTONIC in nanoseconds; the board's line
carries the board's own uptime as its first bracketed decimal,
`[   35.999605]`. The host clock is the reference, so the host must itself be
disciplined (NTP/PTP) for the run: say so in `--run`.

# Method

A host stamp is the board's instant plus the serial and read latency, which is
never negative, so for each line `offset = host - board` is the true offset
plus a non-negative delay. The smallest offset over a short bin approximates
the true offset plus the smallest delay, which is the same at both ends of a
window. For each window of `--window` seconds (sliding by `--bin`), the drift
is the change of that lower envelope from the window's first bin to its last,
divided by the host time between them. The term's `max` is the largest
magnitude over every window, rounded UP to a whole nanosecond per second.

Worst window, not the run's mean: a monitor judges one window at a time, and a
clock warming up or cooling down drifts more in some windows than the mean.

A backward step in the board's time is a reset (a debugger re-start, say):
the log is split there and no window spans it.

# What it refuses, writing nothing

  * **No run name**: a measured term names its run (ros-contract refuses a
    term with no `run`).
  * **No window**: a run shorter than one window judges nothing.
  * **A window with an empty end bin**: the board went quiet, so the envelope
    there is not measured.
  * **A drift of a second per second or more**: the clock would not advance.

Granularity is not measured from the log (the board prints microseconds); it
is the counter's period, `1 / --clock-hz` rounded up, a configured fact, so its
term is `source: stated` with `configured` naming the register.

Usage:
    clock-log-to-terms.py --target NAME --run RUN --clock-hz HZ \
        --clock-register TEXT [--load TEXT] [--cpu TEXT] [--commit SHA] \
        [--window S] [--bin S] LOG OUT_YAML OUT_JSON
    clock-log-to-terms.py --self-test
"""

import argparse
import json
import math
import os
import re
import sys
import tempfile

BOARD_TIME = re.compile(r"\[\s*(\d+\.\d+)\s*\]")


class Refused(Exception):
    pass


def read_points(lines):
    """`(host_s, board_s)` per line that carries both, split into segments at
    every backward step of the board's time."""
    segments, cur, last_board = [], [], None
    for line in lines:
        head, _, rest = line.partition(" ")
        if not head.isdigit():
            continue
        m = BOARD_TIME.search(rest)
        if not m:
            continue
        host, board = int(head) / 1e9, float(m.group(1))
        if last_board is not None and board < last_board:
            if cur:
                segments.append(cur)
            cur = []
        cur.append((host, board))
        last_board = board
    if cur:
        segments.append(cur)
    return segments


def envelope(points, start, end):
    """The smallest `host - board` among points with host time in
    `[start, end)`, or None when there is none."""
    offs = [h - b for h, b in points if start <= h < end]
    return min(offs) if offs else None


def windows(segment, window_s, bin_s):
    """Every window of the segment: `(start, drift)` with drift in s/s,
    positive when the board's clock is slow."""
    out = []
    t0, t_last = segment[0][0], segment[-1][0]
    start = t0
    while start + window_s <= t_last:
        end = start + window_s
        a = envelope(segment, start, start + bin_s)
        b = envelope(segment, end - bin_s, end)
        if a is None or b is None:
            raise Refused(
                f"the window at host {start:.3f} s has an end bin with no line: "
                "the board went quiet, so its clock is not measured there"
            )
        out.append((start, (b - a) / (window_s - bin_s)))
        start += bin_s
    return out


def ns_up(seconds):
    return math.ceil(seconds * 1e9 - 1e-6)


def terms(args, lines):
    if not args.run:
        raise Refused("no run name: a measured term names its run")
    if args.bin <= 0 or args.window <= 2 * args.bin:
        raise Refused("the window must be longer than two bins")
    judged = []
    for seg in read_points(lines):
        judged.extend(windows(seg, args.window, args.bin))
    if not judged:
        raise Refused(f"no window of {args.window:g} s: the run is shorter than one")
    worst = max(abs(d) for _, d in judged)
    if worst >= 1.0:
        raise Refused("a drift of a second per second or more: the clock would not advance")
    drift_ns = max(1, ns_up(worst))
    if args.clock_hz <= 0:
        raise Refused("no clock rate: the granularity is the counter's period")
    gran_ns = math.ceil(1e9 / args.clock_hz)
    cond = {"runner": "hardware"}
    for key in ("commit", "load", "cpu"):
        v = getattr(args, key)
        if v:
            cond[key] = v
    return {
        "drift": {
            "max": f"{drift_ns}ns",
            "source": "measured",
            "n": len(judged),
            "run": args.run,
            "conditions": cond,
        },
        "granularity": {
            "max": f"{gran_ns}ns",
            "source": "stated",
            "configured": args.clock_register,
        },
    }, judged


def yaml_scalar(v):
    if isinstance(v, int):
        return str(v)
    return json.dumps(v)


def to_yaml(target, clock):
    out = ["measured:", f"  {target}:", "    clock:"]
    for key in ("drift", "granularity"):
        out.append(f"      {key}:")
        for k, v in clock[key].items():
            if isinstance(v, dict):
                out.append(f"        {k}:")
                out.extend(f"          {kk}: {yaml_scalar(vv)}" for kk, vv in v.items())
            else:
                out.append(f"        {k}: {yaml_scalar(v)}")
    return "\n".join(out) + "\n"


def write(path, text):
    d = os.path.dirname(os.path.abspath(path))
    fd, tmp = tempfile.mkstemp(dir=d)
    with os.fdopen(fd, "w") as f:
        f.write(text)
    os.replace(tmp, path)


def parser():
    p = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    p.add_argument("--target", required=True)
    p.add_argument("--run", default="")
    p.add_argument("--clock-hz", type=int, required=True)
    p.add_argument("--clock-register", required=True)
    p.add_argument("--load", default="")
    p.add_argument("--cpu", default="")
    p.add_argument("--commit", default="")
    p.add_argument("--window", type=float, default=600.0)
    p.add_argument("--bin", type=float, default=30.0)
    p.add_argument("log")
    p.add_argument("out_yaml")
    p.add_argument("out_json")
    return p


def main(argv, run_self_test=True):
    # Always: a refusal nobody exercises decays into a comment.
    if run_self_test and self_test(quiet=True) != 0:
        print("clock-log-to-terms: the self-test failed; refusing to write", file=sys.stderr)
        return 1
    args = parser().parse_args(argv)
    with open(args.log, errors="replace") as f:
        lines = f.read().splitlines()
    try:
        clock, judged = terms(args, lines)
    except Refused as e:
        print(f"clock-log-to-terms: refused: {e}", file=sys.stderr)
        return 1
    write(args.out_yaml, to_yaml(args.target, clock))
    write(
        args.out_json,
        json.dumps(
            {
                "run": args.run,
                "window_s": args.window,
                "bin_s": args.bin,
                "windows": [{"host_start_s": round(s, 3), "drift_ppm": d * 1e6} for s, d in judged],
            },
            indent=1,
        )
        + "\n",
    )
    worst = max(judged, key=lambda w: abs(w[1]))
    print(
        f"clock-log-to-terms: {len(judged)} windows; worst {worst[1] * 1e6:+.2f} ppm "
        f"at host {worst[0]:.0f} s -> drift max {clock['drift']['max']}/s, "
        f"granularity {clock['granularity']['max']}"
    )
    return 0


# ───────────────────────────── self-test ─────────────────────────────


def synth(seconds, ppm, step=0.05, jitter=lambda i: (i * 7919) % 13 * 1e-4, start_board=10.0):
    """A host-stamped log of a board clock `ppm` slow, one line every `step` s,
    each delayed by a non-negative, deterministic jitter."""
    lines, i = [], 0
    while i * step < seconds:
        host = 1000.0 + i * step
        board = start_board + i * step * (1 - ppm * 1e-6)
        lines.append(f"{int((host + jitter(i)) * 1e9)} [INFO] x: [{board:13.6f}] tick")
        i += 1
    return lines


def args_for(**kw):
    a = parser().parse_args(
        ["--target", "s32z", "--run", "r1", "--clock-hz", "8000000",
         "--clock-register", "CNTFRQ_EL0 = 8000000", "x", "y", "z"]
    )
    for k, v in kw.items():
        setattr(a, k, v)
    return a


def self_test(quiet=False):
    fails = 0

    def check(name, ok):
        nonlocal fails
        if not quiet or not ok:
            print(("PASS " if ok else "FAIL ") + name, file=sys.stderr if quiet else sys.stdout)
        fails += not ok

    def refused(name, a, lines, needle):
        try:
            terms(a, lines)
        except Refused as e:
            check(name, needle in str(e))
            return
        check(name + " (not refused)", False)

    clock, judged = terms(args_for(window=120.0, bin=10.0), synth(300, 57.0))
    ppm = int(clock["drift"]["max"][:-2]) / 1e3
    check("a 57 ppm slow clock states about 57 us per second", 56.5 <= ppm <= 57.5)
    check("every judged window is counted in n", clock["drift"]["n"] == len(judged) > 1)
    check("the granularity is the counter's period, rounded up",
          clock["granularity"]["max"] == "125ns")
    check("the granularity is a configured fact naming its register",
          clock["granularity"]["source"] == "stated"
          and clock["granularity"]["configured"] == "CNTFRQ_EL0 = 8000000"
          and "n" not in clock["granularity"])

    # The worst window, not the mean: a clock that drifts 50 ppm, then 70.
    a = synth(300, 50.0)
    # Splice on the TRUE instant of the last line, not its delayed stamp.
    last_host = 1000.0 + (len(a) - 1) * 0.05
    m = BOARD_TIME.search(a[-1])
    assert m
    last_board = float(m.group(1))
    b = [
        f"{int((last_host + 0.05 * (i + 1) + (i * 31) % 7 * 1e-4) * 1e9)} [INFO] x: "
        f"[{last_board + 0.05 * (i + 1) * (1 - 70e-6):13.6f}] tick"
        for i in range(6000)
    ]
    clock, _ = terms(args_for(window=120.0, bin=10.0), a + b)
    ppm = int(clock["drift"]["max"][:-2]) / 1e3
    check("the worst window is stated, not the run's mean", 69.0 <= ppm <= 70.5)

    # A reset splits the log: no window spans the backward step.
    clock, _ = terms(args_for(window=120.0, bin=10.0),
                     synth(200, 57.0) + synth(200, 57.0, start_board=1.0))
    ppm = int(clock["drift"]["max"][:-2]) / 1e3
    check("a board reset splits the log rather than reading as a jump", 56.5 <= ppm <= 57.5)

    refused("a run with no name is refused", args_for(run=""), synth(900, 57.0), "no run name")
    refused("a run shorter than one window is refused", args_for(), synth(300, 57.0), "no window")
    gap = [ln for ln in synth(400, 57.0) if not (1100.0 <= int(ln.split()[0]) / 1e9 < 1150.0)]
    refused("a window whose end bin is silent is refused",
            args_for(window=120.0, bin=10.0), gap, "went quiet")

    text = to_yaml("s32z", terms(args_for(window=120.0, bin=10.0, load="warm reboot"),
                                 synth(300, 57.0))[0])
    check("the fragment sits at measured.<target>.clock",
          text.startswith("measured:\n  s32z:\n    clock:\n      drift:\n"))
    check("the run's conditions are kept, warm included", 'load: "warm reboot"' in text)
    return 1 if fails else 0


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        sys.exit(self_test())
    sys.exit(main(sys.argv[1:]))

#!/usr/bin/env python3
"""Write a board's timing profile from a run of the timing suite (#6328, E1).

RFC-0151 D9: each kernel overhead has a benchmark in an in-tree timing suite,
and running the suite on a board writes that board's timing profile, with the
run's identity, the build and the load. The suite runs on the board and can
only print, so it prints its numbers as `NROS_TIMING_V1`-marked lines, the way
the WCET bench does (`wcet-log-to-json.py`). This script is the other half: it
reads those lines plus the run record the harness wrote, and writes

  * the profile, a `[timing.profiles.<name>]` table for `system.toml`, with
    `source = "measured"`, `run = <the run's id>` and a `conditions` table;
  * the run's raw observations (min, max, iterations, in cycles, per term),
    as JSON under the run's id, so a reader can audit the high-water mark
    behind each microsecond figure.

# Log lines (tab-separated)

    NROS_TIMING_V1  condition  <key>  <value>     key: cpu, clock_hz, kernel,
                                                  counter_valid (0/1), tick_us,
                                                  counter_bits, wrap_safe (0/1)
    NROS_TIMING_V1  term  <term>  <min_cycles>  <max_cycles>  <iterations>

`<term>` is one of the profile's overheads: release, scheduling,
context_switch, tick_handler, interrupt, ipi, crpd, monitor_check, idle_poll
(one idle poll of a service server under the executor's lock). A term the
suite did not measure is absent from the profile, which the analysis reports
as a gap.

An interrupt source's handler, measured on the board (its entry and exit are
the `interrupt` term):

    NROS_TIMING_V1  irq  <name>  <min_cycles>  <max_cycles>  <iterations>

How often a source can fire is not something a run can measure, so it is
STATED in the run record (below). A measured handler with no stated row, or a
stated row with no measured handler, is refused.

The WCET writer's lines (`wcet`, `sample`; see `wcet-log-to-profile.py`) may
share the log: this script leaves them to it.

The executor's own probe (`nros-node`'s `pass-timing-probe` feature, #7830)
adds per-shape lines:

    NROS_TIMING_V1  shape  monitor_check  <rows>  <min>  <max>  <iterations>
    NROS_TIMING_V1  shape  pass_chores  <entries>  <capacity>  <min>  <max>  <iterations>

`monitor_check` rows go to the run JSON (the profile's `monitor_check_us` comes
from the `term` line the probe prints beside them). `pass_chores` rows become
the profile's `[pass_chores]` line over the executor's shape (`chores_line`):
an upper bound on every row, measured up to the largest entries and capacity
seen, never a fit through the middle.

# Run record (JSON, written by the harness that launched the run)

    {"run": "...", "board": "...", "runner": "hardware" | "emulator",
     "commit": "...", "build": "...", "load": "...",
     "interrupts": [                                  # optional
       {"name": "eth-rx", "min_interarrival_us": 100,
        "registers": ["ENET_RCMR = 0x8064: 1 frame per 100 us"]},
       {"name": "can0", "unproved": "no coalescing time threshold programmed"}
     ]}

`interrupts` is the board's interrupt sources, stated. A row's
`min_interarrival_us` must name the coalescing (or rate-limiting) registers
that enforce it, in `registers`; a row that cannot is written with
`unproved` and its reason. Name registers as the public headers the image
builds against spell them (for an NXP part, Zephyr's `hal_nxp`), so a
reviewer can find each one in the source; never from a vendor reference
manual. An image that programs no coalescing time threshold writes
`{"name": "...", "unproved": "no coalescing time threshold programmed"}`.
`"interrupts": []` states the board has none. Each
row's `handler_us` is its `irq` line's maximum.

The profile's reader has no "unproved" row, and a row it reads is charged as
fact, so when ANY row is unproved the profile states no `interrupts` key at
all: the analysis then reports interrupt interference as a gap, rather than
bounding with a source left out or with a spacing nobody proved. The rows,
proved or not, are kept in the run JSON and as comments in the profile.

# What it refuses, writing nothing

  * **An emulator run.** QEMU's icount timing, Renode's and an FVP's are the
    emulator's, not the board's. A QEMU run tests this script, never the
    board: the profile's own validation refuses `source = "measured"` from an
    emulator too, so a hand-edited profile cannot claim it either.
  * **A dead counter** (`counter_valid 0`): zero is the most optimistic value
    an overhead can take, so a counter that never advanced must not read as
    "free".
  * **A reading near the counter's wrap** (`wrap_safe 0`): a narrow counter's
    differences are taken modulo its wrap, so a bracket longer than one wrap
    reads as a short one, and a reading past half a wrap cannot be trusted.
  * **No clock rate:** cycles convert to microseconds only through one, and
    inventing a plausible rate manufactures the fact.
  * **No measured term**, a malformed line, an unknown term or condition, or
    a run record missing a field the profile's conditions require.

Each term's microseconds are its observed MAXIMUM, rounded UP — a high-water
mark over `iterations` runs, not a bound. The run JSON keeps the spread.

Usage:
    timing-log-to-profile.py LOG RUN_RECORD PROFILE_NAME OUT_TOML OUT_RUN_JSON
    timing-log-to-profile.py --self-test
"""

import json
import os
import sys
import tempfile

MARKER = "NROS_TIMING_V1"
RUN_SCHEMA = "nros.timing.run/1"
TERMS = (
    "release",
    "scheduling",
    "context_switch",
    "tick_handler",
    "interrupt",
    "ipi",
    "crpd",
    # The executor's contract-monitor check (RFC-0150 S8.R5r's C_check): the
    # realized FTTI check charges it to a detection. Not a kernel overhead.
    "monitor_check",
    # One idle poll of a service server under the executor's lock at the end
    # of a pass. Not a kernel overhead either.
    "idle_poll",
)
# The WCET writer's line kinds (`wcet-log-to-profile.py`): one log may carry
# both, and each writer reads its own.
WCET_KINDS = ("wcet", "sample")
CONDITIONS = ("cpu", "clock_hz", "kernel", "counter_valid", "tick_us", "counter_bits", "wrap_safe")
RUN_FIELDS = ("run", "board", "runner", "commit", "build", "load")

# The profile the self-test writes, parsed by the Rust profile type's own test
# (`nros-orchestration-ir`, `timing_profile`), so the two cannot drift apart.
GOLDEN = os.path.join(
    os.path.dirname(os.path.abspath(__file__)),
    "..",
    "..",
    "packages",
    "core",
    "nros-orchestration-ir",
    "tests",
    "data",
    "timing-profile-measured.toml",
)
# The same for a run of the executor's own probe, which writes `[pass_chores]`.
GOLDEN_PROBE = os.path.join(os.path.dirname(GOLDEN), "timing-profile-measured-probe.toml")
# The bounded-chain fixture's stated `linux-1khz` profile, as a measured run
# would write it: `nros-cli-core`'s `chain_merges_analysis` splices it into
# the fixture and runs the chain analysis on it.
GOLDEN_BOUNDED = os.path.join(os.path.dirname(GOLDEN), "timing-profile-measured-bounded.toml")


class Refused(Exception):
    """The run cannot become a measured profile; nothing is written."""


SHAPE_KEYS = {"monitor_check": ("rows",), "pass_chores": ("entries", "capacity")}


def parse(text):
    """`(conditions, terms)` from the marked lines of a suite log. Shape rows,
    if any, are under `terms["shapes"]`; interrupt handlers under
    `terms["irqs"]`."""
    conditions = {}
    terms = {}
    shapes = {}
    irqs = {}
    for lineno, raw in enumerate(text.splitlines(), 1):
        idx = raw.find(MARKER)
        if idx < 0:
            continue
        fields = raw[idx:].rstrip("\r").split("\t")
        kind = fields[1] if len(fields) > 1 else ""
        if kind == "condition":
            if len(fields) != 4 or fields[2] not in CONDITIONS:
                raise Refused(f"line {lineno}: not a known condition line: {raw!r}")
            conditions[fields[2]] = fields[3]
        elif kind == "term":
            if len(fields) != 6 or fields[2] not in TERMS:
                raise Refused(f"line {lineno}: not a known term line: {raw!r}")
            try:
                mn, mx, it = (int(v) for v in fields[3:6])
            except ValueError:
                raise Refused(f"line {lineno}: cycles and iterations are integers: {raw!r}")
            if it <= 0 or mn < 0 or mx < mn:
                raise Refused(f"line {lineno}: min <= max and iterations > 0: {raw!r}")
            if fields[2] in terms:
                raise Refused(f"line {lineno}: `{fields[2]}` measured twice")
            terms[fields[2]] = {"min_cycles": mn, "max_cycles": mx, "iterations": it}
        elif kind == "shape":
            keys = SHAPE_KEYS.get(fields[2] if len(fields) > 2 else "")
            if keys is None or len(fields) != 3 + len(keys) + 3:
                raise Refused(f"line {lineno}: not a known shape line: {raw!r}")
            try:
                nums = [int(v) for v in fields[3:]]
            except ValueError:
                raise Refused(f"line {lineno}: shape, cycles and iterations are integers: {raw!r}")
            at, (mn, mx, it) = tuple(nums[: len(keys)]), nums[len(keys):]
            if it <= 0 or mn < 0 or mx < mn or min(at) < 0:
                raise Refused(f"line {lineno}: min <= max and iterations > 0: {raw!r}")
            rows = shapes.setdefault(fields[2], {})
            if at in rows:
                raise Refused(f"line {lineno}: `{fields[2]}` at {at} measured twice")
            rows[at] = {"min_cycles": mn, "max_cycles": mx, "iterations": it}
        elif kind == "irq":
            if len(fields) != 6 or not fields[2]:
                raise Refused(f"line {lineno}: not an irq line: {raw!r}")
            try:
                mn, mx, it = (int(v) for v in fields[3:6])
            except ValueError:
                raise Refused(f"line {lineno}: cycles and iterations are integers: {raw!r}")
            if it <= 0 or mn < 0 or mx < mn:
                raise Refused(f"line {lineno}: min <= max and iterations > 0: {raw!r}")
            if fields[2] in irqs:
                raise Refused(f"line {lineno}: interrupt `{fields[2]}` measured twice")
            irqs[fields[2]] = {"min_cycles": mn, "max_cycles": mx, "iterations": it}
        elif kind in WCET_KINDS:
            continue
        else:
            raise Refused(f"line {lineno}: unknown `{MARKER}` line: {raw!r}")
    if shapes:
        terms["shapes"] = shapes
    if irqs:
        terms["irqs"] = irqs
    return conditions, terms


def interrupt_rows(stated, irqs, clock_hz):
    """`(rows, unproved)` from the run record's stated `interrupts` and the
    log's measured handlers. `rows` is every row with its `handler_us`;
    `unproved` names the rows whose spacing nobody proved. Refuses a
    measured handler with no stated row, a stated row with no measured
    handler, a spacing that names no register, and a row that is both."""
    if stated is None:
        if irqs:
            raise Refused(
                f"the log measured interrupt handler(s) {', '.join(sorted(irqs))} but the run "
                "record states no `interrupts`: how often a source fires is stated, never "
                "guessed (give its `min_interarrival_us` and the `registers` that enforce it, "
                "or mark it `unproved`)"
            )
        return None, []
    if not isinstance(stated, list):
        raise Refused("the run record's `interrupts` is a list of rows")
    rows, unproved, seen = [], [], set()
    for row in stated:
        name = str(row.get("name", "")).strip() if isinstance(row, dict) else ""
        if not name:
            raise Refused(f"an interrupt row has no name: {row!r}")
        if name in seen:
            raise Refused(f"interrupt `{name}` is stated twice")
        seen.add(name)
        unknown = set(row) - {"name", "min_interarrival_us", "registers", "unproved"}
        if unknown:
            raise Refused(f"interrupt `{name}`: unknown field(s) {', '.join(sorted(unknown))}")
        if name not in irqs:
            raise Refused(
                f"interrupt `{name}` is stated but the log measured no handler for it "
                f"(`{MARKER}\tirq\t{name}\t<min>\t<max>\t<iterations>`)"
            )
        handler_us = us_up(irqs[name]["max_cycles"], clock_hz)
        reason = str(row.get("unproved", "")).strip()
        has_rate = "min_interarrival_us" in row
        if reason and has_rate:
            raise Refused(
                f"interrupt `{name}` states a `min_interarrival_us` and is marked `unproved`; "
                "it is one or the other"
            )
        if reason:
            rows.append({"name": name, "handler_us": handler_us, "unproved": reason})
            unproved.append(name)
            continue
        if not has_rate:
            raise Refused(
                f"interrupt `{name}` states no `min_interarrival_us`; state it with the "
                "`registers` that enforce it, or mark the row `unproved` with a reason"
            )
        mia = row["min_interarrival_us"]
        if not isinstance(mia, int) or isinstance(mia, bool) or mia <= 0:
            raise Refused(f"interrupt `{name}`: `min_interarrival_us` is a positive integer")
        regs = row.get("registers")
        if (
            not isinstance(regs, list)
            or not regs
            or not all(isinstance(r, str) and r.strip() for r in regs)
        ):
            raise Refused(
                f"interrupt `{name}` states `min_interarrival_us = {mia}` but names no "
                "coalescing register that enforces it (`registers`); a spacing nothing "
                "enforces is not a bound — name the registers or mark the row `unproved`"
            )
        rows.append(
            {"name": name, "handler_us": handler_us, "min_interarrival_us": mia,
             "registers": regs}
        )
    extra = sorted(set(irqs) - seen)
    if extra:
        raise Refused(
            f"the log measured interrupt handler(s) {', '.join(extra)} the run record does not "
            "state; state each source's spacing, or mark it `unproved`"
        )
    return rows, unproved


def ns_up(cycles, clock_hz):
    """Cycles to whole nanoseconds, rounded up."""
    return -(-cycles * 1_000_000_000 // clock_hz)


def chores_line(rows, clock_hz):
    """`[pass_chores]` from `{(entries, capacity): stats}`: a line
    `base + per_entry * e + per_slot * c` at or above every row's maximum.

    The base is the greatest maximum among the rows of least capacity (then
    fewest entries); each slot is charged what the worst row needs above that
    base, spread over its capacity, and entries are charged nothing apart from
    their slots. That over-charges an executor with many free slots, never
    under-charges a row the run measured, and claims nothing past the largest
    shape measured."""
    pts = sorted((c, e, ns_up(v["max_cycles"], clock_hz)) for (e, c), v in rows.items())
    c0, e0, _ = pts[0]
    base = max(y for c, e, y in pts if (c, e) == (c0, e0))
    per_slot = 0
    for c, e, y in pts:
        if y > base:
            if c == 0:
                base = y
            else:
                per_slot = max(per_slot, -(-(y - base) // c))
    # A raised base may have left an earlier slot rate higher than it needs;
    # it still bounds every row, which is all the line promises.
    return {
        "base_ns": base,
        "per_entry_ns": 0,
        "per_slot_ns": per_slot,
        "measured_entries": max(e for c, e, y in pts),
        "measured_capacity": max(c for c, e, y in pts),
    }


def us_up(cycles, clock_hz):
    """Cycles to whole microseconds, rounded up (never optimistic)."""
    return -(-cycles * 1_000_000 // clock_hz)


def toml_str(s):
    # A JSON string is a TOML basic string for every value written here.
    return json.dumps(s, ensure_ascii=False)


def build(conditions, terms, record, name):
    """`(profile_toml, run_json)`, or `Refused`."""
    missing = [f for f in RUN_FIELDS if not str(record.get(f, "")).strip()]
    if missing:
        raise Refused(f"the run record has no {', '.join(missing)}")
    if record["runner"] not in ("hardware", "emulator"):
        raise Refused(f"runner `{record['runner']}`: write `hardware` or `emulator`")
    if record["runner"] == "emulator":
        raise Refused(
            "the run was on an emulator; its timing is the emulator's, not the board's, "
            "so it is not a measured fact about the board (measure on the board, or state "
            "the facts by hand with `source = \"stated\"`)"
        )
    if conditions.get("counter_valid") != "1":
        raise Refused("the cycle counter did not advance (`counter_valid` is not 1)")
    if conditions.get("wrap_safe") == "0":
        raise Refused(
            "a reading is past half the counter's wrap (`wrap_safe 0`): a bracket longer "
            "than one wrap reads as a short one, so the readings are not trusted"
        )
    try:
        clock_hz = int(conditions.get("clock_hz", ""))
    except ValueError:
        clock_hz = 0
    if clock_hz <= 0:
        raise Refused("no clock rate: cycles convert to microseconds only through one")
    shapes = terms.get("shapes", {})
    plain = {t: v for t, v in terms.items() if t not in ("shapes", "irqs")}
    irq_rows, unproved = interrupt_rows(record.get("interrupts"), terms.get("irqs", {}), clock_hz)
    if not plain and "pass_chores" not in shapes:
        raise Refused("the log measured no term")

    lines = [
        f"[timing.profiles.{toml_str(name)}]",
        f"board = {toml_str(record['board'])}",
        'source = "measured"',
        f"run = {toml_str(record['run'])}",
    ]
    if "tick_us" in conditions:
        lines.append(f"tick_us = {int(conditions['tick_us'])}")
    for t in TERMS:
        if t in plain:
            lines.append(f"{t}_us = {us_up(plain[t]['max_cycles'], clock_hz)}")
    if irq_rows == []:
        lines.append("interrupts = []")
    for row in irq_rows or []:
        if "unproved" in row:
            lines.append(
                f"# interrupt {toml_str(row['name'])} (handler_us = {row['handler_us']}) is "
                f"unproved: {row['unproved']}"
            )
    if unproved:
        lines.append(
            "# so this profile states no `interrupts`: interrupt interference is a gap"
        )
    if "pass_chores" in shapes:
        line = chores_line(shapes["pass_chores"], clock_hz)
        lines += ["", f"[timing.profiles.{toml_str(name)}.pass_chores]"]
        lines += [f"{k} = {v}" for k, v in line.items()]
    lines += [
        "",
        f"[timing.profiles.{toml_str(name)}.conditions]",
        'runner = "hardware"',
        f"commit = {toml_str(record['commit'])}",
        f"build = {toml_str(record['build'])}",
        f"load = {toml_str(record['load'])}",
    ]
    for key in ("kernel", "cpu"):
        if key in conditions:
            lines.append(f"{key} = {toml_str(conditions[key])}")
    lines.append(f"clock_hz = {clock_hz}")
    if irq_rows and not unproved:
        for row in irq_rows:
            lines += [
                "",
                f"[[timing.profiles.{toml_str(name)}.interrupts]]",
                "# min_interarrival_us enforced by: " + "; ".join(row["registers"]),
                f"name = {toml_str(row['name'])}",
                f"handler_us = {row['handler_us']}",
                f"min_interarrival_us = {row['min_interarrival_us']}",
            ]
    profile = "\n".join(lines) + "\n"

    run = {
        "schema": RUN_SCHEMA,
        "run": record["run"],
        "board": record["board"],
        "runner": record["runner"],
        "commit": record["commit"],
        "build": record["build"],
        "load": record["load"],
        "conditions": conditions,
        "terms": plain,
    }
    if irq_rows is not None:
        run["interrupts"] = [
            dict(row, **{k: v for k, v in terms["irqs"][row["name"]].items()})
            for row in irq_rows
        ]
    if shapes:
        run["shapes"] = {
            t: [dict(zip(SHAPE_KEYS[t], at), **v) for at, v in sorted(rows.items())]
            for t, rows in sorted(shapes.items())
        }
    return profile, json.dumps(run, indent=2, sort_keys=True) + "\n"


def convert(log_path, record_path, name, out_toml, out_json):
    with open(log_path, encoding="utf-8", errors="replace") as f:
        conditions, terms = parse(f.read())
    with open(record_path, encoding="utf-8") as f:
        record = json.load(f)
    profile, run = build(conditions, terms, record, name)
    for path, body in ((out_toml, profile), (out_json, run)):
        d = os.path.dirname(os.path.abspath(path))
        os.makedirs(d, exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(body)


SAMPLE_LOG = "\n".join(
    [
        "boot banner, prose for a human",
        f"{MARKER}\tcondition\tcpu\tcortex-m3",
        f"{MARKER}\tcondition\tclock_hz\t25000000",
        f"{MARKER}\tcondition\tkernel\tFreeRTOS 10.6.2, configTICK_RATE_HZ=1000",
        f"{MARKER}\tcondition\tcounter_valid\t1",
        f"{MARKER}\tcondition\ttick_us\t1000",
        f"{MARKER}\tterm\trelease\t80\t101\t1000",
        f"{MARKER}\tterm\tcontext_switch\t50\t75\t1000",
        f"{MARKER}\tterm\tinterrupt\t12\t25\t1000",
        "done",
    ]
)
SAMPLE_RECORD = {
    "run": "an385-2026-12-13-a",
    "board": "mps2-an385",
    "runner": "hardware",
    "commit": "c0ffee",
    "build": "release",
    "load": "the suite alone",
}


def self_test(quiet=False):
    failed = 0
    checks = 0

    def check(cond, what):
        nonlocal failed, checks
        checks += 1
        if not cond:
            failed += 1
            sys.stderr.write(f"self-test: FAIL: {what}\n")

    def refused(log, record, what):
        try:
            build(*parse(log), record, "p")
        except Refused:
            check(True, what)
            return
        check(False, f"must refuse: {what}")

    # The golden profile: what this script writes for the sample, byte for byte.
    profile, run = build(*parse(SAMPLE_LOG), SAMPLE_RECORD, "an385-measured")
    with open(GOLDEN, encoding="utf-8") as f:
        check(profile == f.read(), f"output differs from {GOLDEN}")
    # 101 cycles at 25 MHz is 4.04 us: up, to 5, never 4.
    check("release_us = 5\n" in profile, "the maximum rounds up")
    check("context_switch_us = 3\n" in profile, "75 cycles is 3 us exactly")
    check("scheduling_us" not in profile, "an unmeasured term stays absent")
    r = json.loads(run)
    check(r["terms"]["release"]["min_cycles"] == 80, "the run keeps the spread")
    # The monitor check is a profile term like the kernel's: 250 cycles at
    # 25 MHz is 10 us.
    with_check = SAMPLE_LOG.replace(
        "done", f"{MARKER}\tterm\tmonitor_check\t200\t250\t1000\ndone"
    )
    profile_c, _ = build(*parse(with_check), SAMPLE_RECORD, "c")
    check("monitor_check_us = 10\n" in profile_c, "the monitor check is a measured term")

    refused(SAMPLE_LOG, dict(SAMPLE_RECORD, runner="emulator"), "an emulator run")
    refused(SAMPLE_LOG.replace("counter_valid\t1", "counter_valid\t0"), SAMPLE_RECORD,
            "a dead counter")
    refused(SAMPLE_LOG.replace("clock_hz\t25000000", "clock_hz\t0"), SAMPLE_RECORD,
            "no clock rate")
    refused(SAMPLE_LOG + f"\n{MARKER}\tcondition\twrap_safe\t0", SAMPLE_RECORD,
            "a reading near the counter's wrap")
    refused("\n".join(l for l in SAMPLE_LOG.splitlines() if "\tterm\t" not in l),
            SAMPLE_RECORD, "no measured term")
    for f in RUN_FIELDS:
        refused(SAMPLE_LOG, {k: v for k, v in SAMPLE_RECORD.items() if k != f},
                f"a run record without `{f}`")
    refused(SAMPLE_LOG + f"\n{MARKER}\tterm\tcache_flush\t1\t2\t3", SAMPLE_RECORD,
            "an unknown term")
    refused(SAMPLE_LOG + f"\n{MARKER}\tterm\trelease\t1\t2\t3", SAMPLE_RECORD,
            "a term measured twice")
    refused(SAMPLE_LOG.replace("\t80\t101\t", "\t101\t80\t"), SAMPLE_RECORD,
            "max below min")

    # The executor probe's shape lines (#7830): 1 GHz counter, so cycles are ns.
    probe_log = "\n".join([
        f"{MARKER}\tcondition\tclock_hz\t1000000000",
        f"{MARKER}\tcondition\tcounter_valid\t1",
        f"{MARKER}\tcondition\tcounter_bits\t64",
        f"{MARKER}\tcondition\twrap_safe\t1",
        f"{MARKER}\tterm\tmonitor_check\t300\t2500\t900",
        f"{MARKER}\tshape\tmonitor_check\t0\t300\t400\t300",
        f"{MARKER}\tshape\tmonitor_check\t4\t900\t2500\t600",
        f"{MARKER}\tshape\tpass_chores\t2\t4\t1000\t3000\t500",
        f"{MARKER}\tshape\tpass_chores\t6\t16\t2000\t7001\t500",
    ])
    profile_p, run_p = build(*parse(probe_log), SAMPLE_RECORD, "probe")
    if os.environ.get("NROS_TIMING_WRITE_GOLDEN") == "1":
        with open(GOLDEN_PROBE, "w", encoding="utf-8") as f:
            f.write(profile_p)
    with open(GOLDEN_PROBE, encoding="utf-8") as f:
        check(profile_p == f.read(), f"output differs from {GOLDEN_PROBE}")
    check("monitor_check_us = 3\n" in profile_p, "2500 ns of monitor check is 3 us, up")
    check("[timing.profiles.\"probe\".pass_chores]\nbase_ns = 3000\n" in profile_p,
          "the chores base is the smallest shape's maximum")
    # (7001 - 3000) / 16 = 250.06, up to 251: 3000 + 251 * 16 = 7016 >= 7001.
    check("per_slot_ns = 251\n" in profile_p, "the slot rate bounds the larger shape")
    check("measured_entries = 6\nmeasured_capacity = 16\n" in profile_p,
          "the line claims only up to the largest shape measured")
    rp = json.loads(run_p)
    check(rp["shapes"]["monitor_check"][1] == {"rows": 4, "min_cycles": 900,
          "max_cycles": 2500, "iterations": 600}, "the run keeps each row count")
    for (e, c), v in parse(probe_log)[1]["shapes"]["pass_chores"].items():
        line = chores_line(parse(probe_log)[1]["shapes"]["pass_chores"], 1_000_000_000)
        bound = line["base_ns"] + line["per_entry_ns"] * e + line["per_slot_ns"] * c
        check(bound >= v["max_cycles"], f"the line bounds the row at ({e}, {c})")
    refused(probe_log + f"\n{MARKER}\tshape\tpass_chores\t2\t4\t1\t2\t3", SAMPLE_RECORD,
            "a shape measured twice")
    refused(probe_log + f"\n{MARKER}\tshape\tpass_chores\t2\t1\t2\t3", SAMPLE_RECORD,
            "a chores row without its capacity")
    refused(probe_log + f"\n{MARKER}\tshape\tidle_poll\t1\t1\t2\t3", SAMPLE_RECORD,
            "an unknown shape")

    # The bounded-chain fixture's `linux-1khz`, as a 100 MHz run writes it:
    # 1 us is 100 cycles, so each maximum is the stated figure exactly.
    bounded_log = "\n".join([
        f"{MARKER}\tcondition\tcpu\tx86_64",
        f"{MARKER}\tcondition\tclock_hz\t100000000",
        f"{MARKER}\tcondition\tcounter_valid\t1",
        f"{MARKER}\tcondition\tcounter_bits\t64",
        f"{MARKER}\tcondition\twrap_safe\t1",
        f"{MARKER}\tcondition\ttick_us\t1000",
        f"{MARKER}\tterm\trelease\t300\t400\t1000",
        f"{MARKER}\tterm\tscheduling\t150\t200\t1000",
        f"{MARKER}\tterm\tcontext_switch\t250\t300\t1000",
        f"{MARKER}\tterm\ttick_handler\t120\t200\t1000",
        f"{MARKER}\tterm\tinterrupt\t60\t100\t1000",
        f"{MARKER}\tterm\tcrpd\t400\t500\t1000",
        f"{MARKER}\tterm\tidle_poll\t150\t200\t1000",
        f"{MARKER}\tterm\tmonitor_check\t250\t300\t1000",
        f"{MARKER}\tshape\tpass_chores\t64\t64\t500\t600\t1000",
    ])
    bounded_record = dict(SAMPLE_RECORD, run="bounded-synthetic", board="linux",
                          load="the bounded-chain fixture's synthetic run", interrupts=[])
    profile_b, run_b = build(*parse(bounded_log), bounded_record, "linux-measured")
    if os.environ.get("NROS_TIMING_WRITE_GOLDEN") == "1":
        with open(GOLDEN_BOUNDED, "w", encoding="utf-8") as f:
            f.write(profile_b)
    with open(GOLDEN_BOUNDED, encoding="utf-8") as f:
        check(profile_b == f.read(), f"output differs from {GOLDEN_BOUNDED}")
    check("idle_poll_us = 2\n" in profile_b, "idle_poll is a measured term")
    check("interrupts = []\n" in profile_b, "a stated empty interrupt list is written")
    # 201 cycles at 100 MHz is 2.01 us: up, to 3.
    check("idle_poll_us = 3\n" in build(*parse(bounded_log.replace(
        "idle_poll\t150\t200", "idle_poll\t150\t201")), bounded_record, "x")[0],
        "idle_poll rounds up")
    check(json.loads(run_b)["interrupts"] == [], "the run keeps the stated empty list")

    # Interrupt rows: measured handler, stated spacing with its registers.
    irq_log = bounded_log + "\n" + "\n".join([
        f"{MARKER}\tirq\teth-rx\t300\t550\t1000",
        f"{MARKER}\tirq\tcan0\t100\t200\t1000",
    ])
    eth = {"name": "eth-rx", "min_interarrival_us": 100,
           "registers": ["ENET_RCMR = 0x8064: 1 frame per 100 us"]}
    can = {"name": "can0", "min_interarrival_us": 50, "registers": ["CAN_IMASK"]}
    profile_i, run_i = build(*parse(irq_log), dict(bounded_record, interrupts=[eth, can]), "i")
    check('[[timing.profiles."i".interrupts]]\n# min_interarrival_us enforced by: '
          'ENET_RCMR = 0x8064: 1 frame per 100 us\nname = "eth-rx"\nhandler_us = 6\n'
          'min_interarrival_us = 100\n' in profile_i, "a proved row is written, handler up")
    check("interrupts = []" not in profile_i, "a stated row is not an empty list")
    ri = json.loads(run_i)["interrupts"]
    check(ri[0]["max_cycles"] == 550 and ri[0]["registers"] == eth["registers"],
          "the run keeps each row's measurement and registers")
    # One unproved row: the profile states no `interrupts` at all (a gap).
    profile_u, run_u = build(*parse(irq_log), dict(bounded_record, interrupts=[
        eth, {"name": "can0", "unproved": "no coalescing time threshold programmed"}]), "u")
    check("interrupts" not in "\n".join(
        l for l in profile_u.splitlines() if not l.startswith("#")),
        "an unproved row leaves the profile with no interrupts key")
    check("unproved: no coalescing time threshold programmed" in profile_u,
          "the profile says which row is unproved")
    check(json.loads(run_u)["interrupts"][1]["unproved"], "the run keeps the unproved row")

    def irq_refused(log, rows, what):
        rec = dict(bounded_record)
        if rows is None:
            rec.pop("interrupts")
        else:
            rec["interrupts"] = rows
        refused(log, rec, what)

    irq_refused(irq_log, None, "a measured handler with no stated row at all")
    irq_refused(irq_log, [eth], "a measured handler the record does not state")
    irq_refused(bounded_log, [eth], "a stated row with no measured handler")
    irq_refused(irq_log, [eth, dict(can, registers=[])],
                "a spacing that names no coalescing register")
    irq_refused(irq_log, [eth, {k: v for k, v in can.items() if k != "registers"}],
                "a spacing without `registers`")
    irq_refused(irq_log, [eth, {"name": "can0", "registers": ["X"]}],
                "a row with neither a spacing nor `unproved`")
    irq_refused(irq_log, [eth, dict(can, unproved="why")], "a row both proved and unproved")
    irq_refused(irq_log, [eth, dict(can, min_interarrival_us=0)], "a zero spacing")
    irq_refused(irq_log, [eth, can, can], "a row stated twice")
    refused(irq_log + f"\n{MARKER}\tirq\tcan0\t1\t2\t3", dict(bounded_record, interrupts=[eth, can]),
            "a handler measured twice")
    # The WCET writer's lines share the log and are left to it.
    check(parse(bounded_log + f"\n{MARKER}\twcet\tcold\tcallback\t/n/p\t1\t2\t3\t1")[1]
          == parse(bounded_log)[1], "the WCET writer's lines are not this writer's")

    # A refused run writes nothing.
    with tempfile.TemporaryDirectory() as d:
        log = os.path.join(d, "log")
        rec = os.path.join(d, "rec.json")
        with open(log, "w") as f:
            f.write(SAMPLE_LOG)
        with open(rec, "w") as f:
            json.dump(dict(SAMPLE_RECORD, runner="emulator"), f)
        try:
            convert(log, rec, "p", os.path.join(d, "o.toml"), os.path.join(d, "o.json"))
            check(False, "convert must refuse an emulator run")
        except Refused:
            pass
        check(sorted(os.listdir(d)) == ["log", "rec.json"], "a refused run writes nothing")

    if failed:
        sys.stderr.write(f"timing-log-to-profile self-test: {failed} failed\n")
        return 1
    if not quiet:
        print(f"timing-log-to-profile self-test: OK ({checks} checks)")
    return 0


def main(argv):
    if argv[1:] == ["--self-test"]:
        return self_test()
    # Always, not only behind the flag: a refusal nobody exercises decays into
    # a comment, and a writer whose refusals rotted would turn an emulator run
    # into a measured profile.
    if self_test(quiet=True) != 0:
        sys.stderr.write("timing-log-to-profile: the self-test failed; refusing to write\n")
        return 1
    if len(argv) != 6:
        sys.stderr.write((__doc__ or "").split("Usage:")[-1])
        return 2
    try:
        convert(*argv[1:])
    except Refused as e:
        sys.stderr.write(f"timing-log-to-profile: refused, nothing written: {e}\n")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

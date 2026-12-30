#!/usr/bin/env python3
"""Write an image's measured WCET profile from probe logs (RFC-0078, RFC-0151 D9).

`timing-log-to-profile.py` writes the board's `[timing.profiles.<name>]`: the
kernel's and the executor's overheads. The response-time analysis also needs
what each CALLBACK costs, and each node's pass-tail pieces; without those no
callback gets an answer, whatever else is measured. This script writes that
half, a `[wcet.profiles.<name>]` table for `system.toml`, in the shape
`nros_orchestration_ir::wcet::WcetProfile` reads.

It is its own script, not a mode of the timing writer, because its output is a
different table with a different reader, and because the two usually come from
different images: the timing suite is a bench image, the WCET probe runs in
the application. Both print `NROS_TIMING_V1` lines and share the `condition`
lines, so one log may feed both; each writer reads its own line kinds and
leaves the other's.

# Runs

One profile is written from one or more RUNS, each a log and the run record
the harness wrote for it. A board measures cold and warm in separate runs: a
cold sample needs the L1 instruction and data caches invalidated before it,
and doing that disturbs the warm runs. The runs are merged per entry (min of
minima, max of maxima, iterations added), and every run must agree on the
CPU, the clock, the counter width, the commit and the build.

# Log lines (tab-separated)

    NROS_TIMING_V1  condition  <key>  <value>      (the timing writer's keys)

The WCET writer needs `cpu`, `clock_hz`, `counter_bits` (the cycle counter's
width: 32 for a PMU CCNT or DWT CYCCNT, 64 for a 64-bit one) and
`counter_valid`. `counter_valid 1` means the probe cross-checked the cycle
counter against a SECOND counter at their exact ratio (on the S32Z's
Cortex-R52, PMCCNTR against CNTPCT) and saw both advance: it proves the
counter runs and is scaled as `clock_hz` says. It does not prove the crystal
is accurate, since both counters may share one; the crystal's accuracy is a
clock and drift fact of the board, carried there, not by this flag.
`wrap_safe 0` is refused as the timing writer refuses it.

Each measurement is either raw, one line per run of the code:

    NROS_TIMING_V1  sample  <cache>  callback  <fqn>  <start>  <end>  <span_us>
    NROS_TIMING_V1  sample  <cache>  piece  <node_fqn>  <piece>  <start>  <end>  <span_us>

or aggregated by the probe, one line per (cache, entry):

    NROS_TIMING_V1  wcet  <cache>  callback  <fqn>  <min_cycles>  <max_cycles>  <iterations>  <max_span_us>
    NROS_TIMING_V1  wcet  <cache>  piece  <node_fqn>  <piece>  <min_cycles>  <max_cycles>  <iterations>  <max_span_us>

  * `<cache>` is `cold` or `warm`: whether the run began with the caches (and
    branch predictor) cold, invalidated before it, or as the previous run left
    them. Every line states it.
  * `<fqn>` is the boundary key `<node_fqn>/<path_name>` (`/bounded/on_tick`);
    `<node_fqn>` a node's FQN (`/bounded`); `<piece>` one of `tick`,
    `parameters`, `lifecycle`.
  * `<start>`/`<end>` are the raw counter readings around ONE run. The writer
    takes `(end - start) mod 2^counter_bits`, so a counter that wrapped once
    inside a run still reads right.
  * `<span_us>` is the same run's elapsed time on an independent clock (the
    kernel tick or a microsecond timer), rounded UP to that clock's next whole
    tick, so it is never below the true span. `<max_span_us>` is the largest
    over the aggregated runs. Required when `counter_bits < 64`.

# What it writes

Per entry, from its COLD runs: `min_observed_cycles`, `max_observed_cycles`
and `iterations`. Warm runs never reach the profile; they go to the run JSON
beside the cold ones.

The bound is the cold maximum inflated by the profile's `margin_percent`,
which the reader applies (`WcetProfile::bound_cycles`) and reads as MEASURED
evidence. The writer never emits `bound_cycles`: the reader counts a bare
`bound_cycles` as a declaration, and a high-water mark is not one. The margin
is a choice somebody made, not a measurement, so it has no default: it is the
required `--margin-percent` argument, and the run records name who chose it
and why (`margin_by`, `margin_reason`). The profile's `source` names every
contributing run id (`measured runs <id>, <id>`), and the run JSON's `runs`
table is keyed by those same ids, each carrying the margin's percent, author
and reason: one lookup from the profile to why its margin is what it is.

`suspension` (whether the code waits mid-run) is not something a cycle count
shows, so it is STATED in the run records; an entry no record states gets
none, which the analysis reports as a gap.

The profile's header: `cpu` and `clock_hz` from the logs, `profile` = the
records' `build`, `measured_at_commit` = their `commit`,
`counter_valid = true`, `source = "measured runs <run>, ..."`, and `coverage`
naming each run, its cache state and its isolation.

# Isolation

A bracket around a callback measures everything that ran inside it. On a
preemptive kernel that includes the transport task and interrupts, so a span
measured under load is a response time, not an execution time, and the
analysis would charge that interference twice: once inside the WCET, once
where it charges preemption and interrupts itself. So every run record states
its isolation:

    "isolation": {"conditions": "backend idle, no traffic; irqs masked",
                  "preemptible": false}

`preemptible: true` (anything could preempt the measured code) is refused,
unless the operator passes `--accept-interference`: the spans are then taken
as upper bounds that INCLUDE interference, which is safe but pessimistic, and
the profile's `source` and `coverage` say so.

# Run record (JSON, written by the harness that launched the run)

    {"run": "...", "runner": "hardware" | "emulator", "commit": "...",
     "build": "release",
     "isolation": {"conditions": "...", "preemptible": false},
     "margin_by": "who chose the margin",                  # in one record at least
     "margin_reason": "why this margin",
     "suspension": {                                       # optional
       "boundaries": {"/bounded/on_tick": "none"},
       "pieces": {"/bounded": {"tick": "none", "parameters": {"s_us": 40}}}
     }}

Suspension values: `"none"`, `"unbounded"` or `{"s_us": N}`. Two records
that state one entry's suspension differently, or the margin's author or
reason differently, are refused.

# What it refuses, writing nothing

  * **No clock rate** (`clock_hz` missing or 0): cycles become time only
    through one.
  * **A counter not cross-checked** (`counter_valid` other than 1).
  * **No `cpu`**, no `counter_bits`, or `wrap_safe 0`.
  * **Cold and warm mixed**: a line that does not say which it is; an entry
    with warm runs and no cold one in ANY run (its warm maximum is no base);
    an entry whose warm maximum is above its cold one (the "cold" runs were
    not the worst case); the same (cache, entry) both sampled and aggregated,
    or aggregated twice, in one log.
  * **A span past the wrap**: a run whose `span_us` reaches one wrap of the
    counter (`2^counter_bits / clock_hz`), where `(end - start) mod 2^bits`
    could be short by any number of wraps; a narrow counter with no span;
    a reading at or above `2^counter_bits`; and a cycle count above what the
    span allows (the counter and the independent clock disagree).
  * **No margin**: no `--margin-percent`, a negative or non-finite one, or no
    record stating `margin_by` and `margin_reason`.
  * **No isolation**, or a preemptible run without `--accept-interference`.
  * **Runs that disagree** on the CPU, clock, counter width, commit or build.
  * **An emulator run**, a build other than `release`, a malformed key, an
    unknown piece, a bad suspension, or logs that measured nothing.

Usage:
    wcet-log-to-profile.py --margin-percent P [--accept-interference] \\
        PROFILE_NAME OUT_TOML OUT_RUN_JSON LOG RUN_RECORD [LOG RUN_RECORD ...]
    wcet-log-to-profile.py --self-test
"""

import contextlib
import importlib.util
import io
import json
import math
import os
import sys
import tempfile

_HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location(
    "nros_timing_log_to_profile", os.path.join(_HERE, "timing-log-to-profile.py")
)
timing = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(timing)

MARKER = timing.MARKER
CONDITIONS = timing.CONDITIONS
toml_str = timing.toml_str
RUN_SCHEMA = "nros.wcet.run/2"
CACHES = ("cold", "warm")
PIECES = ("tick", "parameters", "lifecycle")
RUN_FIELDS = ("run", "runner", "commit", "build")
# Every run must agree on these, or the runs are not of one profile.
SHARED_CONDITIONS = ("cpu", "clock_hz", "counter_bits")
SHARED_RECORD = ("commit", "build")
# The timing writer's line kinds: one log may carry both.
TIMING_KINDS = ("term", "shape", "irq")

# The profile the self-test writes for the bounded-chain fixture's stated
# `x86-100mhz`, parsed by `nros-orchestration-ir`'s `wcet` test and spliced
# into the fixture by `nros-cli-core`'s `chain_merges_analysis`, so the
# writer, the reader and the analysis cannot drift apart.
GOLDEN = os.path.join(
    _HERE, "..", "..", "packages", "core", "nros-orchestration-ir", "tests", "data",
    "wcet-profile-measured-bounded.toml",
)


class Refused(Exception):
    """The runs cannot become a measured WCET profile; nothing is written."""


def boundary_key_ok(key):
    """The reader's rule: `<node_fqn>/<path_name>`, node a ROS FQN."""
    if "/" not in key:
        return False
    node, path = key.rsplit("/", 1)
    return node.startswith("/") and node != "/" and bool(path)


def node_ok(node):
    return node.startswith("/") and len(node) > 1 and not node.endswith("/")


def parse(text):
    """`(conditions, entries)` from a probe log. `entries` maps
    `(cache, entry)` to `{"form": "sample" | "wcet", ...}`, where `entry` is
    `("callback", fqn)` or `("piece", node, piece)`. Samples stay raw here;
    `build` turns them into cycles once it knows the counter."""
    conditions = {}
    entries = {}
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
            continue
        if kind in TIMING_KINDS:
            continue
        if kind not in ("sample", "wcet"):
            raise Refused(f"line {lineno}: unknown `{MARKER}` line: {raw!r}")
        cache = fields[2] if len(fields) > 2 else ""
        if cache not in CACHES:
            raise Refused(
                f"line {lineno}: every measurement states `cold` or `warm` (got {cache!r}); "
                "a bound is the cold maximum, so runs of unstated cache state cannot be "
                f"mixed into it: {raw!r}"
            )
        what = fields[3] if len(fields) > 3 else ""
        if what == "callback":
            key_len = 1
            entry = ("callback", fields[4] if len(fields) > 4 else "")
            if not boundary_key_ok(entry[1]):
                raise Refused(
                    f"line {lineno}: `{entry[1]}` is not a boundary key `<node_fqn>/<path>`"
                )
        elif what == "piece":
            key_len = 2
            entry = ("piece", *(fields[4:6] if len(fields) > 5 else ("", "")))
            if not node_ok(entry[1]):
                raise Refused(f"line {lineno}: `{entry[1]}` is not a node FQN")
            if entry[2] not in PIECES:
                raise Refused(
                    f"line {lineno}: piece `{entry[2]}` is not one of {', '.join(PIECES)}"
                )
        else:
            raise Refused(f"line {lineno}: a measurement is of a `callback` or a `piece`: {raw!r}")
        nums_at = 4 + key_len
        want = 3 if kind == "sample" else 4
        if len(fields) != nums_at + want:
            raise Refused(f"line {lineno}: not a `{kind}` line: {raw!r}")
        try:
            nums = [int(v) for v in fields[nums_at:]]
        except ValueError:
            raise Refused(f"line {lineno}: readings are integers: {raw!r}")
        if min(nums) < 0:
            raise Refused(f"line {lineno}: readings are not negative: {raw!r}")
        slot = (cache, entry)
        have = entries.get(slot)
        if have is not None and (have["form"] != kind or kind == "wcet"):
            raise Refused(
                f"line {lineno}: {cache} {describe(entry)} is measured twice "
                f"({have['form']} and {kind})"
            )
        if kind == "sample":
            if have is None:
                have = entries[slot] = {"form": "sample", "samples": [], "lines": []}
            have["samples"].append(tuple(nums))
            have["lines"].append(lineno)
        else:
            mn, mx, it, span = nums
            if it <= 0 or mx < mn:
                raise Refused(f"line {lineno}: min <= max and iterations > 0: {raw!r}")
            entries[slot] = {"form": "wcet", "min": mn, "max": mx, "iterations": it,
                             "span_us": span, "line": lineno}
    return conditions, entries


def describe(entry):
    return f"callback `{entry[1]}`" if entry[0] == "callback" else (
        f"piece `{entry[1]}` {entry[2]}")


def counter(conditions):
    """`(clock_hz, bits)`, or `Refused`."""
    if conditions.get("counter_valid") != "1":
        raise Refused(
            "the cycle counter was not cross-checked (`counter_valid` is not 1): the probe "
            "must check it against a second counter at their exact ratio and see both "
            "advance, or a dead or mis-scaled counter reads as a fast callback"
        )
    if conditions.get("wrap_safe") == "0":
        raise Refused("a reading is past half the counter's wrap (`wrap_safe 0`)")
    try:
        clock_hz = int(conditions.get("clock_hz", ""))
    except ValueError:
        clock_hz = 0
    if clock_hz <= 0:
        raise Refused(
            "no clock rate (`clock_hz`): cycles become time only through one, and a "
            "plausible rate would manufacture the bound"
        )
    try:
        bits = int(conditions.get("counter_bits", ""))
    except ValueError:
        bits = 0
    if not 1 <= bits <= 64:
        raise Refused(
            "no counter width (`counter_bits`): a difference of two readings is taken "
            "modulo the counter's wrap, so the wrap must be stated"
        )
    if not conditions.get("cpu", "").strip():
        raise Refused("no `cpu`: a WCET belongs to the CPU it was measured on")
    return clock_hz, bits


def cycles_in(span_us, clock_hz):
    """The most cycles an independent span of `span_us` (rounded up) allows."""
    return span_us * clock_hz // 1_000_000


def stats(cache, entry, m, clock_hz, bits):
    """`{min_cycles, max_cycles, iterations}` of one (cache, entry), with the
    wrap and the cross-check applied."""
    wrap = 1 << bits
    narrow = bits < 64
    what = f"{cache} {describe(entry)}"

    def check_span(span_us, cyc, where):
        if span_us == 0 and narrow:
            raise Refused(
                f"{where}: {what} states no span on the independent clock; on a {bits}-bit "
                "counter only the span can rule out a run that wrapped it, so it is required"
            )
        if span_us * clock_hz >= wrap * 1_000_000:
            raise Refused(
                f"{where}: {what} spans {span_us} us, at least one wrap of the "
                f"{bits}-bit counter ({wrap} cycles at {clock_hz} Hz): its difference could "
                "be short by whole wraps, so it is not trusted"
            )
        if cyc > cycles_in(span_us, clock_hz):
            raise Refused(
                f"{where}: {what} reads {cyc} cycles in {span_us} us, more than the "
                f"{cycles_in(span_us, clock_hz)} the independent clock allows: the counter "
                "and the clock disagree"
            )

    if m["form"] == "wcet":
        where = f"line {m['line']}"
        if m["max"] >= wrap:
            raise Refused(f"{where}: {what} reads {m['max']} cycles, past a {bits}-bit counter")
        if narrow or m["span_us"]:
            check_span(m["span_us"], m["max"], where)
        return {"min_cycles": m["min"], "max_cycles": m["max"], "iterations": m["iterations"]}
    deltas = []
    for (start, end, span_us), lineno in zip(m["samples"], m["lines"]):
        where = f"line {lineno}"
        if start >= wrap or end >= wrap:
            raise Refused(f"{where}: a reading of {what} is past a {bits}-bit counter")
        delta = (end - start) % wrap
        if narrow or span_us:
            check_span(span_us, delta, where)
        deltas.append(delta)
    return {"min_cycles": min(deltas), "max_cycles": max(deltas), "iterations": len(deltas)}


def suspension_toml(v, where):
    if v in ("none", "unbounded"):
        return toml_str(v)
    if isinstance(v, dict) and set(v) == {"s_us"} and isinstance(v["s_us"], int) \
            and not isinstance(v["s_us"], bool) and v["s_us"] >= 0:
        return f"{{ s_us = {v['s_us']} }}"
    raise Refused(f"{where}: suspension is \"none\", \"unbounded\" or {{\"s_us\": N}}, not {v!r}")


def merged_suspension(records, entry):
    """The suspension the records state for `entry`, as TOML, or `None`."""
    found = {}
    for rec in records:
        s = rec.get("suspension") or {}
        if not isinstance(s, dict) or set(s) - {"boundaries", "pieces"}:
            raise Refused(f"run `{rec['run']}`: `suspension` has `boundaries` and `pieces` only")
        if entry[0] == "callback":
            v = (s.get("boundaries") or {}).get(entry[1])
        else:
            v = ((s.get("pieces") or {}).get(entry[1]) or {}).get(entry[2])
        if v is not None:
            found[rec["run"]] = suspension_toml(v, f"run `{rec['run']}`: {describe(entry)}")
    if len(set(found.values())) > 1:
        raise Refused(
            f"the runs state {describe(entry)}'s suspension differently: "
            + ", ".join(f"{r}: {v}" for r, v in sorted(found.items()))
        )
    return next(iter(found.values()), None)


def isolation(record, accept_interference):
    """`(conditions_text, preemptible)` of one run, or `Refused`."""
    iso = record.get("isolation")
    if not isinstance(iso, dict) or not str(iso.get("conditions", "")).strip() \
            or not isinstance(iso.get("preemptible"), bool) \
            or set(iso) - {"conditions", "preemptible"}:
        raise Refused(
            f"run `{record.get('run')}` states no isolation (`\"isolation\": {{\"conditions\": "
            "\"backend idle, no traffic; irqs masked\", \"preemptible\": false}`): a bracket "
            "measures everything that ran inside it, so a run under load measures response "
            "time, not execution time"
        )
    if iso["preemptible"] and not accept_interference:
        raise Refused(
            f"run `{record['run']}` was preemptible ({iso['conditions']}): its spans include "
            "preemption and interrupts, which the analysis charges separately, so they are "
            "not execution times; measure isolated, or pass `--accept-interference` to take "
            "them as upper bounds that include interference"
        )
    return iso["conditions"].strip(), iso["preemptible"]


def margin_statement(records):
    """`(by, reason)` from the records, or `Refused`."""
    stated = {}
    for rec in records:
        by, why = (str(rec.get(k, "")).strip() for k in ("margin_by", "margin_reason"))
        if by or why:
            if not (by and why):
                raise Refused(
                    f"run `{rec['run']}` states the margin's `margin_by` or `margin_reason` "
                    "without the other"
                )
            stated[rec["run"]] = (by, why)
    if not stated:
        raise Refused(
            "no run record says who chose the margin and why (`margin_by`, "
            "`margin_reason`): a margin is a choice, and the profile carries whose"
        )
    if len(set(stated.values())) > 1:
        raise Refused("the run records state the margin's author or reason differently")
    return next(iter(stated.values()))


def build(runs, name, margin_percent, accept_interference=False):
    """`(profile_toml, run_json)` from `runs`, a list of `(conditions,
    entries, record)`, or `Refused`. `margin_percent` has no default: `None`
    refuses."""
    if margin_percent is None:
        raise Refused(
            "no margin: the bound is the cold maximum plus a margin somebody chose, so "
            "`--margin-percent` is required (there is no default)"
        )
    if isinstance(margin_percent, bool) or not isinstance(margin_percent, (int, float)) \
            or not (math.isfinite(margin_percent) and margin_percent >= 0):
        raise Refused(f"margin {margin_percent!r}: a finite percentage, 0 or more")
    if not runs:
        raise Refused("no run")
    records = [r for _, _, r in runs]
    for rec in records:
        missing = [f for f in RUN_FIELDS if not str(rec.get(f, "")).strip()]
        if missing:
            raise Refused(f"a run record has no {', '.join(missing)}")
        if rec["runner"] != "hardware":
            raise Refused(
                f"run `{rec['run']}`: runner `{rec['runner']}`: a WCET is measured on the "
                "board (`hardware`); an emulator's cycles are the emulator's"
            )
        if rec["build"] != "release":
            raise Refused(
                f"run `{rec['run']}`: build `{rec['build']}`: a WCET profile is of the "
                "release build an image ships"
            )
    ids = [r["run"] for r in records]
    if len(set(ids)) != len(ids):
        raise Refused("two runs share one run id")
    for key in SHARED_RECORD:
        if len({r[key] for r in records}) > 1:
            raise Refused(
                f"the runs disagree on `{key}` ({', '.join(sorted({r[key] for r in records}))}): "
                "one profile is of one build of one commit"
            )
    for key in SHARED_CONDITIONS:
        seen = {c.get(key) for c, _, _ in runs}
        if len(seen) > 1:
            raise Refused(f"the runs disagree on `{key}` ({sorted(map(str, seen))})")
    margin_by, margin_reason = margin_statement(records)
    clock_hz, bits = None, None
    for conditions, _, rec in runs:
        try:
            clock_hz, bits = counter(conditions)
        except Refused as e:
            raise Refused(f"run `{rec['run']}`: {e}")
    if not any(entries for _, entries, _ in runs):
        raise Refused("the logs measured no callback and no piece")

    # Per run, then merged: the wrap and the cross-check apply to each run's
    # own readings.
    by_entry = {}
    run_rows = []
    for conditions, entries, rec in runs:
        iso_text, preemptible = isolation(rec, accept_interference)
        caches = sorted({cache for cache, _ in entries})
        run_rows.append({"run": rec["run"], "caches": caches, "isolation": iso_text,
                         "preemptible": preemptible, "conditions": conditions})
        for (cache, entry), m in entries.items():
            st = stats(cache, entry, m, clock_hz, bits)
            have = by_entry.setdefault(entry, {}).get(cache)
            if have is None:
                by_entry[entry][cache] = dict(st, runs=[rec["run"]])
            else:
                have["min_cycles"] = min(have["min_cycles"], st["min_cycles"])
                have["max_cycles"] = max(have["max_cycles"], st["max_cycles"])
                have["iterations"] += st["iterations"]
                have["runs"].append(rec["run"])
    for entry, caches in by_entry.items():
        if "cold" not in caches:
            raise Refused(
                f"{describe(entry)} has warm runs and no cold one in any run: the bound's "
                "base is the cold maximum, and a warm maximum is no base"
            )
        warm = caches.get("warm")
        if warm and warm["max_cycles"] > caches["cold"]["max_cycles"]:
            raise Refused(
                f"{describe(entry)}: a warm run ({warm['max_cycles']} cycles) took longer "
                f"than every cold one ({caches['cold']['max_cycles']}), so the cold runs were "
                "not the worst case and their maximum is no base"
            )

    interference = any(r["preemptible"] for r in run_rows)
    source = "measured runs " + ", ".join(ids)
    if interference:
        source += " (spans include interference, accepted as upper bounds)"
    coverage = "; ".join(
        f"run {r['run']} ({'/'.join(r['caches']) or 'no entries'}): {r['isolation']}"
        + (" [preemptible: spans include interference]" if r["preemptible"] else "")
        for r in run_rows
    )
    head = f"wcet.profiles.{toml_str(name)}"
    lines = [
        f"[{head}]",
        f"cpu = {toml_str(runs[0][0]['cpu'])}",
        f"clock_hz = {clock_hz}",
        f"profile = {toml_str(records[0]['build'])}",
        f"measured_at_commit = {toml_str(records[0]['commit'])}",
        "counter_valid = true",
        f"source = {toml_str(source)}",
        f"margin_percent = {float(margin_percent)!r}",
        f"coverage = {toml_str(coverage)}",
    ]
    unstated = []

    def entry_lines(table, entry):
        cold = by_entry[entry]["cold"]
        out = [
            "",
            f"[{table}]",
            f"min_observed_cycles = {cold['min_cycles']}",
            f"max_observed_cycles = {cold['max_cycles']}",
            f"iterations = {cold['iterations']}",
        ]
        susp = merged_suspension(records, entry)
        if susp is None:
            unstated.append(describe(entry))
        else:
            out.append(f"suspension = {susp}")
        return out

    for entry in sorted(e for e in by_entry if e[0] == "callback"):
        lines += entry_lines(f"{head}.boundaries.{toml_str(entry[1])}", entry)
    for entry in sorted(
        (e for e in by_entry if e[0] == "piece"), key=lambda e: (e[1], PIECES.index(e[2]))
    ):
        lines += entry_lines(f"{head}.pieces.{toml_str(entry[1])}.{entry[2]}", entry)
    profile = "\n".join(lines) + "\n"

    def row(entry):
        r = {"kind": entry[0]}
        if entry[0] == "callback":
            r["boundary"] = entry[1]
        else:
            r["node"], r["piece"] = entry[1], entry[2]
        r.update(by_entry[entry])
        return r

    # Keyed by the run ids the profile's `source` names, each carrying the
    # margin's who and why: a reviewer goes from the certificate's profile to
    # the margin's reason in one lookup.
    margin = {"percent": float(margin_percent), "by": margin_by, "reason": margin_reason}
    run = {
        "schema": RUN_SCHEMA,
        "commit": records[0]["commit"],
        "build": records[0]["build"],
        "interference_accepted": interference,
        "runs": {r.pop("run"): dict(r, margin=margin) for r in run_rows},
        "entries": [row(e) for e in sorted(by_entry)],
        "unstated_suspension": unstated,
    }
    return profile, json.dumps(run, indent=2, sort_keys=True) + "\n"


def profile_run_ids(profile):
    """The run ids a written profile's `source` names."""
    for line in profile.splitlines():
        if line.startswith("source = "):
            text = json.loads(line[len("source = "):])
            text = text.split(" (", 1)[0]
            assert text.startswith("measured runs "), text
            return text[len("measured runs "):].split(", ")
    return []


def convert(pairs, name, out_toml, out_json, margin_percent, accept_interference=False):
    """`pairs` is `[(log_path, record_path), ...]`."""
    runs = []
    for log_path, record_path in pairs:
        with open(log_path, encoding="utf-8", errors="replace") as f:
            try:
                conditions, entries = parse(f.read())
            except Refused as e:
                raise Refused(f"{log_path}: {e}")
        with open(record_path, encoding="utf-8") as f:
            runs.append((conditions, entries, json.load(f)))
    profile, run = build(runs, name, margin_percent, accept_interference)
    for path, body in ((out_toml, profile), (out_json, run)):
        os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(body)
    unstated = json.loads(run)["unstated_suspension"]
    if unstated:
        sys.stderr.write(
            "wcet-log-to-profile: no suspension stated for "
            + ", ".join(unstated)
            + "; the analysis reports each as a gap\n"
        )


# The bounded-chain fixture's `x86-100mhz` entries, as cold runs at 100 MHz:
# each cold maximum plus MARGIN is the fixture's stated bound (16 000 x 1.25 =
# 20 000), so the analysis on the written profile gives the fixture's own
# answer.
MARGIN = 25
BOUNDED = {
    ("callback", "/bounded/on_tick"): (8000, 16000),
    ("callback", "/bounded/tick_in"): (2000, 4000),
    ("callback", "/bounded/on_sample"): (20000, 40000),
    ("piece", "/bounded", "tick"): (500, 800),
    ("piece", "/bounded", "parameters"): (3000, 6400),
    ("piece", "/bounded", "lifecycle"): (3000, 6400),
}


def key_fields(entry):
    return "\t".join(entry)


def conditions_lines(counter_bits=32):
    return [
        "boot banner, prose for a human",
        f"{MARKER}\tcondition\tcpu\tx86_64",
        f"{MARKER}\tcondition\tclock_hz\t100000000",
        f"{MARKER}\tcondition\tcounter_valid\t1",
        f"{MARKER}\tcondition\tcounter_bits\t{counter_bits}",
    ]


def bounded_log(cache="cold", counter_bits=32):
    """The cold (or warm: half the cycles) run of every bounded entry."""
    out = conditions_lines(counter_bits)
    div = 1 if cache == "cold" else 2
    for entry, (mn, mx) in BOUNDED.items():
        mn, mx = mn // div, mx // div
        out.append(f"{MARKER}\twcet\t{cache}\t{key_fields(entry)}\t{mn}\t{mx}\t1000\t{mx // 100 + 1}")
    return "\n".join(out)


ISOLATED = {"conditions": "backend idle, no traffic; irqs masked", "preemptible": False}
BOUNDED_RECORD = {
    "run": "bounded-cold",
    "runner": "hardware",
    "commit": "c0ffee",
    "build": "release",
    "isolation": dict(ISOLATED, conditions="L1 I/D invalidated before each sample; "
                      "backend idle, no traffic; irqs masked"),
    "margin_by": "the self-test",
    "margin_reason": "chosen so the fixture's stated bounds come out exactly",
    "suspension": {
        "boundaries": {k[1]: "none" for k in BOUNDED if k[0] == "callback"},
        "pieces": {"/bounded": {p: "none" for p in PIECES}},
    },
}
WARM_RECORD = {"run": "bounded-warm", "runner": "hardware", "commit": "c0ffee",
               "build": "release", "isolation": ISOLATED}


def self_test(quiet=False):
    failed = 0
    checks = 0

    def check(cond, what):
        nonlocal failed, checks
        checks += 1
        if not cond:
            failed += 1
            sys.stderr.write(f"self-test: FAIL: {what}\n")

    def runs_of(*pairs):
        return [(*parse(log), rec) for log, rec in pairs]

    def refused_runs(pairs, what, says=None, margin=MARGIN, accept=False):
        try:
            build(runs_of(*pairs), "p", margin, accept)
        except Refused as e:
            check(says is None or says in str(e), f"{what}: the refusal says {says!r}: {e}")
            return
        except Exception as e:  # a crash is not a refusal
            check(False, f"{what}: crashed instead of refusing: {e!r}")
            return
        check(False, f"must refuse: {what}")

    def refused(log, record, what, says=None, **kw):
        refused_runs([(log, record)], what, says, **kw)

    cold, warm = bounded_log("cold"), bounded_log("warm")
    two = [(cold, BOUNDED_RECORD), (warm, WARM_RECORD)]

    # The golden: the bounded fixture's profile from a cold and a warm run,
    # byte for byte.
    profile, run = build(runs_of(*two), "x86-measured", MARGIN)
    if os.environ.get("NROS_TIMING_WRITE_GOLDEN") == "1":
        with open(GOLDEN, "w", encoding="utf-8") as f:
            f.write(profile)
    with open(GOLDEN, encoding="utf-8") as f:
        check(profile == f.read(), f"output differs from {GOLDEN}")
    check(
        '[wcet.profiles."x86-measured".boundaries."/bounded/on_sample"]\n'
        "min_observed_cycles = 20000\nmax_observed_cycles = 40000\niterations = 1000\n"
        'suspension = "none"\n' in profile,
        "a callback states its cold runs",
    )
    check("bound_cycles" not in profile,
          "no bound_cycles: the reader takes the bound from the margin, as measured")
    check("\nmargin_percent = 25.0\n" in profile, "the margin is the profile's")
    check('[wcet.profiles."x86-measured".pieces."/bounded".tick]\n' in profile,
          "a piece is keyed by node and kind")
    check('source = "measured runs bounded-cold, bounded-warm"\n' in profile,
          "the source names every run")
    check("run bounded-cold (cold): L1 I/D invalidated" in profile,
          "the coverage names each run's cache state and isolation")
    r = json.loads(run)
    on_tick = next(e for e in r["entries"] if e.get("boundary") == "/bounded/on_tick")
    check(on_tick["warm"]["max_cycles"] == 8000 and on_tick["warm"]["runs"] == ["bounded-warm"],
          "the warm run is recorded separately")
    want = {"percent": 25.0, "by": "the self-test", "reason": BOUNDED_RECORD["margin_reason"]}

    def margin_resolves(profile_text, run_text, what):
        ids = profile_run_ids(profile_text)
        runs = json.loads(run_text)["runs"]
        check(ids and sorted(ids) == sorted(runs),
              f"{what}: every run id the profile names is a key of the run JSON ({ids})")
        check(all(runs.get(i, {}).get("margin") == want for i in ids),
              f"{what}: each run id carries the margin's percent, who and why")

    margin_resolves(profile, run, "two runs")
    check(r["interference_accepted"] is False, "no interference accepted")
    check(r["unstated_suspension"] == [], "every suspension is stated")
    # One log may carry both cache states, as one run.
    one, _ = build(runs_of((cold + "\n" + "\n".join(
        l for l in warm.splitlines() if "\twcet\t" in l), BOUNDED_RECORD)), "x86-measured", MARGIN)
    check(one.split("\ncoverage")[1].split("\n", 1)[1] == profile.split("\ncoverage")[1].split(
        "\n", 1)[1], "cold and warm in one run write the same entries")
    check("margin_percent = 0.0\n" in build(runs_of(*two), "z", 0)[0],
          "a zero margin is a choice, written as stated")

    # An unstated suspension is left out (a gap), never guessed.
    no_susp = {k: v for k, v in BOUNDED_RECORD.items() if k != "suspension"}
    p2, r2 = build(runs_of((cold, no_susp)), "n", MARGIN)
    check("suspension" not in p2, "an unstated suspension is not written")
    check(len(json.loads(r2)["unstated_suspension"]) == len(BOUNDED),
          "the run names each unstated suspension")
    p3, _ = build(runs_of((cold, dict(BOUNDED_RECORD, suspension={"pieces": {"/bounded": {
        "tick": {"s_us": 40}}}}))), "s", MARGIN)
    check("suspension = { s_us = 40 }\n" in p3, "a bounded wait is written as the reader reads it")
    # A suspension the warm record also states, the same way, is fine.
    build(runs_of((cold, BOUNDED_RECORD), (warm, dict(WARM_RECORD, suspension={
        "boundaries": {"/bounded/on_tick": "none"}}))), "s", MARGIN)

    # Two cold runs merge: min of minima, max of maxima, iterations added.
    cold2 = cold.replace("\t8000\t16000\t1000\t161", "\t7000\t15000\t500\t151")
    pm, rm = build(runs_of((cold, BOUNDED_RECORD), (cold2, dict(WARM_RECORD, run="cold-2"))),
                  "m", MARGIN)
    check('"/bounded/on_tick"]\nmin_observed_cycles = 7000\nmax_observed_cycles = 16000\n'
          "iterations = 1500\n" in pm, "cold runs merge per entry")
    margin_resolves(pm, rm, "two merged cold runs")

    # Raw samples: the writer takes deltas mod 2^bits. A 32-bit counter that
    # wraps inside a run (start near the top, end past zero) reads right.
    top = (1 << 32) - 100
    samples = "\n".join([
        f"{MARKER}\tcondition\tcpu\tcortex-r52",
        f"{MARKER}\tcondition\tclock_hz\t800000000",
        f"{MARKER}\tcondition\tcounter_valid\t1",
        f"{MARKER}\tcondition\tcounter_bits\t32",
        f"{MARKER}\tsample\tcold\tcallback\t/n/cb\t{top}\t900\t2",
        f"{MARKER}\tsample\tcold\tcallback\t/n/cb\t5000\t5600\t1",
        f"{MARKER}\tsample\twarm\tcallback\t/n/cb\t7000\t7400\t1",
    ])
    rec = {k: v for k, v in BOUNDED_RECORD.items() if k != "suspension"}
    ps, rs = build(runs_of((samples, rec)), "s", MARGIN)
    check("min_observed_cycles = 600\nmax_observed_cycles = 1000\niterations = 2\n" in ps,
          "a run across the counter's wrap is (end - start) mod 2^32")
    check(json.loads(rs)["entries"][0]["warm"]["max_cycles"] == 400,
          "warm samples are kept apart")

    # ---- each refusal ----
    refused(cold.replace("clock_hz\t100000000", "clock_hz\t0"), BOUNDED_RECORD,
            "a zero clock rate", "no clock rate")
    refused("\n".join(l for l in cold.splitlines() if "clock_hz" not in l), BOUNDED_RECORD,
            "a missing clock rate", "no clock rate")
    refused(cold.replace("counter_valid\t1", "counter_valid\t0"), BOUNDED_RECORD,
            "a counter not cross-checked", "not cross-checked")
    refused("\n".join(l for l in cold.splitlines() if "counter_valid" not in l), BOUNDED_RECORD,
            "a counter with no cross-check stated", "not cross-checked")
    refused_runs([(cold, BOUNDED_RECORD), (warm.replace("counter_valid\t1", "counter_valid\t0"),
                  WARM_RECORD)], "a second run's counter not cross-checked", "bounded-warm")
    refused("\n".join(l for l in cold.splitlines() if "counter_bits" not in l), BOUNDED_RECORD,
            "no counter width", "counter_bits")
    refused("\n".join(l for l in cold.splitlines() if "\tcpu\t" not in l), BOUNDED_RECORD,
            "no cpu", "cpu")
    refused(cold + f"\n{MARKER}\tcondition\twrap_safe\t0", BOUNDED_RECORD, "wrap_safe 0")
    # Cold and warm.
    refused(cold.replace("\twcet\tcold\t", "\twcet\t\t", 1), BOUNDED_RECORD,
            "a line with no cache state", "`cold` or `warm`")
    refused(cold.replace("\twcet\tcold\t", "\twcet\tmixed\t", 1), BOUNDED_RECORD,
            "a line of a mixed cache state", "`cold` or `warm`")
    refused(warm, BOUNDED_RECORD, "a warm run alone", "no cold one")
    refused_runs([("\n".join(l for l in cold.splitlines() if "on_tick" not in l),
                   BOUNDED_RECORD), (warm, WARM_RECORD)],
                 "an entry warm in one run and cold in none", "no cold one in any run")
    refused_runs([(cold, BOUNDED_RECORD), (warm.replace(
        "\twarm\tcallback\t/bounded/on_tick\t4000\t8000\t1000\t81",
        "\twarm\tcallback\t/bounded/on_tick\t4000\t16001\t1000\t161"), WARM_RECORD)],
        "a warm run above every cold one", "not the worst case")
    refused(samples + f"\n{MARKER}\twcet\tcold\tcallback\t/n/cb\t1\t2\t3\t1", rec,
            "the same cold entry sampled and aggregated in one log", "measured twice")
    refused(cold + f"\n{MARKER}\twcet\tcold\tcallback\t/bounded/on_tick\t1\t2\t3\t1",
            BOUNDED_RECORD, "an entry aggregated twice in one log", "measured twice")
    # The wrap. At 800 MHz a 32-bit counter wraps every 5 368 709 us.
    refused(samples + f"\n{MARKER}\tsample\tcold\tcallback\t/n/cb\t10\t20\t5368710", rec,
            "a sample spanning a whole wrap", "wrap")
    refused(samples.replace("\t5000\t5600\t1", "\t5000\t5600\t0"), rec,
            "a sample with no span on a 32-bit counter", "states no span")
    refused(cold.replace("\t20000\t40000\t1000\t401", "\t20000\t40000\t1000\t0"),
            BOUNDED_RECORD, "an aggregate with no span on a 32-bit counter", "states no span")
    refused(samples + f"\n{MARKER}\tsample\tcold\tcallback\t/n/cb\t{1 << 32}\t20\t1", rec,
            "a reading past the counter's width", "past a 32-bit counter")
    refused(cold.replace("\t20000\t40000\t1000\t401", "\t20000\t40000\t1000\t42950000"),
            BOUNDED_RECORD, "an aggregated span past the wrap", "wrap")
    refused(cold.replace("\t20000\t40000\t1000\t401", "\t20000\t40000\t1000\t399"),
            BOUNDED_RECORD, "more cycles than the independent span allows", "disagree")
    ok64 = bounded_log("cold", 64).replace("\t20000\t40000\t1000\t401", "\t20000\t40000\t1000\t0")
    check(build(runs_of((ok64, BOUNDED_RECORD)), "w", MARGIN)[0].count(
        "max_observed_cycles") == len(BOUNDED), "a 64-bit counter needs no span")
    # The margin: required, never defaulted.
    for m, what in ((None, "no margin"), (-1, "a negative margin"),
                    (float("nan"), "a NaN margin"), (float("inf"), "an infinite margin")):
        refused(cold, BOUNDED_RECORD, what, "margin", margin=m)
    no_margin = {k: v for k, v in BOUNDED_RECORD.items()
                 if k not in ("margin_by", "margin_reason")}
    refused(cold, no_margin, "no record says who chose the margin", "margin_by")
    for f in ("margin_by", "margin_reason"):
        refused(cold, dict(BOUNDED_RECORD, **{f: " "}), f"a margin with no `{f}`", "without")
    refused_runs([(cold, BOUNDED_RECORD), (warm, dict(WARM_RECORD, margin_by="x",
                  margin_reason="y"))], "two records naming different margins", "differently")
    # Isolation.
    for iso, what in ((None, "no isolation"), ({"conditions": "idle"}, "no `preemptible`"),
                      ({"conditions": " ", "preemptible": False}, "empty conditions"),
                      ({"conditions": "idle", "preemptible": "no"}, "a non-boolean flag")):
        r_iso = {k: v for k, v in BOUNDED_RECORD.items() if k != "isolation"}
        if iso is not None:
            r_iso["isolation"] = iso
        refused(cold, r_iso, what, "states no isolation")
    loaded = dict(WARM_RECORD, isolation={"conditions": "zenoh traffic; irqs unmasked",
                                          "preemptible": True})
    refused_runs([(cold, BOUNDED_RECORD), (warm, loaded)], "a preemptible run",
                 "--accept-interference")
    pi, ri = build(runs_of((cold, BOUNDED_RECORD), (warm, loaded)), "i", MARGIN, True)
    check("(spans include interference, accepted as upper bounds)" in pi
          and "[preemptible: spans include interference]" in pi,
          "an accepted preemptible run says so in source and coverage")
    check(json.loads(ri)["interference_accepted"] is True, "the run JSON records the acceptance")
    margin_resolves(pi, ri, "an accepted preemptible run")
    # Runs that disagree.
    refused_runs([(cold, BOUNDED_RECORD), (warm.replace("clock_hz\t100000000",
                  "clock_hz\t200000000"), WARM_RECORD)], "runs at two clocks", "clock_hz")
    refused_runs([(cold, BOUNDED_RECORD), (warm, dict(WARM_RECORD, commit="beef"))],
                 "runs of two commits", "commit")
    refused_runs([(cold, BOUNDED_RECORD), (warm, dict(WARM_RECORD, run="bounded-cold"))],
                 "two runs of one id", "run id")
    refused_runs([(cold, BOUNDED_RECORD), (warm, dict(WARM_RECORD, suspension={
        "boundaries": {"/bounded/on_tick": "unbounded"}}))],
        "two records stating one suspension differently", "differently")
    # The rest.
    refused(cold, dict(BOUNDED_RECORD, runner="emulator"), "an emulator run", "hardware")
    refused(cold, dict(BOUNDED_RECORD, build="debug"), "a debug build", "release")
    for f in RUN_FIELDS:
        refused(cold, {k: v for k, v in BOUNDED_RECORD.items() if k != f},
                f"a run record without `{f}`")
    refused(cold + f"\n{MARKER}\twcet\tcold\tcallback\ton_tick\t1\t2\t3\t1", BOUNDED_RECORD,
            "a malformed boundary key", "boundary key")
    refused(cold + f"\n{MARKER}\twcet\tcold\tpiece\t/bounded\tidle\t1\t2\t3\t1", BOUNDED_RECORD,
            "an unknown piece", "not one of")
    refused(cold + f"\n{MARKER}\twcet\tcold\tpiece\tbounded\ttick\t1\t2\t3\t1", BOUNDED_RECORD,
            "a piece of a malformed node", "node FQN")
    refused("\n".join(l for l in cold.splitlines() if "\twcet\t" not in l), BOUNDED_RECORD,
            "a log that measured nothing", "measured no")
    refused(cold, dict(BOUNDED_RECORD, suspension={"boundaries": {"/bounded/on_tick": "maybe"}}),
            "a bad suspension", "suspension")
    refused(cold + f"\n{MARKER}\tbogus\tx", BOUNDED_RECORD, "an unknown line")
    # The timing writer's lines share the log and are left to it.
    check(parse(cold + f"\n{MARKER}\tterm\trelease\t1\t2\t3\n{MARKER}\tirq\teth\t1\t2\t3")
          == parse(cold), "the timing writer's lines are not this writer's")

    # The command line: no margin refuses, and a refused run writes nothing.
    with tempfile.TemporaryDirectory() as d:
        paths = []
        for i, (log, rec_) in enumerate(two):
            lp, rp = os.path.join(d, f"log{i}"), os.path.join(d, f"rec{i}.json")
            with open(lp, "w") as f:
                f.write(log)
            with open(rp, "w") as f:
                json.dump(rec_, f)
            paths += [lp, rp]
        before = sorted(os.listdir(d))
        out = [os.path.join(d, "o.toml"), os.path.join(d, "o.json")]
        with contextlib.redirect_stderr(io.StringIO()) as err:
            rc = main(["w", "x", *out, *paths], run_self_test=False)
        check(rc == 1 and "--margin-percent" in err.getvalue(),
              "the command line refuses without --margin-percent")
        check(sorted(os.listdir(d)) == before, "a refused run writes nothing")
        check(main(["w", "--margin-percent", "25", "x86-measured", *out, *paths],
                   run_self_test=False) == 0, "the command line writes two runs")
        with open(out[0]) as f:
            check(f.read() == profile, "the command line writes the golden")

    if failed:
        sys.stderr.write(f"wcet-log-to-profile self-test: {failed} failed\n")
        return 1
    if not quiet:
        print(f"wcet-log-to-profile self-test: OK ({checks} checks)")
    return 0


def main(argv, run_self_test=True):
    if argv[1:] == ["--self-test"]:
        return self_test()
    # Always: a refusal nobody exercises decays into a comment.
    if run_self_test and self_test(quiet=True) != 0:
        sys.stderr.write("wcet-log-to-profile: the self-test failed; refusing to write\n")
        return 1
    args, margin, accept = list(argv[1:]), None, False
    if "--accept-interference" in args:
        args.remove("--accept-interference")
        accept = True
    if "--margin-percent" in args:
        i = args.index("--margin-percent")
        try:
            margin = float(args[i + 1])
        except (IndexError, ValueError):
            sys.stderr.write("wcet-log-to-profile: `--margin-percent` takes a number\n")
            return 2
        del args[i : i + 2]
    if len(args) < 5 or (len(args) - 3) % 2:
        sys.stderr.write((__doc__ or "").split("Usage:")[-1])
        return 2
    name, out_toml, out_json, rest = args[0], args[1], args[2], args[3:]
    pairs = list(zip(rest[0::2], rest[1::2]))
    try:
        convert(pairs, name, out_toml, out_json, margin, accept)
    except Refused as e:
        sys.stderr.write(f"wcet-log-to-profile: refused, nothing written: {e}\n")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

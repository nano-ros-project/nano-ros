#!/usr/bin/env python3
"""Write an image's measured WCET profile from a probe log (RFC-0078, RFC-0151 D9).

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

# Log lines (tab-separated)

    NROS_TIMING_V1  condition  <key>  <value>      (the timing writer's keys)

The WCET writer needs `cpu`, `clock_hz`, `counter_valid` (1: the probe
cross-checked its cycle counter against an independent clock and it advanced)
and `counter_bits` (the counter's width: 32 for a DWT/PMU CCNT, 64 for a
64-bit one); `wrap_safe 0` is refused as the timing writer refuses it.

Each measurement is either raw, one line per run of the code:

    NROS_TIMING_V1  sample  <cache>  callback  <fqn>  <start>  <end>  <span_us>
    NROS_TIMING_V1  sample  <cache>  piece  <node_fqn>  <piece>  <start>  <end>  <span_us>

or aggregated by the probe, one line per (cache, entry):

    NROS_TIMING_V1  wcet  <cache>  callback  <fqn>  <min_cycles>  <max_cycles>  <iterations>  <max_span_us>
    NROS_TIMING_V1  wcet  <cache>  piece  <node_fqn>  <piece>  <min_cycles>  <max_cycles>  <iterations>  <max_span_us>

  * `<cache>` is `cold` or `warm`: whether the run began with the caches (and
    branch predictor) cold — invalidated or flushed before it — or as the
    previous run left them. Every line states it.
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

Per entry, from its COLD runs: `min_observed_cycles`, `max_observed_cycles`,
`iterations`, and `bound_cycles` = the cold maximum. Warm runs never set the
bound; they go to the run JSON beside the cold ones. `suspension` (whether the
code waits mid-run) is not something a cycle count shows, so it is STATED in
the run record; an entry the record does not state gets none, which the
analysis reports as a gap.

The profile's header: `cpu` and `clock_hz` from the log, `profile` = the run
record's `build`, `measured_at_commit` = its `commit`, `counter_valid = true`,
`source = "measured run <run>"`.

# Run record (JSON, written by the harness that launched the run)

    {"run": "...", "runner": "hardware" | "emulator", "commit": "...",
     "build": "release",
     "suspension": {                                    # optional
       "boundaries": {"/bounded/on_tick": "none"},
       "pieces": {"/bounded": {"tick": "none", "parameters": {"s_us": 40}}}
     }}

Suspension values: `"none"`, `"unbounded"` or `{"s_us": N}`.

# What it refuses, writing nothing

  * **No clock rate** (`clock_hz` missing or 0): cycles become time only
    through one.
  * **A counter not cross-checked** (`counter_valid` other than 1).
  * **No `cpu`**, no `counter_bits`, or `wrap_safe 0`.
  * **Cold and warm mixed**: a line that does not say which it is; an entry
    with warm runs and no cold one (its warm maximum is no bound); an entry
    whose warm maximum is above its cold one (the "cold" runs were not the
    worst case, so their maximum bounds nothing); the same (cache, entry)
    both sampled and aggregated, or aggregated twice.
  * **A span past the wrap**: a run whose `span_us` reaches one wrap of the
    counter (`2^counter_bits / clock_hz`), where `(end - start) mod 2^bits`
    could be short by any number of wraps; a narrow counter with no span;
    a reading at or above `2^counter_bits`; and a cycle count above what the
    span allows (the counter and the independent clock disagree).
  * **An emulator run**, a build other than `release`, a malformed key, an
    unknown piece, a bad suspension, or a log that measured nothing.

Usage:
    wcet-log-to-profile.py LOG RUN_RECORD PROFILE_NAME OUT_TOML OUT_RUN_JSON
    wcet-log-to-profile.py --self-test
"""

import importlib.util
import json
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
RUN_SCHEMA = "nros.wcet.run/1"
CACHES = ("cold", "warm")
PIECES = ("tick", "parameters", "lifecycle")
RUN_FIELDS = ("run", "runner", "commit", "build")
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
    """The run cannot become a measured WCET profile; nothing is written."""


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
            "must check the counter against an independent clock and see it advance, or a "
            "dead or mis-scaled counter reads as a fast callback"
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


def stated_suspension(record, entry):
    s = record.get("suspension") or {}
    if not isinstance(s, dict) or set(s) - {"boundaries", "pieces"}:
        raise Refused("the run record's `suspension` has `boundaries` and `pieces` only")
    if entry[0] == "callback":
        v = (s.get("boundaries") or {}).get(entry[1])
    else:
        v = ((s.get("pieces") or {}).get(entry[1]) or {}).get(entry[2])
    return None if v is None else suspension_toml(v, f"suspension of {describe(entry)}")


def build(conditions, entries, record, name):
    """`(profile_toml, run_json)`, or `Refused`."""
    missing = [f for f in RUN_FIELDS if not str(record.get(f, "")).strip()]
    if missing:
        raise Refused(f"the run record has no {', '.join(missing)}")
    if record["runner"] != "hardware":
        raise Refused(
            f"runner `{record['runner']}`: a WCET is measured on the board (`hardware`); an "
            "emulator's cycles are the emulator's"
        )
    if record["build"] != "release":
        raise Refused(
            f"build `{record['build']}`: a WCET profile is of the release build an image ships"
        )
    clock_hz, bits = counter(conditions)
    if not entries:
        raise Refused("the log measured no callback and no piece")

    by_entry = {}
    for (cache, entry), m in entries.items():
        by_entry.setdefault(entry, {})[cache] = stats(cache, entry, m, clock_hz, bits)
    for entry, caches in by_entry.items():
        if "cold" not in caches:
            raise Refused(
                f"{describe(entry)} has warm runs and no cold one: the bound is the cold "
                "maximum, and a warm maximum is no bound"
            )
        warm = caches.get("warm")
        if warm and warm["max_cycles"] > caches["cold"]["max_cycles"]:
            raise Refused(
                f"{describe(entry)}: a warm run ({warm['max_cycles']} cycles) took longer "
                f"than every cold one ({caches['cold']['max_cycles']}), so the cold runs were "
                "not the worst case and their maximum bounds nothing"
            )

    head = f"wcet.profiles.{toml_str(name)}"
    lines = [
        f"[{head}]",
        f"cpu = {toml_str(conditions['cpu'])}",
        f"clock_hz = {clock_hz}",
        f"profile = {toml_str(record['build'])}",
        f"measured_at_commit = {toml_str(record['commit'])}",
        "counter_valid = true",
        f"source = {toml_str('measured run ' + record['run'])}",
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
            f"bound_cycles = {cold['max_cycles']}",
        ]
        susp = stated_suspension(record, entry)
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

    run = {
        "schema": RUN_SCHEMA,
        "run": record["run"],
        "runner": record["runner"],
        "commit": record["commit"],
        "build": record["build"],
        "conditions": conditions,
        "entries": [row(e) for e in sorted(by_entry)],
        "unstated_suspension": unstated,
    }
    return profile, json.dumps(run, indent=2, sort_keys=True) + "\n"


def convert(log_path, record_path, name, out_toml, out_json):
    with open(log_path, encoding="utf-8", errors="replace") as f:
        conditions, entries = parse(f.read())
    with open(record_path, encoding="utf-8") as f:
        record = json.load(f)
    profile, run = build(conditions, entries, record, name)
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
# each cold maximum is the fixture's stated bound, so the analysis on the
# written profile gives the fixture's own answer.
BOUNDED = {
    ("callback", "/bounded/on_tick"): (10000, 20000),
    ("callback", "/bounded/tick_in"): (2000, 5000),
    ("callback", "/bounded/on_sample"): (20000, 50000),
    ("piece", "/bounded", "tick"): (500, 1000),
    ("piece", "/bounded", "parameters"): (3000, 8000),
    ("piece", "/bounded", "lifecycle"): (3000, 8000),
}


def key_fields(entry):
    return "\t".join(entry)


def bounded_log(counter_bits=32):
    out = [
        "boot banner, prose for a human",
        f"{MARKER}\tcondition\tcpu\tx86_64",
        f"{MARKER}\tcondition\tclock_hz\t100000000",
        f"{MARKER}\tcondition\tcounter_valid\t1",
        f"{MARKER}\tcondition\tcounter_bits\t{counter_bits}",
    ]
    for entry, (mn, mx) in BOUNDED.items():
        out.append(f"{MARKER}\twcet\tcold\t{key_fields(entry)}\t{mn}\t{mx}\t1000\t{mx // 100 + 1}")
        out.append(f"{MARKER}\twcet\twarm\t{key_fields(entry)}\t{mn // 2}\t{mx // 2}\t1000\t"
                   f"{mx // 200 + 1}")
    return "\n".join(out)


BOUNDED_RECORD = {
    "run": "bounded-synthetic",
    "runner": "hardware",
    "commit": "c0ffee",
    "build": "release",
    "suspension": {
        "boundaries": {k[1]: "none" for k in BOUNDED if k[0] == "callback"},
        "pieces": {"/bounded": {p: "none" for p in PIECES}},
    },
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

    def refused(log, record, what, says=None):
        nonlocal failed, checks
        try:
            build(*parse(log), record, "p")
        except Refused as e:
            check(says is None or says in str(e), f"{what}: the refusal says {says!r}: {e}")
            return
        except Exception as e:  # a crash is not a refusal
            check(False, f"{what}: crashed instead of refusing: {e!r}")
            return
        check(False, f"must refuse: {what}")

    # The golden: the bounded fixture's profile, byte for byte.
    log = bounded_log()
    profile, run = build(*parse(log), BOUNDED_RECORD, "x86-measured")
    if os.environ.get("NROS_TIMING_WRITE_GOLDEN") == "1":
        with open(GOLDEN, "w", encoding="utf-8") as f:
            f.write(profile)
    with open(GOLDEN, encoding="utf-8") as f:
        check(profile == f.read(), f"output differs from {GOLDEN}")
    check(
        '[wcet.profiles."x86-measured".boundaries."/bounded/on_sample"]\n'
        "min_observed_cycles = 20000\nmax_observed_cycles = 50000\niterations = 1000\n"
        'bound_cycles = 50000\nsuspension = "none"\n' in profile,
        "a callback's bound is its cold maximum",
    )
    check('[wcet.profiles."x86-measured".pieces."/bounded".tick]\n' in profile,
          "a piece is keyed by node and kind")
    r = json.loads(run)
    on_tick = next(e for e in r["entries"] if e.get("boundary") == "/bounded/on_tick")
    check(on_tick["warm"]["max_cycles"] == 10000, "the warm runs are recorded separately")
    check("warm" not in profile, "warm runs never reach the profile")
    check(r["unstated_suspension"] == [], "every suspension is stated")

    # An unstated suspension is left out (a gap), never guessed.
    no_susp = {k: v for k, v in BOUNDED_RECORD.items() if k != "suspension"}
    p2, r2 = build(*parse(log), no_susp, "n")
    check("suspension" not in p2, "an unstated suspension is not written")
    check(len(json.loads(r2)["unstated_suspension"]) == len(BOUNDED),
          "the run names each unstated suspension")
    p3, _ = build(*parse(log), dict(BOUNDED_RECORD, suspension={"pieces": {"/bounded": {
        "tick": {"s_us": 40}}}}), "s")
    check("suspension = { s_us = 40 }\n" in p3, "a bounded wait is written as the reader reads it")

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
    rec = {"run": "r", "runner": "hardware", "commit": "c", "build": "release"}
    ps, rs = build(*parse(samples), rec, "s")
    check("max_observed_cycles = 1000\nmin_observed_cycles" not in ps
          and "min_observed_cycles = 600\nmax_observed_cycles = 1000\niterations = 2\n" in ps,
          "a run across the counter's wrap is (end - start) mod 2^32")
    check(json.loads(rs)["entries"][0]["warm"] == {"min_cycles": 400, "max_cycles": 400,
          "iterations": 1}, "warm samples are kept apart")

    # ---- each refusal ----
    refused(log.replace("clock_hz\t100000000", "clock_hz\t0"), BOUNDED_RECORD,
            "a zero clock rate", "no clock rate")
    refused("\n".join(l for l in log.splitlines() if "clock_hz" not in l), BOUNDED_RECORD,
            "a missing clock rate", "no clock rate")
    refused(log.replace("counter_valid\t1", "counter_valid\t0"), BOUNDED_RECORD,
            "a counter not cross-checked", "not cross-checked")
    refused("\n".join(l for l in log.splitlines() if "counter_valid" not in l), BOUNDED_RECORD,
            "a counter with no cross-check stated", "not cross-checked")
    refused("\n".join(l for l in log.splitlines() if "counter_bits" not in l), BOUNDED_RECORD,
            "no counter width", "counter_bits")
    refused("\n".join(l for l in log.splitlines() if "\tcpu\t" not in l), BOUNDED_RECORD,
            "no cpu", "cpu")
    refused(log + f"\n{MARKER}\tcondition\twrap_safe\t0", BOUNDED_RECORD, "wrap_safe 0")
    # Cold and warm.
    refused(log.replace("\twcet\twarm\t", "\twcet\t\t", 1), BOUNDED_RECORD,
            "a line with no cache state", "`cold` or `warm`")
    refused(log.replace("\twcet\twarm\t", "\twcet\tmixed\t", 1), BOUNDED_RECORD,
            "a line of a mixed cache state", "`cold` or `warm`")
    refused("\n".join(l for l in log.splitlines()
                      if not ("\tcold\t" in l and "on_tick" in l)), BOUNDED_RECORD,
            "warm runs with no cold one", "no cold one")
    refused(log.replace("\twarm\tcallback\t/bounded/on_tick\t5000\t10000\t1000\t101",
                        "\twarm\tcallback\t/bounded/on_tick\t5000\t20001\t1000\t201"),
            BOUNDED_RECORD, "a warm run above every cold one", "not the worst case")
    refused(samples + f"\n{MARKER}\twcet\tcold\tcallback\t/n/cb\t1\t2\t3\t1", rec,
            "the same cold entry sampled and aggregated", "measured twice")
    refused(log + f"\n{MARKER}\twcet\tcold\tcallback\t/bounded/on_tick\t1\t2\t3\t1",
            BOUNDED_RECORD, "an entry aggregated twice", "measured twice")
    # The wrap. At 800 MHz a 32-bit counter wraps every 5 368 709 us.
    refused(samples + f"\n{MARKER}\tsample\tcold\tcallback\t/n/cb\t10\t20\t5368710", rec,
            "a sample spanning a whole wrap", "wrap")
    refused(samples.replace("\t5000\t5600\t1", "\t5000\t5600\t0"), rec,
            "a sample with no span on a 32-bit counter", "states no span")
    refused(log.replace("\t20000\t50000\t1000\t501", "\t20000\t50000\t1000\t0"),
            BOUNDED_RECORD, "an aggregate with no span on a 32-bit counter", "states no span")
    refused(samples + f"\n{MARKER}\tsample\tcold\tcallback\t/n/cb\t{1 << 32}\t20\t1", rec,
            "a reading past the counter's width", "past a 32-bit counter")
    refused(log.replace("\t20000\t50000\t1000\t501", "\t20000\t50000\t1000\t42950000"),
            BOUNDED_RECORD, "an aggregated span past the wrap", "wrap")
    refused(log.replace("\t20000\t50000\t1000\t501", "\t20000\t50000\t1000\t499"),
            BOUNDED_RECORD, "more cycles than the independent span allows", "disagree")
    # A 64-bit counter does not need the span.
    ok64 = log.replace("counter_bits\t32", "counter_bits\t64")
    check(build(*parse(ok64.replace("\t20000\t50000\t1000\t501", "\t20000\t50000\t1000\t0")),
                BOUNDED_RECORD, "w")[0].count("bound_cycles") == len(BOUNDED),
          "a 64-bit counter needs no span")
    # The rest.
    refused(log, dict(BOUNDED_RECORD, runner="emulator"), "an emulator run", "hardware")
    refused(log, dict(BOUNDED_RECORD, build="debug"), "a debug build", "release")
    for f in RUN_FIELDS:
        refused(log, {k: v for k, v in BOUNDED_RECORD.items() if k != f},
                f"a run record without `{f}`")
    refused(log + f"\n{MARKER}\twcet\tcold\tcallback\ton_tick\t1\t2\t3\t1", BOUNDED_RECORD,
            "a malformed boundary key", "boundary key")
    refused(log + f"\n{MARKER}\twcet\tcold\tpiece\t/bounded\tidle\t1\t2\t3\t1", BOUNDED_RECORD,
            "an unknown piece", "not one of")
    refused(log + f"\n{MARKER}\twcet\tcold\tpiece\tbounded\ttick\t1\t2\t3\t1", BOUNDED_RECORD,
            "a piece of a malformed node", "node FQN")
    refused("\n".join(l for l in log.splitlines() if "\twcet\t" not in l), BOUNDED_RECORD,
            "a log that measured nothing", "measured no")
    refused(log, dict(BOUNDED_RECORD, suspension={"boundaries": {"/bounded/on_tick": "maybe"}}),
            "a bad suspension", "suspension")
    refused(log + f"\n{MARKER}\tbogus\tx", BOUNDED_RECORD, "an unknown line")
    # The timing writer's lines share the log and are left to it.
    check(parse(log + f"\n{MARKER}\tterm\trelease\t1\t2\t3\n{MARKER}\tirq\teth\t1\t2\t3")
          == parse(log), "the timing writer's lines are not this writer's")

    # A refused run writes nothing.
    with tempfile.TemporaryDirectory() as d:
        lp, rp = os.path.join(d, "log"), os.path.join(d, "rec.json")
        with open(lp, "w") as f:
            f.write(log.replace("counter_valid\t1", "counter_valid\t0"))
        with open(rp, "w") as f:
            json.dump(BOUNDED_RECORD, f)
        try:
            convert(lp, rp, "p", os.path.join(d, "o.toml"), os.path.join(d, "o.json"))
            check(False, "convert must refuse a counter not cross-checked")
        except Refused:
            pass
        check(sorted(os.listdir(d)) == ["log", "rec.json"], "a refused run writes nothing")

    if failed:
        sys.stderr.write(f"wcet-log-to-profile self-test: {failed} failed\n")
        return 1
    if not quiet:
        print(f"wcet-log-to-profile self-test: OK ({checks} checks)")
    return 0


def main(argv):
    if argv[1:] == ["--self-test"]:
        return self_test()
    # Always: a refusal nobody exercises decays into a comment.
    if self_test(quiet=True) != 0:
        sys.stderr.write("wcet-log-to-profile: the self-test failed; refusing to write\n")
        return 1
    if len(argv) != 6:
        sys.stderr.write((__doc__ or "").split("Usage:")[-1])
        return 2
    try:
        convert(*argv[1:])
    except Refused as e:
        sys.stderr.write(f"wcet-log-to-profile: refused, nothing written: {e}\n")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

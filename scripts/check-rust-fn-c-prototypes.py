#!/usr/bin/env python3
"""GitHub #7648 -- a hand-written C prototype of a Rust `extern "C"` function
must match the Rust signature, parameter by parameter.

A Rust function a C file reaches through its own `extern` prototype (the RTOS
sched-task runners call the Rust spin-gap step and the C++ executor's setters
this way) is not in any C header that bindgen or cbindgen keeps in step, so
nothing compared the two. Every runner had declared the gap step's period
`uint32_t` against Rust's `u64`: on a 32-bit target the callee read the
period's high word from a stack slot the caller never wrote, and on a 64-bit
host the upper bits are unspecified. It compiled and linked everywhere.

`check-platform-abi-mirror` / `check-board-abi-mirror` compare hand
declarations against the bindgen output of the C headers (functions C
defines); this is the other direction, functions Rust defines.

What it checks: every `extern <type> <name>(...);` in a tracked C/C++ source
whose `<name>` is defined exactly once as a Rust `extern "C" fn` -- the
parameter count (a variadic C prototype is not compared), each parameter's
width class (8/16/32/64 bits, pointer-sized, float, double) and the return's,
where both sides spell a type the table knows. A type neither table knows
(a struct, a typedef) is not judged. Comments are stripped first.

Run: python3 scripts/check-rust-fn-c-prototypes.py
"""

import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "lib"))
import comments  # noqa: E402  the one comment stripper

ROOT = Path(__file__).resolve().parent.parent

RUST_FN = re.compile(r'extern\s+"C"\s+fn\s+(\w+)\s*\(')
C_EXTERN = re.compile(r'\bextern\s+(?!"C")([\w\s\*]+?)\b(\w+)\s*\(')

RUST_W = {
    "u8": "8", "i8": "8", "bool": "8", "c_char": "8", "c_uchar": "8", "c_schar": "8",
    "u16": "16", "i16": "16", "c_short": "16", "c_ushort": "16",
    "u32": "32", "i32": "32", "c_int": "32", "c_uint": "32",
    "u64": "64", "i64": "64", "c_longlong": "64", "c_ulonglong": "64",
    "usize": "ptr", "isize": "ptr",
    # `long` is pointer-width on every data model this tree builds for (LP64
    # hosts, ILP32 RTOS targets), and fixed-width on none of them.
    "c_long": "ptr", "c_ulong": "ptr",
    "f32": "f32", "f64": "f64", "c_float": "f32", "c_double": "f64",
}
C_W = {
    "uint8_t": "8", "int8_t": "8", "bool": "8", "_Bool": "8", "char": "8",
    "uint16_t": "16", "int16_t": "16", "short": "16",
    "uint32_t": "32", "int32_t": "32", "int": "32",
    "uint64_t": "64", "int64_t": "64",
    "size_t": "ptr", "ssize_t": "ptr", "uintptr_t": "ptr", "intptr_t": "ptr",
    "float": "f32", "double": "f64",
}


def balanced(s, i):
    """`s[i]` is `(`: the text inside the matching parentheses and the index
    of the closing one, or `(None, len)`."""
    depth = 0
    for j in range(i, len(s)):
        if s[j] == "(":
            depth += 1
        elif s[j] == ")":
            depth -= 1
            if depth == 0:
                return s[i + 1 : j], j
    return None, len(s)


def split_params(text):
    text = " ".join(text.replace("->", "~~").split())
    out, depth, cur = [], 0, ""
    for ch in text:
        if ch in "([<":
            depth += 1
        elif ch in ")]>":
            depth -= 1
        if ch == "," and depth == 0:
            out.append(cur)
            cur = ""
        else:
            cur += ch
    out.append(cur)
    return [p.strip().replace("~~", "->") for p in out if p.strip() and p.strip() != "void"]


def rust_width(t):
    t = t.strip()
    if t.startswith(("*", "&", "Option<", "unsafe", "extern")) or "fn(" in t:
        return "ptr"
    return RUST_W.get(t.split("::")[-1])


def c_width(t):
    if "*" in t or "(" in t:
        return "ptr"
    words = re.sub(r"\b(const|volatile|struct|enum|static|inline)\b", " ", t).split()
    if words.count("long") >= 2:
        return "64"
    if "long" in words:
        # 64-bit on LP64 hosts, 32-bit on every ILP32 RTOS target: it matches
        # a pointer-width Rust type, and never a fixed-width one.
        return "ptr"
    for w in words:
        if w in C_W:
            return C_W[w]
    if "unsigned" in words or "signed" in words:
        return "32"
    return None


def rust_defs(sources):
    """name -> {(param types, return type)} over every Rust `extern "C" fn`."""
    defs = {}
    for text in sources:
        for m in RUST_FN.finditer(text):
            args, end = balanced(text, m.end() - 1)
            if args is None:
                continue
            ret = re.match(r"\s*->\s*([^{;\n]+)", text[end + 1 : end + 200])
            types = tuple(p.split(":", 1)[1].strip() for p in split_params(args) if ":" in p)
            defs.setdefault(m.group(1), set()).add((types, ret.group(1).strip() if ret else ""))
    return defs


def mismatches(c_code, defs):
    """(name, what) for every C `extern` prototype that disagrees with the one
    Rust definition of its name."""
    out = []
    for m in C_EXTERN.finditer(c_code):
        name = m.group(2)
        if len(defs.get(name, ())) != 1:
            continue
        args, end = balanced(c_code, m.end() - 1)
        if args is None or not c_code[end + 1 : end + 64].lstrip().startswith((";", "__attribute")):
            continue
        ((rtypes, rret),) = defs[name]
        params = split_params(args)
        if params and params[-1] == "...":
            continue
        if len(params) != len(rtypes):
            out.append((name, f"{len(params)} parameter(s) in C, {len(rtypes)} in Rust"))
            continue
        for i, (c, r) in enumerate(zip(params, rtypes)):
            a, b = c_width(c), rust_width(r)
            if a and b and a != b:
                out.append((name, f"parameter {i + 1}: C `{c}` is {a}, Rust `{r}` is {b}"))
        a, b = c_width(m.group(1)), (rust_width(rret) if rret else None)
        if rret and a and b and a != b:
            out.append((name, f"return: C `{m.group(1).strip()}` is {a}, Rust `{rret}` is {b}"))
    return out


def tracked(*globs):
    res = subprocess.run(
        ["git", "ls-files", "-z", "--", *globs], cwd=ROOT, capture_output=True, check=True
    )
    return [p for p in res.stdout.decode().split("\0") if p]


def self_test():
    defs = rust_defs([
        'pub extern "C" fn step(state: u64, now_ns: u64, period_us: u64) -> u64 { 0 }\n'
        'pub unsafe extern "C" fn set_lock(h: *mut c_void, lock: unsafe extern "C" fn(*mut c_void) -> i8,\n'
        '    ctx: *mut c_void) -> i32 { 0 }\n'
        'extern "C" fn dup(a: u8) {}\nextern "C" fn dup(a: u64) {}\n'
        'extern "C" fn width(a: usize, b: core::ffi::c_long, c: i64) {}\n'
    ])
    cases = [
        ("extern uint64_t step(uint64_t s, uint64_t n, uint64_t p);", 0, "matching"),
        ("extern uint64_t step(uint64_t s, uint64_t n, uint32_t p);", 1, "narrowed parameter"),
        ("extern uint32_t step(uint64_t s, uint64_t n, uint64_t p);", 1, "narrowed return"),
        ("extern uint64_t step(uint64_t s, uint64_t n);", 1, "missing parameter"),
        ("extern int set_lock(void* h, int8_t (*lock)(void*), void* ctx);", 0,
         "a function-pointer parameter with `->` in Rust"),
        ("extern void dup(uint32_t a);", 0, "a name Rust defines twice is not judged"),
        ("extern uint64_t step(uint64_t s, uint64_t n, unsigned long p);", 1,
         "`unsigned long` against a fixed u64 (32 bits on an ILP32 target)"),
        ("extern void width(unsigned long a, long b, long long c);", 0,
         "`long` against usize/c_long, `long long` against i64"),
        ("x = step(a, b, c);", 0, "a call is not a prototype"),
        ("/* extern uint64_t step(uint64_t s, uint64_t n, uint32_t p); */", 0, "a comment"),
    ]
    bad = []
    for code, want, label in cases:
        got = len(mismatches(comments.strip_comments(code, "c", strings=True), defs))
        if got != want:
            bad.append(f"self-test: {label}: {got} mismatch(es), expected {want}")
    if bad:
        sys.stderr.write("\n".join(bad) + "\n")
        sys.exit(2)
    print(f"check-rust-fn-c-prototypes --self-test: OK ({len(cases)} case(s))")


def main():
    self_test()
    defs = rust_defs(
        (ROOT / p).read_text(errors="replace")
        for p in tracked("*.rs")
        if not p.startswith("third-party/")
    )
    bad, checked = [], 0
    for rel in tracked("*.c", "*.cpp", "*.h", "*.hpp"):
        if rel.startswith("third-party/") or "/zenoh-pico/" in rel or "/generated/" in rel:
            continue
        raw = (ROOT / rel).read_text(errors="replace")
        if "extern" not in raw:
            continue
        code = comments.strip_comments(raw, "c", strings=True)
        checked += sum(1 for m in C_EXTERN.finditer(code) if len(defs.get(m.group(2), ())) == 1)
        bad += [f"{rel}: `{name}`: {what}" for name, what in mismatches(code, defs)]
    if bad:
        sys.stderr.write(
            "check-rust-fn-c-prototypes: FAILED -- a C prototype of a Rust `extern \"C\"` "
            "function disagrees with it:\n\n"
        )
        for line in sorted(set(bad)):
            sys.stderr.write(f"  {line}\n")
        sys.stderr.write(
            "\n  The compiler and the linker see only the C side; a width that differs is\n"
            "  read wrong at run time (a narrowed 64-bit parameter on a 32-bit target\n"
            "  takes its high word from a slot the caller never wrote). Spell the\n"
            "  prototype with the Rust types' C widths.\n"
        )
        return 1
    print(f"rust-fn-c-prototypes: OK ({checked} hand-written prototype(s) of Rust functions match)")
    return 0


if __name__ == "__main__":
    sys.exit(main())

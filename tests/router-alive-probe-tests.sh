#!/usr/bin/env bash
#
# Issue 2973 -- `nros_router_alive_after` says "still running" only for a
# process that is present at the deadline AND exits cleanly on our SIGTERM.
# `timeout`'s 124 said it for a process still dumping core, and
# `--preserve-status` cannot tell a live router (0 on SIGTERM, measured with
# ROS humble's rmw_zenohd) from one that exited 0 on its own. Stand-ins:
#   alive       -- sleeps past the deadline, exits 0 on SIGTERM (a router);
#   alive-143   -- the default SIGTERM death;
#   early-exit  -- exits 0 before the deadline;
#   crashes     -- present at the deadline, aborts on SIGTERM (a dump in
#                  progress reads exactly like this: present, then a signal
#                  status other than TERM's).
#   dumping     -- ignores SIGTERM and is still writing its core dump when
#                  the 3 s SIGKILL grace ends (a fake /proc says
#                  `CoreDumping: 1`), then aborts (issue 3105). The old
#                  reaper SIGKILLed it mid-dump, and its 137 read as running.
# Each must get its verdict, and `timeout`'s 124 must get `crashes` WRONG,
# or this file models nothing (the negative control).
#
# #5243 -- a stand-in models its case only once its SIGTERM handler is in.
# The deadline is 1 s from the fork, and under host load a `bash -c` stand-in
# had not run `trap` by then: our SIGTERM took the default action (143), which
# reads as running, and `crashes` failed (rc=0, want 1) in nros12's tier-1
# preflight. For `alive` and `deaf` an early SIGTERM gives the same verdict, so
# only `crashes` cares. Its stand-in now starts with SIGTERM BLOCKED, inherited
# from `term_blocked` across fork and exec, so an early SIGTERM stays pending
# until the handler is installed and the stand-in unblocks it: the order is
# fixed, not raced. (bash cannot unblock a signal, so it is Python, with no
# core file.) What is left is a time bound the probe owns: the stand-in must
# reach its handler within the deadline plus the 3 s SIGKILL grace, which is
# seconds of starvation rather than one late `trap`.
set -uo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=scripts/dev/zenohd.sh
. "$repo_root/scripts/dev/zenohd.sh"
# shellcheck source=scripts/lib/deadline.sh
. "$repo_root/scripts/lib/deadline.sh"

# GitHub #7224 -- every check waits out a 1 s deadline (one a 5 s core
# dump), and they share nothing, so each runs in the background into its own
# result file; the verdicts are printed in order and counted at the end. The
# gate takes its slowest check, not the sum (about 18 s).
results="$(mktemp -d "${TMPDIR:-/tmp}/router-alive-results.XXXXXX")"
trap 'rm -rf "$results"' EXIT
n=0
ok()   { echo "  [ok]   $1"; }
fail() { echo "  [FAIL] $1"; }
# Run one check (a command or function, with its arguments) in the background.
bg_check() {
    n=$((n + 1))
    "$@" >"$results/$(printf %03d "$n")" 2>&1 &
}

# The traps kill their own `sleep` so it does not outlive the test (the LEAK
# nextest reported on every run).
alive=(bash -c 'trap "kill \$!; exit 0" TERM; sleep 30 & wait')
alive143=(bash -c 'exec sleep 30')
deaf=(bash -c 'trap "" TERM; exec sleep 30')
early=(bash -c 'exit 0')
# The ordered `crashes`: started with SIGTERM blocked (see term_blocked); its
# handler aborts, and only then is SIGTERM unblocked.
crashes_ordered=(python3 -S -c '
import os, resource, signal, time
resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
signal.signal(signal.SIGTERM, lambda *_: os.abort())
signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGTERM})
time.sleep(30)
')

# Run "$@" with SIGTERM blocked. A blocked mask survives fork and exec, so
# every process it starts begins with SIGTERM blocked too.
term_blocked() {
    python3 -S -c '
import os, signal, sys
signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGTERM})
os.execvp(sys.argv[1], sys.argv[1:])
' "$@"
}

# The probe's own verdict line is kept and printed on a failure (#5243: the
# first failure left nothing to read).
verdict() { # <label> <want 0|1> <rc> <probe stderr>
    local label="$1" want="$2" rc="$3" err="$4"
    [ "$rc" -ne 0 ] && rc=1
    if [ "$rc" = "$want" ]; then
        ok "$label"
    else
        fail "$label: rc=$rc, want $want"
        printf '         %s\n' "$err" >&2
    fi
}
expect() { # <label> <want 0|1> <command>...
    local label="$1" want="$2" rc=0 err
    shift 2
    err="$(nros_router_alive_after 1 "$@" 2>&1 >/dev/null)" || rc=$?
    verdict "$label" "$want" "$rc" "$err"
}
# The same, with the probe (and so the stand-in it forks) under term_blocked.
expect_ordered() { # <label> <want 0|1> <command>...
    local label="$1" want="$2" rc=0 err
    shift 2
    err="$(term_blocked bash -c '. "$1"; shift; nros_router_alive_after 1 "$@"' _ \
        "$repo_root/scripts/dev/zenohd.sh" "$@" 2>&1 >/dev/null)" || rc=$?
    verdict "$label" "$want" "$rc" "$err"
}
bg_check expect "a process alive at the deadline that exits 0 on SIGTERM is running" 0 "${alive[@]}"
bg_check expect "a process alive at the deadline that dies of SIGTERM is running" 0 "${alive143[@]}"
bg_check expect "a process that ignores SIGTERM is killed, not waited on, and is running" 0 "${deaf[@]}"
bg_check expect "a process that exited 0 before the deadline is NOT running" 1 "${early[@]}"
bg_check expect_ordered "a process that aborts when signalled is NOT running" 1 "${crashes_ordered[@]}"

# Issue 3105 -- a router still dumping core past the grace is NOT running. The
# stand-in is the probed pid itself (bash -c, no exec), so the fake /proc entry
# it writes under its own $$ is the one the probe reads.
check_dumping() {
    local proc rc=0 err
    proc="$(mktemp -d "${TMPDIR:-/tmp}/router-alive-proc.XXXXXX")"
    local dumping=(bash -c 'trap "" TERM; mkdir -p "$1/$$"; printf "CoreDumping:\t1\n" >"$1/$$/status"; sleep 5; kill -ABRT $$' _ "$proc")
    err="$(NROS_DEADLINE_PROC="$proc" nros_router_alive_after 1 "${dumping[@]}" 2>&1 >/dev/null)" || rc=$?
    verdict "a process still dumping core when the grace ends is NOT running" 1 "$rc" "$err"
    rm -rf "$proc"
}
bg_check check_dumping

# The runner image copies zenohd.sh and deadline.sh side by side into
# /opt/nros-ros (scripts/ci/lib/image-context.sh); the probe must find the
# helper there too, in a shell that has not sourced it.
check_image_layout() {
    local img rc=0 err
    img="$(mktemp -d "${TMPDIR:-/tmp}/router-alive-image.XXXXXX")"
    cp "$repo_root/scripts/dev/zenohd.sh" "$repo_root/scripts/lib/deadline.sh" "$img/"
    err="$(bash -c '. "$1/zenohd.sh"; shift; nros_router_alive_after 1 "$@"' _ "$img" "${alive[@]}" 2>&1 >/dev/null)" || rc=$?
    verdict "the image layout (zenohd.sh beside deadline.sh) finds the stop helper" 0 "$rc" "$err"
    rm -rf "$img"
}
bg_check check_image_layout

# Negative control: the old check, `timeout`'s 124, passes the crashing one.
#
# #6433 -- the control's stand-in crashes on SIGUSR1, a fatal signal that
# dumps no core. What the control guards is only that `timeout` answers 124
# for a child that died of a non-TERM signal after the deadline, and any
# fatal signal shows that. A SIGABRT death goes through the host's
# core_pattern pipe (apport here) even at RLIMIT_CORE 0: measured +1.06 s on
# an idle host, and under load ~13 past the 3 s grace, so `timeout` SIGKILLed
# it and answered 137 (#6431's gate). The core-dump case belongs to the probe
# (issue 3105's CoreDumping check above), not to this control. #5243 ordered
# the probe's stand-in and left this one as it was.
crashes_nodump=(bash -c 'trap "kill \$!; kill -USR1 \$\$" TERM; sleep 30 & wait')
check_timeout_control() {
    local rc=0
    "${NROS_DEADLINE[@]}" 1 "${crashes_nodump[@]}" 2>/dev/null || rc=$?
    if [ "$rc" -eq 124 ]; then
        ok "control: timeout's 124 reads the crashing process as running"
    else
        fail "control: timeout gave rc=$rc for the crashing stand-in, so it models nothing"
    fi
}
bg_check check_timeout_control

wait
for f in "$results"/*; do cat "$f"; done
checks=$(awk '/^  \[(ok|FAIL)\]/ {n++} END {print n+0}' "$results"/*)
failures=$(awk '/^  \[FAIL\]/ {n++} END {print n+0}' "$results"/*)
# Each background check prints exactly one verdict; a check that died
# without one is a failure, not a smaller count.
if [ "$checks" -ne "$n" ]; then
    echo "  [FAIL] $n check(s) ran but $checks verdict(s) came back" >&2
    failures=$((failures + 1))
fi

echo ""
if [ "$failures" -eq 0 ]; then
    echo "router-alive-probe: $checks check(s) passed"
    exit 0
fi
echo "router-alive-probe: $failures of $checks check(s) FAILED" >&2
exit 1

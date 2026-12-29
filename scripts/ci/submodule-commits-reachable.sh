#!/usr/bin/env bash
#
# Every recorded submodule pin must be OBTAINABLE FROM ITS REMOTE.
#
# The sibling of `submodule-pins-check.sh`: that one asks whether a pin moved
# the right DIRECTION, this one asks whether the commit it names exists
# anywhere a clone can reach.
#
# WHY THIS EXISTS. AGENTS.md's first submodule rule is "push the submodule
# commit BEFORE the superproject pins it", and the reason is that nothing
# downstream can recover from getting it wrong: a pin naming an unpushed commit
# is a repository that only builds on the machine that made it. Every clone and
# every CI run dies at `git submodule update` with `reference is not a tree`,
# and the superproject commit has to be rewritten or reverted, because a pin
# cannot point at nothing.
#
# The rule was written down and nothing enforced it. `git push` is happy to
# publish a superproject commit whose gitlink names a commit that exists only
# in someone's working tree.
#
# WHAT "REACHABLE" MEANS HERE, precisely. Not "present in my clone" — that is
# exactly the state a bad pin produces on the machine that made it, so a local
# `cat-file -e` would pass on the one host where the bug is invisible. The
# question is whether a FRESH clone can get it, so it is asked of the REMOTE,
# with the same operation `git submodule update` performs: fetch the sha from
# the URL.
#
# Note this also passes for a commit on no branch but reachable from one, and
# fails for a commit on no ref at all — which is correct, because that is
# precisely what a clone can and cannot obtain.
#
# A FALSE ALARM THIS AVOIDS. A submodule clone's fetch refspec is often
# NARROWED (ours carry `+refs/heads/main:...` plus one branch), so a plain
# `git fetch` in the submodule does not see commits on other branches and a
# local lookup reports "missing" for a commit that is perfectly well published.
# That misreading happened while writing this, and cost a wrong claim that main
# pinned an unpushed commit. Asking the remote for the sha directly is immune:
# it does not depend on which refs the local clone chose to track.
#
# Usage:
#   scripts/ci/submodule-commits-reachable.sh [--rev <commit>]
#       [--changed <baseline-ref>] [--memo <file>]
#
#   With no argument every pin HEAD records is checked. `--rev <commit>` reads
#   the pins (and .gitmodules) of that commit instead: the pre-push hook passes
#   each pushed ref's sha, since the push publishes that commit, not the
#   checkout's HEAD. `--changed <ref>` checks only pins that DIFFER from that
#   ref, so the cost is proportional to what the push actually moves; an
#   unchanged pin was already published or the repo would not build today.
#   `--memo <file>` records each (url, pin) served and skips it next time: the
#   hook shares one memo across a push's refs, so a pin is fetched once.
#
# Exit: 0 all reachable (or nothing to check), 1 a pin is unreachable,
#       2 the network is unavailable and the check could not be performed.
set -uo pipefail

# This script builds throwaway repositories, so an inherited repository-local
# git environment (GIT_DIR and friends) silently redirects that work into the
# CALLER'S repository — `git init <tmp>` rewrites the caller's config,
# `git -C <tmp> update-index --add` stages into the caller's index. Observed as
# a pre-push hook that corrupted the repo it was guarding (issue 0986). Cleared
# here because every git invocation below names its target explicitly.
# shellcheck source=scripts/lib/git-hook-env.sh
. "$(cd "$(dirname "${BASH_SOURCE[0]}")/../lib" && pwd)/git-hook-env.sh"
# shellcheck source=scripts/lib/grep-q.sh
. "$(cd "$(dirname "${BASH_SOURCE[0]}")/../lib" && pwd)/grep-q.sh"
# shellcheck source=scripts/lib/git-history.sh
. "$(cd "$(dirname "${BASH_SOURCE[0]}")/../lib" && pwd)/git-history.sh"
nros_clear_inherited_git_env

# One probe fetch, classified (GitHub #7131). Run through `net-retry.sh` by the
# loop below, so a network failure is tried again and a missing commit is not:
#   --fetch-one <probe-repo> <url> <sha> <err-file>
# exits 0 when the remote serves the sha, 75 (EX_TEMPFAIL) when git could not
# ask it, and 1 when it answered and the commit is not there. git's own
# message goes to <err-file>, for the report.
#
# The network list grew from the 2026-12-18/19 outages: a merge group was
# ejected over "SSL connection timeout" cloning two submodules, which this
# gate then reported as a skip it could not recover from.
if [ "${1:-}" = "--fetch-one" ]; then
    probe="$2" url="$3" sha="$4" errfile="$5"
    # `--depth=1`: the question is existence, not history. Nothing is kept.
    # `--filter=tree:0` (GitHub #6999's measurement): a shallow fetch of a
    # commit still downloads its whole tree, ~550 MB written and 73 s over the
    # 19 pins, 43 MB for qemu alone, on every push. With the filter the remote
    # sends the commit object only: 0.5 s and 136 KB for qemu, and the same
    # "not our ref" answer for a commit it does not have. A filter needs a
    # NAMED remote the repo treats as its promisor, so the probe repo has one,
    # pointed at each url in turn. A server without filter support ignores the
    # filter and serves the full commit, the old cost, never a wrong answer.
    git -C "$probe" config remote.probe.url "$url" >"$errfile" 2>&1 || exit 75
    if git -C "$probe" fetch --quiet --depth=1 --filter=tree:0 --no-tags probe "$sha" >"$errfile" 2>&1; then
        exit 0
    fi
    case "$(cat "$errfile")" in
        *"Could not resolve host"*|*"unable to access"*|*"Connection timed out"* \
        |*"Operation timed out"*|*"network is unreachable"*|*"Temporary failure"* \
        |*"SSL connection timeout"*|*"Connection refused"*|*"early EOF"* \
        |*"bad pack header"*|*"GnuTLS recv error"*|*"non-properly terminated"* \
        |*"unexpected disconnect"*|*"The requested URL returned error: 5"* \
        |*"shallow file has changed"*)
            # `shallow file has changed since we read it` belongs here and not
            # with a missing commit: it is the PROBE repo failing locally, not
            # the remote answering. Reported as unreachable it becomes the
            # exact false, specific accusation the loop below exists to
            # prevent — "push the submodule commit first" for a commit that is
            # already published — and it blocks the push with no honest remedy.
            exit 75 ;;
    esac
    exit 1
fi


# Prove the two verdicts on every run, against a LOCAL remote.
#
# `check-gate-selftests` requires this and is right to: the whole value here is
# a negative control, and one that only ever ran by hand during development
# decays into a comment. It is also the half most likely to rot silently — a
# refactor that made every pin "reachable" would look like a green gate.
#
# `file://` rather than the network, so the selftest costs milliseconds, works
# offline, and does not depend on any host being up. The code path exercised is
# the real one: same `git fetch --depth=1 <url> <sha>`.
selftest() {
    local tmp good bad out rc
    tmp="$(mktemp -d)" || return 1
    (
        set -e
        export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t
        export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
        git init -q "$tmp/dep.git" --bare
        git init -q "$tmp/work"
        git -C "$tmp/work" commit -q --allow-empty -m one
        git -C "$tmp/work" push -q "$tmp/dep.git" HEAD:refs/heads/main
    ) >/dev/null 2>&1 || { rm -rf "$tmp"; return 1; }
    good="$(git -C "$tmp/work" rev-parse HEAD)"
    bad="0123456789abcdef0123456789abcdef01234567"

    _mk_super() {
        rm -rf "$tmp/super"
        (
            set -e
            export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t
            export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
            git init -q "$tmp/super"
            printf '[submodule "dep"]\n\tpath = dep\n\turl = %s\n' "$tmp/dep.git" \
                > "$tmp/super/.gitmodules"
            git -C "$tmp/super" add .gitmodules
            git -C "$tmp/super" update-index --add --cacheinfo "160000,$1,dep"
            git -C "$tmp/super" commit -q -m pin
        ) >/dev/null 2>&1
    }

    local ok=0 fail=0
    _mk_super "$good"
    out="$(cd "$tmp/super" && NROS_SUBMODULE_REACH_SELFTEST=1 bash "$self" 2>&1)"; rc=$?
    if [ "$rc" -eq 0 ]; then ok=$((ok+1)); else
        fail=$((fail+1)); echo "  FAIL selftest: a published pin was rejected: $out" >&2
    fi

    _mk_super "$bad"
    out="$(cd "$tmp/super" && NROS_SUBMODULE_REACH_SELFTEST=1 bash "$self" 2>&1)"; rc=$?
    if [ "$rc" -eq 1 ]; then ok=$((ok+1)); else
        fail=$((fail+1))
        echo "  FAIL selftest: an UNREACHABLE pin was accepted (rc=$rc). This gate" >&2
        echo "       cannot fail, so it is reporting nothing: $out" >&2
    fi

    # A non-HEAD commit is read as ITSELF (GitHub #8064). HEAD pins a published
    # commit, branch `other` an unpublished one: asked about `other`, the check
    # must refuse, which reading HEAD's pins could never do.
    _mk_super "$good"
    (
        set -e
        export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t
        export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
        git -C "$tmp/super" update-index --cacheinfo "160000,$bad,dep"
        git -C "$tmp/super" commit -q -m unpublished
        git -C "$tmp/super" branch other
        git -C "$tmp/super" reset -q --hard HEAD~1
    ) >/dev/null 2>&1
    out="$(cd "$tmp/super" && NROS_SUBMODULE_REACH_SELFTEST=1 bash "$self" --rev other 2>&1)"; rc=$?
    if [ "$rc" -eq 1 ]; then ok=$((ok+1)); else
        fail=$((fail+1))
        echo "  FAIL selftest: --rev other read HEAD's published pin, not the branch's (rc=$rc): $out" >&2
    fi

    # The memo: a pin verified once is not fetched again in the same push.
    : > "$tmp/memo"
    out="$(cd "$tmp/super" && NROS_SUBMODULE_REACH_SELFTEST=1 bash "$self" --rev HEAD --memo "$tmp/memo" 2>&1)"; rc=$?
    out2="$(cd "$tmp/super" && NROS_SUBMODULE_REACH_SELFTEST=1 bash "$self" --rev HEAD --memo "$tmp/memo" 2>&1)"; rc2=$?
    case "$rc $rc2 $out2" in
        "0 0 "*"OK — 0 pin(s)"*"1 already verified by this push"*) ok=$((ok+1)) ;;
        *) fail=$((fail+1))
           echo "  FAIL selftest: the memo did not spare a second fetch (rc $rc/$rc2): $out2" >&2 ;;
    esac

    rm -rf "$tmp"
    if [ "$fail" -gt 0 ]; then
        echo "submodule-commits-reachable: SELFTEST FAILED ($fail of $((ok+fail)))" >&2
        return 1
    fi
    echo "submodule-commits-reachable --selftest: 4 case(s) OK (published accepted, unreachable rejected, a non-HEAD rev read as itself, memo spares a refetch)"
    return 0
}

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
self="$here/$(basename "${BASH_SOURCE[0]}")"
if [ -n "${CI:-}" ]; then attempts=4; else attempts=2; fi

changed_against=""
rev=""
memo=""
while [ "$#" -gt 0 ]; do
    case "$1" in
        --changed|--rev|--memo)
            if [ -z "${2:-}" ]; then
                echo "submodule-commits-reachable: $1 needs a value" >&2
                exit 1
            fi
            case "$1" in
                --changed) changed_against="$2" ;;
                --rev) rev="$2" ;;
                --memo) memo="$2" ;;
            esac
            shift 2 ;;
        *) echo "submodule-commits-reachable: unknown argument $1" >&2; exit 1 ;;
    esac
done

# The env var stops the selftest's own child invocations from recursing. A
# push asks once per ref; the selftest's verdict is the same for each, so a
# memo that already holds it skips the rerun.
if [ -z "${NROS_SUBMODULE_REACH_SELFTEST:-}" ]; then
    memo_rc=1
    if [ -n "$memo" ] && [ -f "$memo" ]; then
        nros_grep_q -x '# selftest ok' "$memo"; memo_rc=$?
    fi
    case "$memo_rc" in
        0) ;;
        1) selftest || exit 1
           [ -z "$memo" ] || echo '# selftest ok' >> "$memo" ;;
        *) echo "submodule-commits-reachable: could not read the memo $memo" >&2; exit 1 ;;
    esac
fi

repo_root="$(git rev-parse --show-toplevel)"
cd "$repo_root" || exit 1

if [ -n "$rev" ]; then
    if ! git rev-parse --verify --quiet "$rev^{commit}" >/dev/null; then
        echo "submodule-commits-reachable: --rev $rev is not a commit here" >&2
        exit 1
    fi
    # The pushed commit's OWN .gitmodules: a branch that adds a submodule or
    # moves its URL is checked against what it declares, not what HEAD does.
    gitmodules=(--blob "$rev:.gitmodules")
    git cat-file -e "$rev:.gitmodules" 2>/dev/null || gitmodules=()
else
    rev=HEAD
    gitmodules=(-f .gitmodules)
    [ -f .gitmodules ] || gitmodules=()
fi
if [ "${#gitmodules[@]}" -eq 0 ]; then
    echo "submodule-commits-reachable: no submodules declared"
    exit 0
fi

# `git config` over .gitmodules rather than `git submodule foreach`: this must
# work from a checkout where a submodule is UNINITIALISED, which is the normal
# state for most of them here (RFC-0060 keeps layer-3 uninitialised on purpose)
# and is also the state a reviewer's fresh clone is in.
# One read for every name's path and url. `git config` exits 1 when nothing
# matches, which is "no submodules", answered below.
cfg="$(git config "${gitmodules[@]}" --get-regexp '^submodule\..*\.(path|url)$')" || cfg=""
declare -A path_by_name=() url_by_name=() url_of=()
while read -r key value; do
    [ -n "$key" ] || continue
    case "$key" in
        *.path) name="${key#submodule.}"; path_by_name[${name%.path}]="$value" ;;
        *.url)  name="${key#submodule.}"; url_by_name[${name%.url}]="$value" ;;
    esac
done <<< "$cfg"
paths=()
for name in "${!path_by_name[@]}"; do
    [ -n "${url_by_name[$name]:-}" ] || continue
    path="${path_by_name[$name]}"
    paths+=("$path")
    url_of[$path]="${url_by_name[$name]}"
done
if [ "${#paths[@]}" -eq 0 ]; then
    echo "submodule-commits-reachable: no submodules declared"
    exit 0
fi

scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
git init -q --bare "$scratch/probe" || exit 1
git -C "$scratch/probe" config extensions.partialClone probe || exit 1

bad=0
checked=0
skipped_unchanged=0
skipped_memo=0
network_failed=0

mapfile -t paths < <(printf '%s\n' "${paths[@]}" | sort)

# The pins of the commit being published, and of the baseline: one `ls-tree`
# each, over every path. Reading `HEAD` here, whatever the push carried, is
# what GitHub #8064 measured: a multi-ref push checked the checkout's pins
# once per ref and never a non-HEAD branch's own.
declare -A pin_of=() base_of=()
# Bounded like the baseline read (issue 2442): the pushed commit is local, so
# this is a local read, but a filtered clone could still fetch its tree.
if ! tree="$(nros_git_history_run "$NROS_GIT_HISTORY_TIMEOUT_S" ls-tree "$rev" -- "${paths[@]}")"; then
    echo "submodule-commits-reachable: could not read the gitlinks of $rev" >&2
    exit 1
fi
while read -r _mode type sha path; do
    [ "$type" = commit ] && pin_of[$path]="$sha"
done <<< "$tree"
if [ -n "$changed_against" ]; then
    # Bounded (issue 2442). A read that fails leaves a path's base empty, so
    # the pin is CHECKED rather than skipped: fail closed.
    base_tree="$(nros_git_history_run "$NROS_GIT_HISTORY_TIMEOUT_S" ls-tree "$changed_against" -- "${paths[@]}" 2>/dev/null)" || base_tree=""
    while read -r _mode type sha path; do
        [ "$type" = commit ] && base_of[$path]="$sha"
    done <<< "$base_tree"
fi

# Each (url, pin) is asked once per memo: the hook passes one memo file for the
# whole push, so N refs sharing a pin cost one fetch, not N.
declare -A verified=()
if [ -n "$memo" ] && [ -f "$memo" ]; then
    while read -r m_url m_pin; do
        [ -n "$m_pin" ] && verified["$m_url $m_pin"]=1
    done < "$memo"
fi

for path in "${paths[@]}"; do
    url="${url_of[$path]}"
    pin="${pin_of[$path]:-}"
    [ -n "$pin" ] || continue

    if [ -n "$changed_against" ] && [ "${base_of[$path]:-}" = "$pin" ]; then
        skipped_unchanged=$((skipped_unchanged + 1))
        continue
    fi
    if [ -n "${verified["$url $pin"]:-}" ]; then
        skipped_memo=$((skipped_memo + 1))
        continue
    fi

    checked=$((checked + 1))
    # Retried only when git could not ask (exit 75, or an attempt that hit its
    # deadline): a missing commit is an answer and returns at once. Four
    # attempts in CI, where an outage ejects a merge group; two at a desk,
    # where the pre-push hook would otherwise hold an offline laptop 210 s.
    rc=0
    bash "$here/net-retry.sh" --attempts "$attempts" --timeout 300 --retry-on 75 -- \
        bash "$self" --fetch-one "$scratch/probe" "$url" "$pin" "$scratch/err" || rc=$?
    err="$(cat "$scratch/err" 2>/dev/null)"
    if [ "$rc" -eq 0 ]; then
        [ -z "$memo" ] || printf '%s %s\n' "$url" "$pin" >> "$memo"
        verified["$url $pin"]=1
        continue
    fi
    # Tell a network failure apart from a missing commit. Reporting "not
    # pushed" for an offline laptop would be a false and very specific
    # accusation, and the remedy it implies (push the submodule) is wrong.
    if [ "$rc" -eq 75 ] || [ "$rc" -eq 124 ]; then
        echo "submodule-commits-reachable: COULD NOT ASK while checking $path" >&2
        echo "  $err" >&2
        network_failed=1
        break
    fi
    bad=$((bad + 1))
    echo "[FAIL] $path pins $pin, which $url cannot serve." >&2
    echo "       A clone cannot obtain it, so this commit builds only where it was made." >&2
    echo "       Push the submodule commit FIRST, then pin it (AGENTS.md, Submodules #1):" >&2
    echo "         git -C $path push <remote> <branch>" >&2
    echo "       git said: $err" >&2
done

if [ "$network_failed" -eq 1 ]; then
    echo "submodule-commits-reachable: SKIPPED — cannot ask the remotes." >&2
    exit 2
fi

if [ "$bad" -gt 0 ]; then
    echo "" >&2
    echo "submodule-commits-reachable: $bad unreachable pin(s)." >&2
    exit 1
fi

msg="submodule-commits-reachable: OK — $checked pin(s) served by their remotes"
if [ "$skipped_unchanged" -gt 0 ]; then
    msg="$msg ($skipped_unchanged unchanged, not re-checked)"
fi
if [ "$skipped_memo" -gt 0 ]; then
    msg="$msg ($skipped_memo already verified by this push)"
fi
echo "$msg"
exit 0

#!/usr/bin/env bash
# issue 2583 -- the pre-push hook reads each ref line's <local-sha> as a commit
# only when the push publishes one. A deletion (`git push --delete <ref>`)
# carries an all-zero local sha: it must pass without arming any check, while
# a branch update that moves a pin backward is still refused.
#
# Runs the REAL hook in a scratch repository whose three checks
# (diag codes, submodule pins, submodule reachability) are stubs
# that log their arguments, so each case asserts both the verdict and which
# checks ran with which shas. `NROS_SKIP_PREPUSH_CHECKS=1` keeps the fast tier
# out. Buildless, tmpdir, <1 s.
#
# The scratch repository has NO scripts/ci/issue-ids-check.sh (phase-596
# W11g retired the hook's duplicate-issue-id guard). The hook once exited 0,
# skipping every later check, when that script was missing, so the refused
# backward pin below also proves the hook no longer depends on it.

set -uo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
failures=0
checks=0
ok()   { echo "  [ok]   $1"; checks=$((checks + 1)); }
fail() { echo "  [FAIL] $1" >&2; failures=$((failures + 1)); checks=$((checks + 1)); }

# shellcheck source=scripts/lib/git-hook-env.sh
. "$repo_root/scripts/lib/git-hook-env.sh"
# shellcheck source=scripts/lib/grep-q.sh
. "$repo_root/scripts/lib/grep-q.sh"
nros_clear_inherited_git_env

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
r="$work/repo"
mkdir -p "$r/.githooks" "$r/scripts/ci" "$r/scripts/lib"
git init -q "$r"
cp "$repo_root/.githooks/pre-push" "$r/.githooks/pre-push"
cp "$repo_root/scripts/lib/git-hook-env.sh" "$r/scripts/lib/git-hook-env.sh"
log="$work/calls.log"
# A stub fails, as the real script does ("could not read the gitlinks at
# '0000…'"), when handed an all-zero sha: that is the refusal issue 2583 hit.
for name in diag-codes-check submodule-pins-check submodule-commits-reachable; do
    printf '#!/usr/bin/env bash\necho "%s $*" >> "%s"\nfor a in "$@"; do case "$a" in *[!0]*|"") ;; *) exit 1 ;; esac; done\nexit "${STUB_%s_RC:-0}"\n' \
        "$name" "$log" "$(echo "$name" | tr 'a-z-' 'A-Z_')" > "$r/scripts/ci/$name.sh"
    chmod +x "$r/scripts/ci/$name.sh"
done

Z=0000000000000000000000000000000000000000
OLD=1111111111111111111111111111111111111111
NEW=2222222222222222222222222222222222222222

# hook <stdin> [VAR=value ...] -- run the hook; sets $rc and $out, resets the log.
hook() {
    local input="$1"; shift
    : > "$log"
    out="$(cd "$r" && printf '%s' "$input" \
        | env NROS_SKIP_PREPUSH_CHECKS=1 "$@" bash .githooks/pre-push origin 2>&1)"
    rc=$?
}
calls() { cat "$log"; }

# 1. A branch deletion alone: passes, and no check runs.
hook "(delete) $Z refs/heads/release/nros9 $OLD
"
[ "$rc" -eq 0 ] && ok "a branch deletion passes" || fail "a branch deletion was refused (rc $rc): $out"
[ -z "$(calls)" ] && ok "a branch deletion arms no check" || fail "a deletion ran: $(calls)"

# 2. NEGATIVE CONTROL: an update whose pin check refuses (a real rewind) is refused.
hook "refs/heads/x $NEW refs/heads/x $OLD
" STUB_SUBMODULE_PINS_CHECK_RC=1
[ "$rc" -ne 0 ] && ok "an update with a pin rewind is still refused" \
    || fail "a pin rewind was let through"
nros_grep_q -x "submodule-pins-check $OLD $NEW" "$log" \
    && ok "the pin check is asked about the remote and local shas" \
    || fail "pin check not called as expected: $(calls)"
case "$out" in *"a submodule pin would move backward"*) ok "the refusal says why" ;;
    *) fail "the refusal text is missing: $out" ;; esac

# 3. An ordinary update passes and runs the pin and reachability checks.
hook "refs/heads/x $NEW refs/heads/x $OLD
"
[ "$rc" -eq 0 ] && ok "an ordinary update passes" || fail "an ordinary update was refused: $out"
nros_grep_q "^submodule-commits-reachable --rev $NEW --memo [^ ]* --changed $OLD\$" "$log" \
    && ok "an update asks reachability about the pushed sha, against the remote sha" \
    || fail "reachability not asked: $(calls)"

# 4. A deletion beside an update: only the update's shas reach the checks.
hook "(delete) $Z refs/heads/gone $OLD
refs/heads/x $NEW refs/heads/x $OLD
"
[ "$rc" -eq 0 ] && ok "a deletion beside an update passes" || fail "mixed push refused: $out"
[ "$(grep -c '^submodule-pins-check ' "$log")" -eq 1 ] && nros_grep_q -x "submodule-pins-check $OLD $NEW" "$log" \
    && ok "only the update reaches the pin check" || fail "pin check calls: $(calls)"
nros_grep_q "$Z" "$log" && fail "a zero sha reached a check: $(calls)" \
    || ok "no check sees the deletion's zero sha"

# 5. A tag push arms no branch check, as before.
hook "refs/tags/v1 $NEW refs/tags/v1 $Z
"
[ "$rc" -eq 0 ] && [ -z "$(calls)" ] && ok "a tag push arms no check" \
    || fail "tag push: rc $rc, calls: $(calls)"

# 6. The REAL reachability script, end to end (GitHub #8064). Two new branches
# in one push: HEAD (`main`) pins a published commit, `other` pins one its
# remote cannot serve. The push publishes `other`, so it must be refused —
# reading the checkout's HEAD instead, as the hook once did, passes it.
r2="$work/repo2"
mkdir -p "$r2/.githooks" "$r2/scripts/ci"
git init -q "$r2"
cp "$repo_root/.githooks/pre-push" "$r2/.githooks/pre-push"
cp -r "$repo_root/scripts/lib" "$r2/scripts/lib"
cp "$repo_root/scripts/ci/submodule-commits-reachable.sh" "$repo_root/scripts/ci/net-retry.sh" "$r2/scripts/ci/"
for name in diag-codes-check submodule-pins-check; do
    printf '#!/usr/bin/env bash\nexit 0\n' > "$r2/scripts/ci/$name.sh"
    chmod +x "$r2/scripts/ci/$name.sh"
done
(
    set -e
    export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
    git init -q --bare "$work/dep.git"
    git init -q "$work/dep"
    git -C "$work/dep" commit -q --allow-empty -m one
    git -C "$work/dep" push -q "$work/dep.git" HEAD:refs/heads/main
    printf '[submodule "dep"]\n\tpath = dep\n\turl = %s\n' "$work/dep.git" > "$r2/.gitmodules"
    git -C "$r2" add .gitmodules .githooks scripts
    git -C "$r2" update-index --add --cacheinfo "160000,$(git -C "$work/dep" rev-parse HEAD),dep"
    git -C "$r2" commit -q -m published
    git -C "$r2" branch same
    git -C "$r2" update-index --cacheinfo "160000,0123456789abcdef0123456789abcdef01234567,dep"
    git -C "$r2" commit -q -m unpublished
    git -C "$r2" branch other
    git -C "$r2" reset -q --hard HEAD~1
) >/dev/null 2>&1 || fail "could not build the end-to-end scratch repository"
head2="$(git -C "$r2" rev-parse HEAD)"
other2="$(git -C "$r2" rev-parse other)"
hook2() {
    out="$(cd "$r2" && printf '%s' "$1" \
        | env NROS_SKIP_PREPUSH_CHECKS=1 bash .githooks/pre-push origin 2>&1)"
    rc=$?
}
hook2 "refs/heads/main $head2 refs/heads/main $Z
refs/heads/other $other2 refs/heads/other $Z
"
[ "$rc" -ne 0 ] && ok "a non-HEAD branch's unpublished pin refuses the push" \
    || fail "the non-HEAD branch's unpublished pin was let through: $out"
case "$out" in *"dep pins 0123456789abcdef"*) ok "the refusal names the branch's own pin" ;;
    *) fail "the refusal does not name the unpublished pin: $out" ;; esac

# 7. Two refs sharing a published pin pass. That the second is not fetched
# again is the script's own memo selftest; here, that the hook hands every
# ref of one push the SAME memo, which is what makes the memo span the push.
hook2 "refs/heads/main $head2 refs/heads/main $Z
refs/heads/same $head2 refs/heads/same $Z
"
[ "$rc" -eq 0 ] && ok "two refs with a published pin pass" || fail "a published pin was refused: $out"
hook "refs/heads/x $NEW refs/heads/x $OLD
refs/heads/y $NEW refs/heads/y $OLD
"
memos="$(sed -n 's/^submodule-commits-reachable .*--memo \([^ ]*\) .*/\1/p' "$log" | sort -u)"
[ "$(grep -c '^submodule-commits-reachable ' "$log")" -eq 2 ] && [ "$(printf '%s\n' "$memos" | wc -l)" -eq 1 ] && [ -n "$memos" ] \
    && ok "every ref of one push shares one memo" || fail "memo per ref: $(calls)"

echo "pre-push-refs: $checks checks, $failures failed"
[ "$failures" -eq 0 ]

# shellcheck shell=sh
# The oldest `just` this tree's justfiles parse with (GitHub #7224).
#
# The root justfile and the `check` module say `set lazy`: a variable is
# evaluated only when a recipe reads it. Without it every `just check <gate>`
# evaluated every backtick variable of the root and of every module first,
# about 430 processes a gate reads nothing of, once per gate, about 720 times
# per fast lane. `set lazy` arrived in just 1.47.0 and was stabilised in
# 1.48.0. An older `just` refuses the justfile with a parse error naming the
# setting, and nothing else; so the places a `just` comes from (activate.sh,
# scripts/bootstrap.sh, the runner doctor) check the version here and say
# what to install.
#
# POSIX sh: activate.sh sources this under sh, bash and zsh.

NROS_JUST_MIN_VERSION=1.48.0

# `nros_just_version_ok <version>`: whether <version> (`1.50.0`) is at least
# the floor. A version that does not parse is not ok.
nros_just_version_ok() {
    _nros_jf_v="$1"
    case "$_nros_jf_v" in
        [0-9]*.[0-9]*.[0-9]*) ;;
        *) return 1 ;;
    esac
    _nros_jf_low="$(printf '%s\n%s\n' "$NROS_JUST_MIN_VERSION" "$_nros_jf_v" | sort -t. -k1,1n -k2,2n -k3,3n | head -n1)"
    [ "$_nros_jf_low" = "$NROS_JUST_MIN_VERSION" ]
}

# `nros_just_floor_problem [just]`: one line saying what is wrong with the
# `just` on PATH (or the one named), or nothing when it is new enough. An
# absent `just` is not this check's problem: the callers report that their
# own way.
nros_just_floor_problem() {
    _nros_jf_bin="${1:-just}"
    command -v "$_nros_jf_bin" >/dev/null 2>&1 || return 0
    _nros_jf_have="$("$_nros_jf_bin" --version 2>/dev/null | awk '{print $2; exit}')"
    if nros_just_version_ok "$_nros_jf_have"; then
        return 0
    fi
    printf '%s\n' "$(command -v "$_nros_jf_bin") is just ${_nros_jf_have:-of an unknown version}; this tree needs just $NROS_JUST_MIN_VERSION or newer (its justfiles use \`set lazy\`). Install one: cargo install just --locked"
}

_nros_just_floor_self_test() {
    _nros_jf_fail=0
    for _nros_jf_case in "1.48.0 ok" "1.50.0 ok" "1.57.0 ok" "2.0.0 ok" "1.100.0 ok" \
        "1.47.1 no" "1.46.0 no" "0.9.9 no" "1.48 no" "garbage no" " no"; do
        _nros_jf_ver="${_nros_jf_case% *}"
        _nros_jf_want="${_nros_jf_case##* }"
        if nros_just_version_ok "$_nros_jf_ver"; then _nros_jf_got=ok; else _nros_jf_got=no; fi
        if [ "$_nros_jf_got" != "$_nros_jf_want" ]; then
            echo "just-floor self-test: '$_nros_jf_ver' read as $_nros_jf_got, want $_nros_jf_want" >&2
            _nros_jf_fail=1
        fi
    done
    # The floor is what the justfiles need, and the version CI installs must
    # meet it.
    _nros_jf_root="$(cd "$(dirname "$0")/../.." && pwd)"
    _nros_jf_pin="$(sed -n 's/^JUST_VERSION=//p' "$_nros_jf_root/scripts/ci/install-just.sh")"
    if ! nros_just_version_ok "$_nros_jf_pin"; then
        echo "just-floor self-test: scripts/ci/install-just.sh pins just $_nros_jf_pin, below the floor $NROS_JUST_MIN_VERSION" >&2
        _nros_jf_fail=1
    fi
    if ! grep -qx 'set lazy' "$_nros_jf_root/justfile"; then
        echo "just-floor self-test: the root justfile no longer says \`set lazy\`; lower the floor with it, or restore it" >&2
        _nros_jf_fail=1
    fi
    # An old `just` is named, with the floor and the remedy.
    _nros_jf_tmp="$(mktemp -d)"
    printf '#!/bin/sh\necho "just 1.40.0"\n' > "$_nros_jf_tmp/just"
    chmod +x "$_nros_jf_tmp/just"
    _nros_jf_said="$(nros_just_floor_problem "$_nros_jf_tmp/just")"
    printf '#!/bin/sh\necho "just 1.57.0"\n' > "$_nros_jf_tmp/just"
    _nros_jf_quiet="$(nros_just_floor_problem "$_nros_jf_tmp/just")"
    rm -rf "$_nros_jf_tmp"
    case "$_nros_jf_said" in
        *"just 1.40.0"*"$NROS_JUST_MIN_VERSION or newer"*"cargo install just"*) ;;
        *) echo "just-floor self-test: an old just was reported as '$_nros_jf_said'" >&2; _nros_jf_fail=1 ;;
    esac
    if [ -n "$_nros_jf_quiet" ]; then
        echo "just-floor self-test: a new enough just was reported: '$_nros_jf_quiet'" >&2
        _nros_jf_fail=1
    fi
    [ "$_nros_jf_fail" -eq 0 ] && echo "just-floor self-test: OK (floor $NROS_JUST_MIN_VERSION, CI pin $_nros_jf_pin)"
    return "$_nros_jf_fail"
}

case "${1:-}" in
    --self-test) _nros_just_floor_self_test; exit $? ;;
esac

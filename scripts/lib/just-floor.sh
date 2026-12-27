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
# POSIX sh: activate.sh sources this under sh, bash and zsh. Its negative
# controls are scripts/check/check-just-floor.py's.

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

#!/usr/bin/env bash
# Build-stage fixture for `tests/chibios_start_stop_entry.rs` (GitHub #7728): a
# ChibiOS start/stop image and the host firmware that owns `main` and links it.
#
#   build.sh <out-dir>
#
# The `fixture-script` builder's script for the `start_stop_entry_chibios`
# `[[compile_check_fixture]]` row. The host builds ChibiOS ITSELF, with its own
# chconf.h, and the image is built against the host's kernel (the
# `chibios.host_*` knobs its system.toml states), as ArduPilot builds it: the
# image's archive carries the nano-ros port and nothing of the kernel, HAL or
# startup. Built twice, so the layout path is proven rather than assumed:
#
#   host.elf        the board's own chconf.h
#   host-debug.elf  the same with CH_DBG_FILL_THREADS and
#                   CH_DBG_ENABLE_STACK_CHECK on, as ArduPilot's flight config
#                   has them
#   host-st16.elf   the board's config with a 16-bit system timer
#                   (CH_CFG_ST_RESOLUTION 16, so 16-bit intervals), as most
#                   ArduPilot boards run it (GitHub #8098)
#   host.elf.d      their dep-info: cargo's for each staticlib plus main.c
#
# Each archive and ELF is checked against the board's `[board.link]` lists
# (`nros board check-link`): the archive defines nothing the host owns and
# references nothing the host does not wrap, the ELF holds nothing forbidden.
# Three negative controls, each beside its positive: an ELF defining `fopen`,
# an archive defining the kernel, and the port compiled against a host config
# (CH_DBG_STATISTICS on) whose thread_t is not the stated one -- each must be
# refused, naming the offender.
#
# ChibiOS is fetched into the store, never committed, and the ELFs are
# internal test results, never published.
set -euo pipefail

out_dir="${1:?usage: build.sh <out-dir>}"
mkdir -p "$out_dir"
# Absolute: the image's system.toml states paths under it.
out_dir="$(cd "$out_dir" && pwd)"
script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/../../../../.." && pwd)"
# shellcheck source=../../../../../scripts/build/cargo.sh
source "$repo_root/scripts/build/cargo.sh"
# shellcheck source=../../../../../scripts/lib/grep-q.sh
source "$repo_root/scripts/lib/grep-q.sh"

echo "== start-stop-entry-chibios fixture =="
cli="$(nros_cli_bin)" || {
    echo "start-stop-entry-chibios: nros CLI not found (just setup-cli)" >&2
    exit 2
}
board_dir="$repo_root/packages/boards/nros-board-nucleo-h753zi-chibios"
if ! chibios="$("$cli" locate chibios 2>/dev/null)" || [ ! -d "$chibios/os" ]; then
    echo "start-stop-entry-chibios: ChibiOS not provisioned (just chibios setup)" >&2
    exit 2
fi
# picolibc, the C library a ChibiOS host firmware links (ArduPilot builds its
# own on every ChibiOS board), through the one ladder: PICOLIBC_ARM_DIR (an
# apt install's /usr/lib/picolibc/arm-none-eabi), then the store
# (`nros setup --tool picolibc-arm-none-eabi`).
if ! picolibc="$("$cli" locate tool picolibc-arm-none-eabi 2>/dev/null)"; then
    picolibc=""
fi
picolibc_lib="$picolibc/lib/thumb/v7e-m+fp/hard"
if [ -z "$picolibc" ] || [ ! -f "$picolibc_lib/libc.a" ] || [ ! -f "$picolibc/include/stdio.h" ]; then
    echo "start-stop-entry-chibios: picolibc for arm-none-eabi not found" \
        "(nros setup --tool picolibc-arm-none-eabi, or set PICOLIBC_ARM_DIR)" >&2
    exit 2
fi
arch=(-mcpu=cortex-m7 -mthumb -mfloat-abi=hard -mfpu=fpv5-sp-d16)
gcc_include="$(arm-none-eabi-gcc -print-file-name=include)"
mkdir -p "$out_dir"
rm -rf "$out_dir"/ws-* "$out_dir"/conf-* "$out_dir"/probe-* "$out_dir"/neg-* \
    "$out_dir/host.elf" "$out_dir/host-debug.elf" "$out_dir/host-st16.elf" "$out_dir/host.elf.d"

# The debug configuration: the board's, with the two thread debug options on.
mkdir -p "$out_dir/conf-debug"
cp "$board_dir/config/"*.h "$out_dir/conf-debug/"
sed -i -E 's/^(#define CH_DBG_(FILL_THREADS|ENABLE_STACK_CHECK)[[:space:]]+)FALSE/\1TRUE/' \
    "$out_dir/conf-debug/chconf.h"
for opt in CH_DBG_FILL_THREADS CH_DBG_ENABLE_STACK_CHECK; do
    rc=0
    nros_grep_q -E "^#define $opt[[:space:]]+TRUE" "$out_dir/conf-debug/chconf.h" || rc=$?
    case $rc in
        0) ;;
        1)
            echo "FAIL: could not turn $opt on in the debug chconf.h" >&2
            exit 1
            ;;
        *)
            echo "FAIL: grep could not read $out_dir/conf-debug/chconf.h" >&2
            exit 1
            ;;
    esac
done

# host_flags <confdir>: sets `incs`, `csrc`, `asrc`, `lddir` and `hflags` --
# what the host compiles ChibiOS with, from the same make fragments the
# board's own build reads.
host_flags() {
    local confdir="$1" lists
    if ! lists="$(make -s -f "$board_dir/chibios-sources.mk" "CHIBIOS=$chibios" \
        "CONFDIR=$confdir" print)"; then
        echo "FAIL: listing ChibiOS's sources for $confdir failed" >&2
        exit 1
    fi
    incs=()
    for d in $(printf '%s\n' "$lists" | sed -n 's/^INC //p'); do
        incs+=("$d")
    done
    # read-a-one-line: the lister prints ONE `CSRC` line, every source on it.
    read -r -a csrc <<< "$(printf '%s\n' "$lists" | sed -n 's/^CSRC //p')"
    # read-a-one-line: the ASM lines are joined into one by `tr` before the read.
    read -r -a asrc <<< "$(printf '%s\n' "$lists" | sed -n 's/^ASM[X]*SRC //p' | tr '\n' ' ')"
    lddir="$(printf '%s\n' "$lists" | sed -n 's/^LDDIR //p' | awk '{print $NF}')"
    hflags=("${arch[@]}" -O2 -fomit-frame-pointer -ffunction-sections -fdata-sections
        -fno-common -nostdinc -isystem "$picolibc/include" -isystem "$gcc_include"
        -DCORTEX_USE_FPU=TRUE -I "$confdir")
    for d in "${incs[@]}"; do
        hflags+=(-I "$d")
    done
}

# probe_sizes <name>: the layout the host's compiler gives the three kernel
# objects the port stores, as `sz_thread`, `sz_mutex`, `sz_semaphore` -- what
# an ArduPilot build reports for its own config, stated by the image.
probe_sizes() {
    local name="$1" probe="$out_dir/probe-$1"
    mkdir -p "$probe"
    printf '%s\n' '#include "ch.h"' \
        'char nros_sz_thread[sizeof(thread_t)];' \
        'char nros_sz_mutex[sizeof(mutex_t)];' \
        'char nros_sz_semaphore[sizeof(semaphore_t)];' > "$probe/probe.c"
    arm-none-eabi-gcc "${hflags[@]}" -c "$probe/probe.c" -o "$probe/probe.o"
    local syms
    syms="$(arm-none-eabi-nm -S --defined-only "$probe/probe.o")"
    size_of() {
        local hex
        hex="$(printf '%s\n' "$syms" | awk -v s="nros_sz_$1" '$4 == s {print $2}')"
        [ -n "$hex" ] || {
            echo "FAIL: the $name size probe reports no $1" >&2
            exit 1
        }
        printf '%d' "0x$hex"
    }
    sz_thread="$(size_of thread)"
    sz_mutex="$(size_of mutex)"
    sz_semaphore="$(size_of semaphore)"
    echo "start-stop-entry-chibios: $name layout thread_t=$sz_thread mutex_t=$sz_mutex" \
        "semaphore_t=$sz_semaphore"
}

# link_host <out> [cflags...]: the host firmware -- its main.c and ChibiOS
# itself -- linked against the image's archive `$lib`. picolibc's headers and
# libc.a, no startup files and no spec file: ChibiOS's startup is the host's
# own. libgcc comes last, after the image's archive has answered the unwind
# personality its Rust objects name (`c/no_unwind.c`), so libgcc's unwinder,
# and the `abort` it calls, stay out.
link_host() {
    local out="$1"
    shift
    arm-none-eabi-gcc "${hflags[@]}" -Wall -Wextra "$@" \
        -I "$repo_root/packages/platform/nros-platform/include" \
        -I "$repo_root/packages/platform/nros-platform-api/include" \
        -nostartfiles -nostdlib -T STM32H743xI.ld -L "$lddir" \
        -Wl,--defsym=__process_stack_size__=0x4000 -Wl,--defsym=__main_stack_size__=0x800 \
        -Wl,-u,_vectors -Wl,-u,Reset_Handler -Wl,--gc-sections -Wl,--wrap=printf \
        -o "$out" "$script_dir/host/main.c" "${csrc[@]}" "${asrc[@]}" \
        "$lib" "$picolibc_lib/libc.a" -lgcc
}

# build_variant <name> <confdir> <elf> [ceiling]: the image against that host
# config, stating `ceiling` as its priority ceiling when given, and the host
# linked against it. Sets `lib`.
build_variant() {
    local name="$1" confdir="$2" elf="$3" ceiling_line=""
    if [ -n "${4:-}" ]; then
        ceiling_line="priority_ceiling = $4"
    fi
    host_flags "$confdir"
    probe_sizes "$name"
    local ws="$out_dir/ws-$name"
    mkdir -p "$ws"
    cp -r "$script_dir/src" "$script_dir/.colcon_workspace" "$ws/"
    local inc_list
    inc_list="$(IFS=:; printf '%s' "${incs[*]}")"
    find "$ws" -type f -exec grep -lZ '@NROS_REPO_DIR@' {} + 2>/dev/null \
        | xargs -0 -r sed -i -e "s#@NROS_REPO_DIR@#$repo_root#g" || true
    # The host kernel's knobs, per build (the tracked system.toml states none).
    {
        printf '\n[image.ss.knobs.chibios]\n'
        printf 'host_config_dir = "%s"\n' "$confdir"
        printf 'host_include_dirs = "%s"\n' "$inc_list"
        printf 'host_sizeof_thread = %s\n' "$sz_thread"
        printf 'host_sizeof_mutex = %s\n' "$sz_mutex"
        printf 'host_sizeof_semaphore = %s\n' "$sz_semaphore"
        if [ -n "$ceiling_line" ]; then
            printf '%s\n' "$ceiling_line"
        fi
    } >>"$ws/src/ss_bringup/system.toml"
    (cd "$ws" && "$cli" configure)
    # GitHub #8348 -- the entry is GENERATED: no `src/ss_entry` exists, and
    # `nros build` writes the start/stop staticlib for this board-run board
    # (its descriptor lists the shape) and builds it. The archive is the one
    # `nros build` names; it has no author's path to look in.
    local build_log="$out_dir/nros-build-$name.log" libs
    if ! (cd "$ws" && "$cli" build ss_bringup:ss) >"$build_log" 2>&1; then
        cat "$build_log" >&2
        echo "FAIL: \`nros build\` of the generated start/stop entry failed" >&2
        exit 1
    fi
    mapfile -t libs < <(find "$ws/build" -path '*/deps' -prune -o \
        -path '*/thumbv7em-none-eabihf/*' -name 'libss_entry.a' -print)
    wait $! || {
        echo "FAIL: listing the generated entry's archive under $ws/build failed" >&2
        exit 1
    }
    [ "${#libs[@]}" -eq 1 ] || {
        echo "FAIL: \`nros build\` left ${#libs[@]} libss_entry.a archives, not one" >&2
        exit 1
    }
    lib="${libs[0]}"
    link_host "$elf"
    # What the board's firmware refuses, on both sides of the host's link.
    "$cli" board check-link nucleo-h753zi-chibios "$lib"
    "$cli" board check-link nucleo-h753zi-chibios "$elf"
}

# expect_refused <what> <needle> <log> <cmd...>: the command must FAIL and its
# output must name <needle>. A check that passed it would pass anything.
expect_refused() {
    local what="$1" needle="$2" log="$3"
    shift 3
    if "$@" > "$log" 2>&1; then
        echo "FAIL: $what was not refused" >&2
        exit 1
    fi
    local rc=0
    nros_grep_q "$needle" "$log" || rc=$?
    case $rc in
        0) ;;
        1)
            cat "$log" >&2
            echo "FAIL: the refusal of $what does not name $needle" >&2
            exit 1
            ;;
        *)
            echo "FAIL: grep could not read $log" >&2
            exit 1
            ;;
    esac
}

build_variant debug "$out_dir/conf-debug" "$out_dir/host-debug.elf" 57
lib_debug="$lib"
# GitHub #8098 -- the board's config with a 16-bit system timer: the image is
# built against it (the board shim accepts 16 bits on a host's kernel), and
# the host checks the port's clock, sleep, timed wait and timers across its
# 65.5 ms wraps.
mkdir -p "$out_dir/conf-st16"
cp "$board_dir/config/"*.h "$out_dir/conf-st16/"
sed -i -E 's/^(#define CH_CFG_ST_RESOLUTION[[:space:]]+)32$/\116/' "$out_dir/conf-st16/chconf.h"
rc=0
nros_grep_q -E '^#define CH_CFG_ST_RESOLUTION[[:space:]]+16$' "$out_dir/conf-st16/chconf.h" || rc=$?
case $rc in
    0) ;;
    1)
        echo "FAIL: could not set CH_CFG_ST_RESOLUTION 16 in the st16 chconf.h" >&2
        exit 1
        ;;
    *)
        echo "FAIL: grep could not read $out_dir/conf-st16/chconf.h" >&2
        exit 1
        ;;
esac
build_variant st16 "$out_dir/conf-st16" "$out_dir/host-st16.elf"
lib_st16="$lib"
build_variant board "$board_dir/config" "$out_dir/host.elf"

# Negative control 1: the host with an `fopen` in it.
# (`-u` keeps the otherwise unreferenced function past --gc-sections.)
mkdir -p "$out_dir/neg-fopen"
link_host "$out_dir/neg-fopen/host.elf" -DNROS_FIXTURE_FORBIDDEN_FOPEN -Wl,-u,fopen
expect_refused "a host that defines fopen" fopen "$out_dir/neg-fopen/check.log" \
    "$cli" board check-link nucleo-h753zi-chibios "$out_dir/neg-fopen/host.elf"

# Negative control 2: an archive that carries the kernel.
mkdir -p "$out_dir/neg-kernel"
arm-none-eabi-gcc "${hflags[@]}" -c "$chibios/os/rt/src/chsys.c" -o "$out_dir/neg-kernel/chsys.o"
arm-none-eabi-ar rcs "$out_dir/neg-kernel/libkernel.a" "$out_dir/neg-kernel/chsys.o"
expect_refused "an archive that defines chSysInit" chSysInit "$out_dir/neg-kernel/check.log" \
    "$cli" board check-link nucleo-h753zi-chibios "$out_dir/neg-kernel/libkernel.a"

# Negative control 2b: an archive that defines `main`. A host owns `main`, so
# the image's archive may not define it (`archive_forbidden_definitions`); a
# linked host ELF defines it legitimately, which is why the archive-only list
# carries it and `forbidden_symbols` does not.
mkdir -p "$out_dir/neg-main"
printf 'int main(void) { return 0; }\n' >"$out_dir/neg-main/main.c"
arm-none-eabi-gcc "${hflags[@]}" -c "$out_dir/neg-main/main.c" -o "$out_dir/neg-main/main.o"
arm-none-eabi-ar rcs "$out_dir/neg-main/libmain.a" "$out_dir/neg-main/main.o"
expect_refused "an archive that defines main" main "$out_dir/neg-main/check.log" \
    "$cli" board check-link nucleo-h753zi-chibios "$out_dir/neg-main/libmain.a"

# Negative control 3: the port against a host config whose kernel layout is
# not the one stated. On ChibiOS/RT 7.0 the two debug options above leave
# thread_t as it is (its `wabase` is unconditional), so the real mismatch is
# made with CH_DBG_STATISTICS, which adds a field to thread_t: the board's
# probed layout stated, the statistics config's headers compiled. The same
# compile with that config's own layout passes, so the refusal is the guard's
# and not a missing include.
port_check() {
    arm-none-eabi-gcc "${hflags[@]}" -fsyntax-only -DNROS_CHIBIOS_HOST_KERNEL=1 \
        -DNROS_CHIBIOS_HOST_SIZEOF_THREAD="$1" -DNROS_CHIBIOS_HOST_SIZEOF_MUTEX="$2" \
        -DNROS_CHIBIOS_HOST_SIZEOF_SEMAPHORE="$3" \
        -I "$repo_root/packages/platform/nros-platform-api/include" \
        -I "$repo_root/packages/platform/nros-platform-chibios/src" \
        "$repo_root/packages/platform/nros-platform-chibios/src/platform.c"
}
board_layout=("$sz_thread" "$sz_mutex" "$sz_semaphore")
mkdir -p "$out_dir/conf-stats" "$out_dir/neg-layout"
cp "$out_dir/conf-debug/"*.h "$out_dir/conf-stats/"
sed -i -E 's/^(#define CH_DBG_STATISTICS[[:space:]]+)FALSE/\1TRUE/' "$out_dir/conf-stats/chconf.h"
host_flags "$out_dir/conf-stats"
probe_sizes stats
[ "$sz_thread" != "${board_layout[0]}" ] || {
    echo "FAIL: CH_DBG_STATISTICS left thread_t at ${board_layout[0]} bytes" >&2
    exit 1
}
port_check "$sz_thread" "$sz_mutex" "$sz_semaphore"
expect_refused "the port against a thread_t the stated layout does not have" \
    "thread_t differs" "$out_dir/neg-layout/check.log" port_check "${board_layout[@]}"

# Control 4: ArduPilot's shape. Its kernel config adds a field to every thread
# (`CH_CFG_THREAD_EXTRA_FIELDS`, an `int errno`), so its thread_t is 4 bytes
# larger than the board's. The port compiled against such a config must
# accept the stated size the host's compiler reports, and refuse the board's.
mkdir -p "$out_dir/conf-extra" "$out_dir/neg-extra"
cp "$out_dir/conf-debug/"*.h "$out_dir/conf-extra/"
sed -i -E '/^#define CH_CFG_THREAD_EXTRA_FIELDS[[:space:]]*\\$/{n;s|.*|  int nros_fixture_errno;|}' \
    "$out_dir/conf-extra/chconf.h"
host_flags "$out_dir/conf-extra"
probe_sizes extra
[ "$sz_thread" -eq "$((board_layout[0] + 4))" ] || {
    echo "FAIL: CH_CFG_THREAD_EXTRA_FIELDS made thread_t $sz_thread bytes, not ${board_layout[0]} + 4" >&2
    exit 1
}
echo "start-stop-entry-chibios: extra-fields layout thread_t=$sz_thread"
port_check "$sz_thread" "$sz_mutex" "$sz_semaphore"
expect_refused "the port with thread extra fields against the board's thread_t" \
    "thread_t differs" "$out_dir/neg-extra/check.log" port_check "${board_layout[@]}"

rm -rf "$out_dir/neg-fopen" "$out_dir/neg-kernel" "$out_dir/neg-main"

{
    cat "${lib%.a}.d" "${lib_debug%.a}.d" "${lib_st16%.a}.d"
    for elf in host.elf host-debug.elf host-st16.elf; do
        printf '%s: %s %s %s %s\n' "$out_dir/$elf" "$script_dir/host/main.c" \
            "$repo_root/packages/platform/nros-platform/include/nros/app_start_stop.h" \
            "$repo_root/packages/platform/nros-platform-api/include/nros/platform.h" \
            "$repo_root/packages/platform/nros-platform-api/include/nros/platform_timer.h"
    done
} > "$out_dir/host.elf.d"
echo "start-stop-entry-chibios: $out_dir/host.elf $out_dir/host-debug.elf $out_dir/host-st16.elf"

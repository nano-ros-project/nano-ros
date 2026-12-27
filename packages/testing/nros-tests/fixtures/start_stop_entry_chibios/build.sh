#!/usr/bin/env bash
# Build-stage fixture for `tests/chibios_start_stop_entry.rs` (GitHub #7728): a
# ChibiOS start/stop image and the host firmware that owns `main` and links it.
#
#   build.sh <out-dir>
#
# The `fixture-script` builder's script for the `start_stop_entry_chibios`
# `[[compile_check_fixture]]` row. Into <out-dir>:
#   ws/        this tree, staged and configured with `nros configure`
#   host.elf   `host/main.c` linked against the image's staticlib, with
#              ChibiOS's startup and the board's linker script
#   host.elf.d the host's dep-info: cargo's for the staticlib plus main.c
#
# Both the archive and the ELF are checked against the board's
# `[board.link] forbidden_symbols` (`nros board check-link`), so a symbol a
# flight firmware refuses fails this build, not the firmware's.
#
# The image's archive carries the kernel, the HAL, the platform port and the
# board's startup (the board crate compiles them); the host compiles only its
# own `main.c`, against the same ChibiOS tree and the board's configuration, as
# a host firmware would. ChibiOS is fetched into the store, never committed,
# and the ELF is an internal test result, never published.
set -euo pipefail

out_dir="${1:?usage: build.sh <out-dir>}"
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
ws="$out_dir/ws"
mkdir -p "$out_dir"
rm -rf "$ws" "$out_dir/host.elf" "$out_dir/host.elf.d" "$out_dir/host-forbidden.elf" \
    "$out_dir/host-forbidden.check.log"
mkdir -p "$ws"
cp -r "$script_dir/src" "$script_dir/.colcon_workspace" "$ws/"
find "$ws" -type f -exec grep -lZ '@NROS_REPO_DIR@' {} + 2>/dev/null \
    | xargs -0 -r sed -i "s#@NROS_REPO_DIR@#$repo_root#g" || true

(cd "$ws" && "$cli" configure)

# The hand-written entry's staticlib, built through the image's own cargo
# settings (the one `nros-cargo.toml` `nros configure` wrote for it).
entry="$ws/src/ss_entry"
mapfile -t cfgs < <(find "$ws/build" -path '*/target' -prune -o \
    -path "*/ss_entry/nros-cargo.toml" -print)
wait $! || {
    echo "FAIL: listing the image settings under $ws/build failed" >&2
    exit 1
}
[ "${#cfgs[@]}" -eq 1 ] || {
    echo "FAIL: \`nros configure\` wrote ${#cfgs[@]} nros-cargo.toml files for ss_entry, not one" >&2
    exit 1
}
NROS_REPO_ROOT="$repo_root" nros_seed_leaf_lock "$entry"
cargo build --release --manifest-path "$entry/Cargo.toml" --config "${cfgs[0]}" \
    --target-dir "$entry/target"
lib="$entry/target/thumbv7em-none-eabihf/release/libss_entry.a"
[ -f "$lib" ] || {
    echo "FAIL: cargo reported success but $lib is absent" >&2
    exit 1
}

# The ChibiOS include and linker-script directories, from the same make
# fragments the board's build script reads.
if ! lists="$(make -s -f "$board_dir/chibios-sources.mk" "CHIBIOS=$chibios" \
    "CONFDIR=$board_dir/config" print)"; then
    echo "FAIL: listing ChibiOS's include dirs failed" >&2
    exit 1
fi
incs=()
for d in $(printf '%s\n' "$lists" | sed -n 's/^INC //p'); do
    incs+=(-I "$d")
done
lddir="$(printf '%s\n' "$lists" | sed -n 's/^LDDIR //p' | awk '{print $NF}')"

arch=(-mcpu=cortex-m7 -mthumb -mfloat-abi=hard -mfpu=fpv5-sp-d16)
gcc_include="$(arm-none-eabi-gcc -print-file-name=include)"
# picolibc's headers and nothing else's (`-nostdinc`, then the compiler's own
# freestanding headers), and its libc.a with no startup files and no spec
# file: ChibiOS's startup is in the image's archive, and `-u` pulls its
# vectors and reset handler in, as the board's own image links them. libgcc
# comes last, after the image's archive has answered the unwind personality
# its Rust objects name (`c/no_unwind.c`), so libgcc's unwinder, and the
# `abort` it calls, stay out.
# link_host <out> [cflags...]: link `host/main.c` against the image's archive.
link_host() {
    local out="$1"
    shift
    arm-none-eabi-gcc "${arch[@]}" -O2 -Wall -Wextra "$@" \
        -nostdinc -isystem "$picolibc/include" -isystem "$gcc_include" \
        -DCORTEX_USE_FPU=TRUE -I "$board_dir/config" "${incs[@]}" \
        -I "$repo_root/packages/platform/nros-platform/include" \
        -nostartfiles -nostdlib -T STM32H743xI.ld -L "$lddir" \
        -Wl,--defsym=__process_stack_size__=0x4000 -Wl,--defsym=__main_stack_size__=0x800 \
        -Wl,-u,_vectors -Wl,-u,Reset_Handler -Wl,--gc-sections -Wl,--wrap=printf \
        -o "$out" "$script_dir/host/main.c" "$lib" "$picolibc_lib/libc.a" -lgcc
}
link_host "$out_dir/host.elf"

# What the board's firmware refuses, on both sides of the host's link: the
# image's archive (no definition, and no reference the host does not wrap)
# and the linked ELF (nothing on the list at all).
"$cli" board check-link nucleo-h753zi-chibios "$lib"
"$cli" board check-link nucleo-h753zi-chibios "$out_dir/host.elf"
# The negative control: the same host with an `fopen` in it must be refused.
# A check that passed it would pass anything.
# (`-u` keeps the otherwise unreferenced function past --gc-sections.)
link_host "$out_dir/host-forbidden.elf" -DNROS_FIXTURE_FORBIDDEN_FOPEN \
    -Wl,-u,fopen
if "$cli" board check-link nucleo-h753zi-chibios "$out_dir/host-forbidden.elf" \
    > "$out_dir/host-forbidden.check.log" 2>&1; then
    echo "FAIL: \`nros board check-link\` passed a host that defines fopen" >&2
    exit 1
fi
rc=0
nros_grep_q 'fopen' "$out_dir/host-forbidden.check.log" || rc=$?
case $rc in
    0) ;;
    1)
        cat "$out_dir/host-forbidden.check.log" >&2
        echo "FAIL: the refusal of the fopen host does not name fopen" >&2
        exit 1
        ;;
    *)
        echo "FAIL: grep could not read $out_dir/host-forbidden.check.log" >&2
        exit 1
        ;;
esac
rm -f "$out_dir/host-forbidden.elf"
{
    cat "${lib%.a}.d"
    printf '%s: %s %s\n' "$out_dir/host.elf" "$script_dir/host/main.c" \
        "$repo_root/packages/platform/nros-platform/include/nros/app_start_stop.h"
} > "$out_dir/host.elf.d"
echo "start-stop-entry-chibios: $out_dir/host.elf"

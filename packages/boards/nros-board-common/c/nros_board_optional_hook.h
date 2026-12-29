/*
 * nros_board_optional_hook.h -- the ONE spelling of "call this optional board
 * hook if anything in the image defines it", for the board runner C files.
 *
 * An optional board hook is a `void name(void)` function whose default body is
 * a WEAK definition emitted by a public header (today: `nros_board_network_wait`,
 * in `<rclc/detail/main.h>`), and which a board may override strongly. A
 * header-emitted definition exists only in the TUs that include the header.
 * The board runners (`freertos_run_sched_tasks.c`, `zephyr_run_sched_tasks.c`,
 * `nuttx_run_sched_tasks.c`, `nros_rtos_run_components.c`) do not include it,
 * and an image whose entry does not either -- a hand-written C example, or an
 * unmodified ROS 2 C++ program built with `ROS2_MAIN` over `<rclcpp/rclcpp.hpp>`
 * -- has no TU that emits the default. If the runner is in the link and is not
 * garbage-collected (a host board with no `--gc-sections`, a whole-archived
 * seam library), a plain `extern` then fails the link:
 * `undefined reference to nros_board_network_wait`. ThreadX hit it first
 * (issue 1459), FreeRTOS POSIX next (issue 2761).
 *
 * One plain `extern` anywhere in the image is enough to fail it: GNU ld merges
 * the bindings of all references to a symbol, so a single non-weak reference
 * makes it a strong undefined and every reference site, weak ones included, is
 * reported. That is why every runner goes through this header and none keeps
 * its own declaration (`scripts/check-board-hook-weak-ref.py`).
 *
 * The fix is a WEAK REFERENCE (a declaration, not a definition) plus a guarded
 * call. It resolves to the header's weak default or to a board's strong
 * override whenever either is linked; when neither is, the default would have
 * been a no-op, so skipping the call is the same behaviour. The header keeps
 * the one body, so there is still exactly one definition of each hook.
 *
 * A weak-undefined function resolves to address 0. On RISC-V an image's code
 * sits at 0x80000000, and `-mcmodel=medany` takes a symbol's address
 * PC-relatively (`auipc`, R_RISCV_PCREL_HI20, +/-2 GiB), so address 0 is out of
 * reach of any code more than 2 KiB past 0x80000000. GNU ld rewrites that load
 * for an undefined weak symbol; rust-lld, which links the cargo- and
 * Corrosion-road images, does not and fails the link ("relocation
 * R_RISCV_PCREL_HI20 out of range ... references '<hook>'", GitHub #7010).
 *
 * So every read of a weak reference's address goes through NROS_WEAK_ADDR:
 * the address is stored in a static pointer, an ABSOLUTE data relocation
 * (R_RISCV_64) that resolves to 0 under both linkers, and the code loads the
 * pointer instead. The guard and the call both use the loaded value; naming
 * the symbol directly, even as an argument, is the PC-relative load again
 * (`scripts/check/check-board-hook-weak-ref.py` refuses it).
 *
 * Usage, at file scope then at the call site:
 *
 *     NROS_BOARD_OPTIONAL_HOOK(nros_board_network_wait);
 *     ...
 *     NROS_BOARD_CALL_OPTIONAL_HOOK(nros_board_network_wait);
 *
 * Without GNU C there is no weak reference: the hook is a plain declaration
 * and is called unconditionally, which needs the header's default (or an
 * override) in the image, the behaviour before this header existed.
 */
#ifndef NROS_BOARD_OPTIONAL_HOOK_H
#define NROS_BOARD_OPTIONAL_HOOK_H

#if defined(__GNUC__) || defined(__clang__)
/* The address of weak reference `sym`, or a null pointer when nothing defines
 * it, read through an absolute data relocation (see above). */
#define NROS_WEAK_ADDR(sym)                                                                        \
    __extension__({                                                                                \
        static __typeof__(&(sym)) const volatile nros_weak_addr_ = &(sym);                         \
        nros_weak_addr_;                                                                           \
    })
#define NROS_BOARD_OPTIONAL_HOOK(name) extern void name(void) __attribute__((weak))
#define NROS_BOARD_CALL_OPTIONAL_HOOK(name)                                                        \
    do {                                                                                           \
        void (*const nros_hook_)(void) = NROS_WEAK_ADDR(name);                                     \
        if (nros_hook_) {                                                                          \
            nros_hook_();                                                                          \
        }                                                                                          \
    } while (0)
#else
#define NROS_BOARD_OPTIONAL_HOOK(name) extern void name(void)
#define NROS_BOARD_CALL_OPTIONAL_HOOK(name) name()
#endif

/* The optional hooks themselves, declared once here so a runner cannot spell
 * one as a plain `extern`. */

/* Network readiness: the weak no-op default is in `<rclc/detail/main.h>`; a
 * board whose link comes up after the entry starts overrides it strongly. */
NROS_BOARD_OPTIONAL_HOOK(nros_board_network_wait);

/* The boot task census (`nros: task census name=... prio=...`): every task the
 * kernel holds, printed once the image is up, which a test classifies against
 * the port's priority plan. A board that can enumerate its kernel's tasks
 * defines it; the single-executor runner calls it after setup. */
NROS_BOARD_OPTIONAL_HOOK(nros_board_report_task_census);

#endif /* NROS_BOARD_OPTIONAL_HOOK_H */

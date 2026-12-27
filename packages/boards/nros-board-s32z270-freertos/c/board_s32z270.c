/*
 * board_s32z270.c — everything about this board that is not shared
 * (phase-372 W2, mirroring board_mps2.c's contract).
 *
 * Cortex-R52 is ARMv8-R AArch32: a classic 8-entry ARM vector table (no
 * NVIC), boot in ARM state, GIC + a timer the KERNEL PORT owns. This TU
 * carries:
 *   - the exception vector table + Reset_Handler (stack init, data copy,
 *     bss zero, .init_array walk lives in the shared layout, jump to main)
 *   - Default_Handler (spin) for unhandled exceptions
 *   - WEAK netif hooks (`nros_board_register_netif` / `nros_board_poll_netif`)
 *     that FAIL LOUD — the real implementation is the consumer's NXP-RTD
 *     NETC glue (NXP Confidential; cannot live in this repo). Mirrors the
 *     LAN9118 strong-override shape on MPS2 (phase-372 W3).
 *   - WEAK tick hooks for the in-tree GCC/ARM_CRx_No_GIC port
 *     (`configSETUP_TICK_INTERRUPT` / `configCLEAR_TICK_INTERRUPT` map here).
 *     The NXP GCC/ARM_CR52_GIC port brings its own tick and ignores these.
 *
 * BOOT-COMPLETENESS CAVEAT (deliberate, phase-372 W5): Reset_Handler drops
 * from Hyp to SVC, points VBAR at this table and turns FP/SIMD on, so an
 * image loaded over JTAG reaches main() and starts the scheduler (measured on
 * an S32Z280-400EVB). MPU regions (including the non-cacheable NETC window),
 * cache enable and the tick timer are still the consumer's: the in-tree
 * GCC/ARM_CRx_No_GIC port's tick hooks below are placeholders, so nothing
 * here ticks on silicon. ASI's Apache-licensed `cp15_arm.S` + `board_init.c`
 * are the proven seed for the rest.
 */

#include <stdint.h>
#include <string.h>

#include "FreeRTOS.h"
#include "task.h"

/* ---- Linker symbols (shared section layout) ---- */
extern uint32_t _estack;

/* The R52 generic timer's rate: the 40 MHz system counter over
 * RTU_GPR.CFG_CNTDV + 1 (4 at reset). See Reset_Handler. */
#ifndef NROS_S32Z_CNTFRQ_HZ
#define NROS_S32Z_CNTFRQ_HZ 8000000
#endif
/* Spelled into Reset_Handler's basic asm: a naked function takes no operands. */
#define NROS_S32Z_STR_(x) #x
#define NROS_S32Z_STR(x) NROS_S32Z_STR_(x)

/* ---- Forward declarations ---- */
void Reset_Handler(void);
void Default_Handler(void);
void nros_s32z270_undef_entry(void);
void nros_s32z270_pabt_entry(void);
void nros_s32z270_dabt_entry(void);

extern int main(void);

/* FreeRTOS ARM_CRx_No_GIC port handlers. */
extern void FreeRTOS_IRQ_Handler(void);
extern void FreeRTOS_SVC_Handler(void);

/* ---- Vector table ----
 * Classic ARM layout: eight instruction slots. LDR PC-relative jumps keep
 * the table position-independent; VBAR must point here (consumer early
 * init; the reset path works from any base because QEMU/ROM enters at
 * Reset_Handler via the ELF entry).
 */
__attribute__((section(".isr_vector"), naked, used)) void vector_table(void) {
    __asm volatile("ldr pc, =Reset_Handler        \n"     /* reset */
                   "ldr pc, =nros_s32z270_undef_entry \n" /* undefined instruction */
                   "ldr pc, =FreeRTOS_SVC_Handler \n"     /* SVC */
                   "ldr pc, =nros_s32z270_pabt_entry \n"  /* prefetch abort */
                   "ldr pc, =nros_s32z270_dabt_entry \n"  /* data abort */
                   "ldr pc, =Default_Handler      \n"     /* reserved */
                   "ldr pc, =FreeRTOS_IRQ_Handler \n"     /* IRQ */
                   "ldr pc, =Default_Handler      \n"     /* FIQ */
    );
}

/* ---- Fault report (GitHub #7987) ----
 * An undefined instruction or an abort used to land in a silent loop, so a
 * data abort read as a hang. Each kind now has its own entry: it takes the
 * faulting address from LR (the architectural offset per kind), moves to a
 * stack of its own (the abort and undefined modes have none set up), and
 * reports the kind, the PC and the fault status and address registers
 * through the platform log writer, as nros_platform_panic does, then halts.
 * A board with no writer registered halts without a line. */
extern void nros_platform_log_write(uint8_t severity, const uint8_t* name_ptr, uintptr_t name_len,
                                    const uint8_t* msg_ptr, uintptr_t msg_len);

__attribute__((used, aligned(8))) uint8_t nros_s32z270_fault_stack[1024];

#define NROS_FAULT_UNDEF 0U
#define NROS_FAULT_PABT 1U
#define NROS_FAULT_DABT 2U
#define NROS_FAULT_OTHER 3U

static size_t nros_fault_put(uint8_t* buf, size_t at, size_t cap, const char* s) {
    while (*s != '\0' && at < cap) {
        buf[at++] = (uint8_t)*s++;
    }
    return at;
}

static size_t nros_fault_hex(uint8_t* buf, size_t at, size_t cap, uint32_t v) {
    static const char kHex[] = "0123456789abcdef";
    at = nros_fault_put(buf, at, cap, "0x");
    for (int shift = 28; shift >= 0 && at < cap; shift -= 4) {
        buf[at++] = (uint8_t)kHex[(v >> shift) & 0xfU];
    }
    return at;
}

__attribute__((used, noreturn)) void nros_s32z270_fault_report(uint32_t kind, uint32_t pc) {
    uint32_t fsr = 0U, far = 0U;
    const char* what = "unexpected exception (FIQ or reserved vector)";
    if (kind == NROS_FAULT_DABT) {
        __asm volatile("mrc p15, 0, %0, c5, c0, 0" : "=r"(fsr)); /* DFSR */
        __asm volatile("mrc p15, 0, %0, c6, c0, 0" : "=r"(far)); /* DFAR */
        what = "data abort";
    } else if (kind == NROS_FAULT_PABT) {
        __asm volatile("mrc p15, 0, %0, c5, c0, 1" : "=r"(fsr)); /* IFSR */
        __asm volatile("mrc p15, 0, %0, c6, c0, 2" : "=r"(far)); /* IFAR */
        what = "prefetch abort";
    } else if (kind == NROS_FAULT_UNDEF) {
        what = "undefined instruction";
    }
    static const uint8_t kName[] = "nros_board";
    uint8_t msg[160];
    const size_t cap = sizeof(msg);
    size_t at = 0;
    at = nros_fault_put(msg, at, cap, what);
    at = nros_fault_put(msg, at, cap, " at pc ");
    at = nros_fault_hex(msg, at, cap, pc);
    if (kind == NROS_FAULT_DABT) {
        at = nros_fault_put(msg, at, cap, ", DFSR ");
        at = nros_fault_hex(msg, at, cap, fsr);
        at = nros_fault_put(msg, at, cap, ", DFAR ");
        at = nros_fault_hex(msg, at, cap, far);
    } else if (kind == NROS_FAULT_PABT) {
        at = nros_fault_put(msg, at, cap, ", IFSR ");
        at = nros_fault_hex(msg, at, cap, fsr);
        at = nros_fault_put(msg, at, cap, ", IFAR ");
        at = nros_fault_hex(msg, at, cap, far);
    }
    nros_platform_log_write(5, kName, sizeof(kName) - 1, msg, (uintptr_t)at);
    for (;;) {
    }
}

/* The faulting instruction: LR - 4 for an undefined instruction (A32) or a
 * prefetch abort, LR - 8 for a data abort. */
#define NROS_FAULT_ENTRY(fn, kind, back)                                                           \
    __attribute__((naked, used)) void fn(void) {                                                   \
        __asm volatile("sub r1, lr, #" #back "\n"                                                  \
                       "mov r0, #" #kind "\n"                                                      \
                       "ldr sp, =nros_s32z270_fault_stack\n"                                       \
                       "add sp, sp, #1024\n"                                                       \
                       "b nros_s32z270_fault_report\n");                                           \
    }

NROS_FAULT_ENTRY(nros_s32z270_undef_entry, 0, 4)
NROS_FAULT_ENTRY(nros_s32z270_pabt_entry, 1, 4)
NROS_FAULT_ENTRY(nros_s32z270_dabt_entry, 2, 8)

/* FIQ and the reserved vector: nothing here expects either. */
NROS_FAULT_ENTRY(Default_Handler, 3, 4)

/* ---- Reset ----
 * Minimal A32 boot: set SP for SVC mode (FreeRTOS tasks run in SYS/USR;
 * the port switches modes itself), copy .data, zero .bss, call main.
 * The .init_array walk runs from the shared boot lanes (issue 0733
 * pattern), not here.
 */
__attribute__((naked, used)) void Reset_Handler(void) {
    __asm volatile(
        /* GitHub #5490 -- RTU0's cores start in Hyp mode (EL2), where `cps`
         * to another mode is undefined and FP/SIMD may be trapped to EL2.
         * Measured on an S32Z280-400EVB: an image loaded over JTAG entered
         * here with CPSR 0x1fa. Untrap FP/SIMD (HCPTR), then drop to SVC
         * with IRQ/FIQ masked, ARM state, by an exception return. From SVC
         * this is skipped. */
        "mrs r0, cpsr                  \n"
        "and r1, r0, #0x1f             \n"
        "cmp r1, #0x1a                 \n" /* Hyp? */
        "bne 1f                        \n"
        "mov r1, #0                    \n"
        "mcr p15, 4, r1, c1, c1, 2     \n" /* HCPTR = 0 */
        /* GitHub #7983 -- the generic timer, which the platform clock reads
         * at EL1. CNTFRQ is writable only here, at EL2, and nothing else
         * programs it (it read 0 under the RTD boot, so the clock fell back
         * to the 1 ms tick). The R52 cluster divides the 40 MHz system
         * counter by RTU_GPR.CFG_CNTDV + 1, 4 at reset: 8 MHz, NXP's own
         * formula (generic_timer.c), measured 7,999,449 counts per second on
         * an S32Z280-400EVB. A constant, because CFG_CNTDV data-aborts when
         * read at EL2; a board that changes the divider overrides
         * NROS_S32Z_CNTFRQ_HZ. Then CNTHCTL.EL1PCTEN | EL1PCEN, so EL1 may
         * read the physical count and use the physical timer. */
        "ldr r1, =" NROS_S32Z_STR(
            NROS_S32Z_CNTFRQ_HZ) "\n"
                                 "mcr p15, 0, r1, c14, c0, 0    \n" /* CNTFRQ */
                                 "mrc p15, 4, r1, c14, c1, 0    \n" /* CNTHCTL */
                                 "orr r1, r1, #3                \n" /* EL1PCTEN | EL1PCEN */
                                 "mcr p15, 4, r1, c14, c1, 0    \n" /* CNTHCTL */
                                 "bic r0, r0, #0x3f             \n" /* mode bits and T */
                                 "orr r0, r0, #0xd3             \n" /* SVC, I and F set */
                                 "msr spsr_hyp, r0              \n"
                                 "adr r1, 1f                    \n"
                                 "msr elr_hyp, r1               \n"
                                 "eret                          \n"
                                 "1:                            \n"
                                 /* EL1 exceptions go to this image's vector table, in ARM state
                                  * (SCTLR.TE clear: the table is A32). */
                                 "ldr r0, =vector_table         \n"
                                 "mcr p15, 0, r0, c12, c0, 0    \n" /* VBAR */
                                 "mrc p15, 0, r0, c1, c0, 0     \n"
                                 "bic r0, r0, #0x40000000       \n" /* SCTLR.TE */
                                 "mcr p15, 0, r0, c1, c0, 0     \n"
                                 /* FP/SIMD on: CPACR cp10/cp11 full access, then FPEXC.EN. */
                                 "mrc p15, 0, r0, c1, c0, 2     \n"
                                 "orr r0, r0, #0x00f00000       \n"
                                 "mcr p15, 0, r0, c1, c0, 2     \n"
                                 "isb                           \n"
                                 "mov r0, #0x40000000           \n"
                                 "vmsr fpexc, r0                \n"
                                 /* SVC-mode stack = top of RAM (the shared layout's _estack). */
                                 "ldr sp, =_estack              \n"
                                 /* IRQ-mode stack: carve 4 KiB below the SVC stack. */
                                 "cps #0x12                     \n" /* IRQ mode */
                                 "ldr sp, =_estack              \n"
                                 "sub sp, sp, #0x1000           \n"
                                 "cps #0x13                     \n" /* back to SVC */
                                 "bl  nros_board_c_startup      \n"
                                 "b   .                         \n");
}

__attribute__((used)) void nros_board_c_startup(void) {
    extern uint32_t _sdata, _edata, _etext, _sbss, _ebss;
    memcpy(&_sdata, &_etext, (size_t)((uintptr_t)&_edata - (uintptr_t)&_sdata));
    memset(&_sbss, 0, (size_t)((uintptr_t)&_ebss - (uintptr_t)&_sbss));
    (void)main();
    for (;;) {
    }
}

/* ---- Weak netif hooks (phase-372 W3 seam) ----
 * The generic `nros-board-freertos/c/network_glue.c` invokes these through
 * its weak-hook protocol; MPS2 overrides them with LAN9118 strong symbols.
 * On S32Z270 the ethernet is NXP NETC (RTD, NXP Confidential): the CONSUMER
 * provides the strong overrides (ASI: `ethif_shim.c`). These defaults fail
 * loud so a bundle-only image says WHY it has no network instead of
 * timing out silently (RFC-0052 fail-loud).
 */
/* The parameter list MATCHES `nros-board-freertos/c/network_glue.c` — issue
 * 0769. This was `(void)` while the sole caller
 * (`network_glue.c:nros_board_network_init`) passes four pointers, and the two
 * are not merely different prototypes of different functions: they are two WEAK
 * definitions of the SAME symbol, in crates that compose. This crate depends on
 * `nros-board-freertos`, whose `build.rs` compiles `network_glue.c` into
 * `libfreertos_glue.a`, so both land in an S32Z270 image and the LINKER picks
 * one by archive order — the hazard issue 0050 exists to catch.
 *
 * Aligning the signature removes the ABI half. It does NOT remove the tie: two
 * weak defaults still coexist, both return -1, and only THIS one prints. The
 * fail-loud promise (RFC-0052) therefore still rides on winning a tie it does
 * not control — see issue 0769 for the elimination. */
__attribute__((weak)) int nros_board_register_netif(
    const uint8_t mac[6],
    const uint8_t ip[4],
    const uint8_t netmask[4],
    const uint8_t gw[4])
{
    (void)mac; (void)ip; (void)netmask; (void)gw;
    extern int printf(const char*, ...);
    /* phase-372 W3 */
    printf("nros-board-s32z270-freertos: no netif — the NXP NETC glue is "
           "consumer-provided: link a strong nros_board_register_netif "
           "override\n");
    return -1;
}

__attribute__((weak)) void nros_board_poll_netif(void) {}

/* ---- Weak tick hooks (GCC/ARM_CRx_No_GIC port only) ----
 * FreeRTOSConfig.h maps configSETUP_TICK_INTERRUPT/configCLEAR_TICK_INTERRUPT
 * to these. A hardware consumer implements them against a GPT / the generic
 * timer — or uses the NXP GCC/ARM_CR52_GIC port, which owns its own tick.
 */
__attribute__((weak)) void nros_board_setup_tick_interrupt(void) {
    extern int printf(const char*, ...);
    /* phase-372 W2 */
    printf("nros-board-s32z270-freertos: no tick source — implement "
           "nros_board_setup_tick_interrupt() (GPT/generic timer) or use the "
           "NXP GCC/ARM_CR52_GIC port\n");
}

__attribute__((weak)) void nros_board_clear_tick_interrupt(void) {}

/*
 * nros-board-nucleo-h753zi-chibios -- the Rust image's unwind personality,
 * without the unwinder.
 *
 * Rust's prebuilt `core` for thumbv7em carries ARM EHABI unwind tables even
 * when the image is `panic = "abort"`, and those tables name
 * `__aeabi_unwind_cpp_pr0`. Left to libgcc, that reference pulls in its whole
 * unwinder (unwind-arm.o), which calls `abort`. A host firmware may forbid
 * `abort` outright (ArduPilot's post-link scan fails the build on it), and
 * nothing here ever unwinds: a panic ends in the image's own handler.
 *
 * So the image defines the personality itself, WEAK: it satisfies the tables'
 * reference from inside the image's archive, before libgcc is searched, and a
 * host that links libgcc's unwinder for its own reasons keeps libgcc's
 * definition instead of a duplicate. It is never called; if it were, it
 * reports failure, which ends the unwind.
 *
 * SPDX-License-Identifier: MIT OR Apache-2.0
 */

/* _URC_FAILURE in unwind.h. */
#define NROS_URC_FAILURE 9

__attribute__((weak)) int __aeabi_unwind_cpp_pr0(int state, void *ucbp, void *context) {
    (void)state;
    (void)ucbp;
    (void)context;
    return NROS_URC_FAILURE;
}

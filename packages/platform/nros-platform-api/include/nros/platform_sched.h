/* Copyright (c) 2026, NEWSLab NTU.
 * SPDX-License-Identifier: Apache-2.0 */

/** @file
 *  The OPTIONAL scheduling section of the platform ABI.
 *
 *  A port defines what it can do here and leaves the rest undefined: nothing
 *  in this header is required, and a port that defines none of it links and
 *  behaves exactly as it did before the section existed. A board installs a
 *  primitive the port has into the executor (`set_park_abs_primitive`), and
 *  an uninstalled slot IS the "cannot" answer: the executor keeps the
 *  relative park (`nros_platform_wake_park_until_us`) or the millisecond wait.
 *
 *  The section is versioned. A reader checks
 *  `nros_platform_sched_caps()->abi` against the version it knows before it
 *  trusts any other field of the record. */

#ifndef NROS_PLATFORM_SCHED_H
#define NROS_PLATFORM_SCHED_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/** The version of this section. Bumped when a field is added to
 *  `nros_platform_sched_caps_t` or a function's contract changes. */
#define NROS_PLATFORM_SCHED_ABI 1

/** `park_abs`: whether `nros_platform_wake_park_until_abs_us` waits until an
 *  absolute instant, and how exactly. */
#define NROS_PLATFORM_PARK_ABS_NONE 0 /**< not defined by this port */
#define NROS_PLATFORM_PARK_ABS_LATE                                                                \
    1                                  /**< a short window remains between the                     \
                                            port's last clock or tick read and                     \
                                            the block: a preemption inside it                      \
                                            makes the wake that much late */
#define NROS_PLATFORM_PARK_ABS_EXACT 2 /**< the kernel blocks on the instant */

/** `park_rounding`: where an absolute park lands relative to its target. */
#define NROS_PLATFORM_PARK_ROUNDING_NONE 0 /**< at the instant (to clock resolution) */
#define NROS_PLATFORM_PARK_ROUNDING_NEXT_TICK                                                      \
    1 /**< on the first kernel tick at or                                                          \
           after the instant: never                                                                \
           early, up to one tick late */

/** OPTIONAL: park on the executor's wake object until the ABSOLUTE instant
 *  `deadline_abs_us`, or until something signals it.
 *
 *  `deadline_abs_us` is microseconds on the platform clock: the timeline of
 *  `nros_platform_clock_ns() / 1000`. The executor computes it once, from the
 *  clock read its timer accounting used, so a preemption between that read
 *  and the park cannot move the wake. It installs this park
 *  only when its own clock IS the platform clock.
 *
 *  `w` MUST be the executor's own wake object, as for
 *  `nros_platform_wake_park_until_us`.
 *
 *  Returns `NROS_PLATFORM_PARK_SIGNALLED` (0) when signalled,
 *  `NROS_PLATFORM_PARK_EXPIRED` (1) when the instant has passed (at once, after
 *  consuming a pending signal, when it had already passed on entry), and
 *  negative when it cannot park, in which case the executor parks relatively. */
int8_t nros_platform_wake_park_until_abs_us(void* w, uint64_t deadline_abs_us);

/** OPTIONAL: the absolute park above, ended also when one of the `n` OS
 *  handles becomes readable (the absolute twin of
 *  `nros_platform_wake_park_handles_us`). Same answers. */
int8_t nros_platform_wake_park_handles_abs_us(void* w, const int32_t* handles, size_t n,
                                              uint64_t deadline_abs_us);

/** What this port, in this build, can do for a response-time bound.
 *
 *  One field per `[capabilities.sched]` key: the build and the
 *  analysis read the declared keys, and this runtime record is what a
 *  conformance check compares them with. Read `abi` first: a reader that does
 *  not know the version must not trust the rest. */
typedef struct nros_platform_sched_caps_t {
    /** `NROS_PLATFORM_SCHED_ABI` of the port that filled the record. */
    uint32_t abi;
    /** The platform clock's resolution, ns (`nros_platform_clock_resolution_ns`). */
    uint64_t clock_resolution_ns;
    /** How long the platform clock runs before it wraps, ns; 0 when it does
     *  not wrap in practice. */
    uint64_t clock_wrap_ns;
    /** The finest park the port can express, us (a tick on a ticked kernel). */
    uint64_t park_granularity_us;
    /** The longest single wait, us; 0 when no limit below the clock's. */
    uint64_t park_max_us;
    /** `NROS_PLATFORM_PARK_ABS_*`. */
    uint8_t park_abs;
    /** `NROS_PLATFORM_PARK_ROUNDING_*`: where the absolute park lands. */
    uint8_t park_rounding;
    /** 1 when an interrupt handler may signal a waiting task
     *  (`nros_platform_wake_signal_from_isr`). */
    uint8_t isr_signal;
    /** 1 when this build's kernel suppresses idle ticks. */
    uint8_t tickless;
    /** 1 when this build's mutexes inherit priority. */
    uint8_t prio_inherit;
    /** 1 for a scheduling class with budgets and an admission test. A
     *  tie-break by deadline within one priority is not one. */
    uint8_t deadline_sched;
    /** How many task priorities the kernel has. */
    uint16_t priority_levels;
} nros_platform_sched_caps_t;

/** OPTIONAL: this port's record, filled for this build. The pointer is to
 *  static storage and stays valid for the program's life. */
const nros_platform_sched_caps_t* nros_platform_sched_caps(void);

#ifdef __cplusplus
}
#endif

#endif /* NROS_PLATFORM_SCHED_H */

/*
 * GitHub #7725 -- ChibiOS RT implementation of the canonical timer ABI
 * declared in `<nros/platform_timer.h>`.
 *
 * Backed by virtual timers: `chVTSet` for a one-shot, `chVTSetContinuous`
 * for a periodic, `chVTReset` to stop. A virtual timer's callback runs in
 * interrupt context with the kernel locked, so the nano-ros callback may call
 * only I-class services; `nros_platform_wake_signal_from_isr` (and the plain
 * signal, which detects the held lock) is the one it needs.
 *
 * Because the callback runs under the kernel lock and the port is
 * single-core, a `chVTReset` that has returned has also drained the callback:
 * none can be running, and none can start. That is the drain `destroy` owes
 * its caller before `user_data` may be freed.
 *
 * GitHub #8098 -- a timer longer than one kernel interval (`TIME_MAX_INTERVAL`:
 * 65,534 ticks, 65.5 ms at 1 MHz, on a kernel with 16-bit intervals) cannot be
 * one virtual-timer delay. It runs as a chain of one-shot segments toward a
 * 64-bit due instant on the kernel's timestamp: each segment re-arms for what
 * is left (at most one interval), so it fires on the instant asked for, never
 * early and never shortened, and a periodic one advances its due instant by
 * the period, so it does not drift. Without `CH_CFG_USE_TIMESTAMP` there is no
 * 64-bit instant to chain toward, and such a timer is refused (`NULL`), never
 * clamped.
 */

#include <nros/platform_timer.h>

#include <ch.h>

#include <stddef.h>
#include <stdint.h>

typedef struct {
    virtual_timer_t vt;
    nros_platform_timer_callback_t callback;
    void* user_data;
    /** Set by the first expiry; read under the kernel lock. */
    volatile uint8_t fired;
#if CH_CFG_USE_TIMESTAMP == TRUE
    /** A chained timer's next due instant, kernel timestamp ticks. */
    uint64_t due;
    /** A chained periodic timer's period in ticks; 0 for a one-shot. */
    uint64_t period;
#endif
} nros_chibios_timer_t;

static void nros_chibios_timer_trampoline(virtual_timer_t* vtp, void* p) {
    (void)vtp;
    nros_chibios_timer_t* t = (nros_chibios_timer_t*)p;
    t->fired = 1u;
    t->callback(t->user_data);
}

/* Microseconds to kernel ticks, rounded up, at least one tick. */
static uint64_t nros_chibios_us_to_ticks(uint32_t us) {
    uint64_t ticks = ((uint64_t)us * (uint64_t)CH_CFG_ST_FREQUENCY + 999999u) / 1000000u;
    return ticks == 0u ? 1u : ticks;
}

#if CH_CFG_USE_TIMESTAMP == TRUE
/* Arm the next segment of a chained timer: what is left to `due`, at most one
 * interval. The kernel lock is held. */
static void nros_chibios_timer_arm_segment_i(nros_chibios_timer_t* t, uint64_t now);

static void nros_chibios_timer_chained(virtual_timer_t* vtp, void* p) {
    (void)vtp;
    nros_chibios_timer_t* t = (nros_chibios_timer_t*)p;
    /* Interrupt context with the kernel locked: I-class calls only. */
    const uint64_t now = (uint64_t)chVTGetTimeStampI();
    if (now < t->due) {
        nros_chibios_timer_arm_segment_i(t, now);
        return;
    }
    t->fired = 1u;
    t->callback(t->user_data);
    if (t->period == 0u) {
        return;
    }
    /* The next period from the due instant, not from now: no drift. A
     * callback that overran whole periods does not fire for the ones it
     * missed. */
    do {
        t->due += t->period;
    } while (t->due <= now);
    nros_chibios_timer_arm_segment_i(t, now);
}

static void nros_chibios_timer_arm_segment_i(nros_chibios_timer_t* t, uint64_t now) {
    uint64_t left = t->due - now;
    if (left > (uint64_t)TIME_MAX_INTERVAL) {
        left = (uint64_t)TIME_MAX_INTERVAL;
    }
    chVTSetI(&t->vt, (sysinterval_t)left, nros_chibios_timer_chained, t);
}
#endif

static void* nros_chibios_timer_create(uint32_t value_us, int periodic,
                                       nros_platform_timer_callback_t callback, void* user_data) {
    if (callback == NULL || value_us == 0u) {
        return NULL;
    }
    nros_chibios_timer_t* t = (nros_chibios_timer_t*)nros_platform_alloc(sizeof(*t));
    if (t == NULL) {
        return NULL;
    }
    t->callback = callback;
    t->user_data = user_data;
    t->fired = 0u;
    chVTObjectInit(&t->vt);
    const uint64_t ticks = nros_chibios_us_to_ticks(value_us);
    if (ticks <= (uint64_t)TIME_MAX_INTERVAL) {
        const sysinterval_t delay = (sysinterval_t)ticks;
        if (periodic) {
            chVTSetContinuous(&t->vt, delay, nros_chibios_timer_trampoline, t);
        } else {
            chVTSet(&t->vt, delay, nros_chibios_timer_trampoline, t);
        }
        return t;
    }
#if CH_CFG_USE_TIMESTAMP == TRUE
    /* Longer than one interval: chained segments toward a 64-bit instant. */
    t->period = periodic ? ticks : 0u;
    chSysLock();
    const uint64_t now = (uint64_t)chVTGetTimeStampI();
    t->due = now + ticks;
    nros_chibios_timer_arm_segment_i(t, now);
    chSysUnlock();
    return t;
#else
    /* No 64-bit instant to chain toward: refused, never shortened. */
    nros_platform_dealloc(t);
    return NULL;
#endif
}

void* nros_platform_timer_create_periodic(uint32_t period_us,
                                          nros_platform_timer_callback_t callback,
                                          void* user_data) {
    return nros_chibios_timer_create(period_us, 1, callback, user_data);
}

void* nros_platform_timer_create_oneshot(uint32_t timeout_us,
                                         nros_platform_timer_callback_t callback, void* user_data) {
    return nros_chibios_timer_create(timeout_us, 0, callback, user_data);
}

void nros_platform_timer_destroy(void* handle) {
    if (handle == NULL) {
        return;
    }
    nros_chibios_timer_t* t = (nros_chibios_timer_t*)handle;
    /* Resets only an armed timer, so a fired one-shot or a cancelled timer is
     * fine here. */
    chVTReset(&t->vt);
    nros_platform_dealloc(t);
}

/* 1 when the timer was armed and had never fired, so the cancel prevented its
 * callback; 0 when it had already fired or was not armed (a fired one-shot,
 * a second cancel). */
int8_t nros_platform_timer_cancel(void* handle) {
    if (handle == NULL) {
        return -1;
    }
    nros_chibios_timer_t* t = (nros_chibios_timer_t*)handle;
    chSysLock();
    const bool armed = chVTIsArmedI(&t->vt);
    if (armed) {
        chVTDoResetI(&t->vt);
    }
    const uint8_t fired = t->fired;
    chSysUnlock();
    return (armed && fired == 0u) ? 1 : 0;
}

/*
 * GitHub #7728 fixture -- the host firmware of a ChibiOS start/stop image.
 *
 * It owns `main` and the kernel, the way ArduPilot does on its flight board:
 * it compiles ChibiOS itself, with its own chconf.h (build.sh builds it twice,
 * once with the thread debug options on), and the image's archive carries no
 * kernel, HAL or startup of its own. It starts the HAL and the kernel and
 * opens its console itself, then calls
 * the image's two exports from its own main thread and reports each result.
 * nano-ros never initialises the kernel; it only spawns its own threads
 * through the platform port, between the start and the stop.
 *
 * Its C library is picolibc, as ArduPilot's is on every ChibiOS board, with
 * no system-call layer at all: the link refuses any symbol the board's
 * descriptor forbids (`[board.link] forbidden_symbols`).
 *
 * Console lines (USART3), read by tests/chibios_start_stop_entry.rs:
 *
 *   host: start=<rc>
 *   host: start again=<rc>
 *   host: beats running=<n>      timer callbacks over a 500 ms window
 *   host: beats after stop=<n>   over the same window after the stop
 *   host: stopped
 *   host: timing <name>=<us>     GitHub #8098: the port's clock, sleep,
 *                                timed wait and timers, each measured on the
 *                                kernel's timestamp (see `port_timing`)
 *   host: timing ok=<0|1>        every one on time
 *   HOST OK                      start was 0, the second -2, the image ran
 *                                (beats while running) and stopped (none
 *                                after), and the port's timing held
 *   HOST FAIL                    any of those did not hold, so the test ends
 *                                at once instead of waiting out its timeout
 *
 * SPDX-License-Identifier: MIT OR Apache-2.0
 */

#include <string.h>

#include "ch.h"
#include "hal.h"

#include <nros/app_start_stop.h>
#include <nros/platform.h>
#include <nros/platform_timer.h>

/* The image's beat counter (`beat_pkg`), an AtomicU32. */
extern volatile uint32_t nros_fixture_beats;

/* GitHub #8098 -- a sleep of `ms` in slices one interval can hold: on a
 * kernel with 16-bit intervals `TIME_MS2I(500)` does not fit `sysinterval_t`
 * (65,534 ticks at 1 MHz), and the host's own sleeps would be cut short. */
static void host_sleep_ms(uint32_t ms) {
    while (ms > 0u) {
        const uint32_t slice = ms > 50u ? 50u : ms;
        chThdSleepMilliseconds(slice);
        ms -= slice;
    }
}

static uint32_t beats_over(uint32_t ms) {
    uint32_t before = nros_fixture_beats;
    host_sleep_ms(ms);
    return nros_fixture_beats - before;
}

static void line(const char *s) {
    (void)sdWrite(&SD3, (const uint8_t *)s, strlen(s));
    (void)sdWrite(&SD3, (const uint8_t *)"\r\n", 2);
}

/* `<label><n>` on one line, with no C library stdio: a host firmware
 * brings its own printf family (ArduPilot's is `--wrap`ed in), and libc's
 * pulls in `vfprintf`, which the board forbids. */
static void line_num(const char *label, long n) {
    char buf[24];
    char *p = buf + sizeof(buf);
    unsigned long u = n < 0 ? 0UL - (unsigned long)n : (unsigned long)n;
    *--p = '\0';
    do {
        *--p = (char)('0' + u % 10u);
        u /= 10u;
    } while (u != 0u);
    if (n < 0) {
        *--p = '-';
    }
    (void)sdWrite(&SD3, (const uint8_t *)label, strlen(label));
    line(p);
}

/* The image's console: built against this host's kernel, the board neither
 * starts the HAL nor owns a UART, so its output comes here, as it would to
 * ArduPilot's console. */
void nros_chibios_host_console_write(const uint8_t *buf, size_t len);
void nros_chibios_host_console_write(const uint8_t *buf, size_t len) {
    (void)sdWrite(&SD3, buf, len);
}

/* The printf family is this firmware's own: the link passes `--wrap=printf`,
 * so a `printf` anywhere in the image lands here, on the console, unformatted,
 * and never reaches the C library's stdio. */
int __wrap_printf(const char *fmt, ...) {
    size_t n = strlen(fmt);
    (void)sdWrite(&SD3, (const uint8_t *)fmt, n);
    return (int)n;
}

/* ---- GitHub #8098: the port's timing, on any system-timer width ----
 *
 * Each check is measured on the kernel's own 64-bit timestamp (ticks of
 * CH_CFG_ST_FREQUENCY, 1 MHz here), never on the port clock it checks, and
 * each is on time when it is never early and at most `TIMING_SLACK_US` late.
 * On a kernel with 16-bit intervals the system time wraps every 65.5 ms, so a
 * 200 ms wait crosses three wraps and a timer of 200 ms is three intervals.
 * The relation timestamp-to-wall-time is Renode's, not checked here. */
#define TIMING_SLACK_US 2000u

static uint64_t ts_us(void) {
    return (uint64_t)chVTGetTimeStamp() * 1000000u / CH_CFG_ST_FREQUENCY;
}

static volatile uint64_t s_oneshot_at;
static volatile uint64_t s_periodic_at[4];
static volatile uint32_t s_periodic_n;

/* Timer callbacks run in interrupt context with the kernel locked: the
 * I-class read only. */
static void on_oneshot(void* u) {
    (void)u;
    s_oneshot_at = (uint64_t)chVTGetTimeStampI() * 1000000u / CH_CFG_ST_FREQUENCY;
}

static void on_periodic(void* u) {
    (void)u;
    const uint32_t n = s_periodic_n;
    if (n < 4u) {
        s_periodic_at[n] = (uint64_t)chVTGetTimeStampI() * 1000000u / CH_CFG_ST_FREQUENCY;
    }
    s_periodic_n = n + 1u;
}

/* `late` against `want`: on time when 0 <= late - want <= slack. Reports the
 * measured value and folds the verdict into `*ok`. */
static void timing(const char* label, uint64_t measured, uint64_t want, int* ok) {
    line_num(label, (long)measured);
    if (measured < want || measured - want > TIMING_SLACK_US) {
        *ok = 0;
    }
}

static int port_timing(void) {
    int ok = 1;

    /* The port clock across wraps: 25 reads 20 ms apart (500 ms, over seven
     * 16-bit wraps), each step the sleep's length by the timestamp. */
    uint64_t prev_clock = nros_platform_clock_ns();
    uint64_t prev_ts = ts_us();
    uint64_t worst = 0;
    for (int i = 0; i < 25; i++) {
        host_sleep_ms(20);
        const uint64_t c = nros_platform_clock_ns();
        const uint64_t t = ts_us();
        if (c < prev_clock) {
            ok = 0;
        }
        const uint64_t dc = (c - prev_clock) / 1000u;
        const uint64_t dt = t - prev_ts;
        const uint64_t err = dc > dt ? dc - dt : dt - dc;
        if (err > worst) {
            worst = err;
        }
        prev_clock = c;
        prev_ts = t;
    }
    line_num("host: timing clock_step_err_us=", (long)worst);
    if (worst > 50u) {
        ok = 0;
    }

    /* A 200 ms sleep. */
    uint64_t t0 = ts_us();
    nros_platform_sleep_us(200000u);
    timing("host: timing sleep_us=", ts_us() - t0, 200000u, &ok);

    /* A 200 ms timed wait on a wake object nothing signals. */
    static uint64_t wake_storage[16];
    if (nros_platform_wake_storage_size() > sizeof(wake_storage) ||
        nros_platform_wake_init(wake_storage) != 0) {
        line("host: timing wake_init failed");
        ok = 0;
    } else {
        t0 = ts_us();
        const int8_t r = nros_platform_wake_wait_ms(wake_storage, 200u);
        timing("host: timing wait_us=", ts_us() - t0, 200000u, &ok);
        if (r != 1) {
            ok = 0;
        }
        (void)nros_platform_wake_drop(wake_storage);
    }

    /* A 200 ms one-shot. */
    s_oneshot_at = 0;
    t0 = ts_us();
    void* one = nros_platform_timer_create_oneshot(200000u, on_oneshot, NULL);
    if (one == NULL) {
        line("host: timing oneshot refused");
        ok = 0;
    } else {
        host_sleep_ms(300);
        timing("host: timing oneshot_us=", s_oneshot_at == 0 ? 0 : s_oneshot_at - t0, 200000u, &ok);
        nros_platform_timer_destroy(one);
    }

    /* A 150 ms periodic: four expiries, the k-th at k * 150 ms from the
     * start, so a period that drifts shows in the last. */
    s_periodic_n = 0;
    t0 = ts_us();
    void* per = nros_platform_timer_create_periodic(150000u, on_periodic, NULL);
    if (per == NULL) {
        line("host: timing periodic refused");
        ok = 0;
    } else {
        host_sleep_ms(650);
        nros_platform_timer_destroy(per);
        line_num("host: timing periodic_n=", (long)s_periodic_n);
        if (s_periodic_n < 4u) {
            ok = 0;
        } else {
            timing("host: timing periodic_first_us=", s_periodic_at[0] - t0, 150000u, &ok);
            timing("host: timing periodic_fourth_us=", s_periodic_at[3] - t0, 600000u, &ok);
        }
    }

    line_num("host: timing ok=", ok);
    return ok;
}

#if defined(NROS_FIXTURE_FORBIDDEN_FOPEN)
/* The negative control (build.sh): an `fopen` in the image, which the board
 * forbids and `nros board check-link` must refuse. A definition, not a call:
 * picolibc's own `fopen` needs a system-call layer this host does not have,
 * so calling it would fail the link before the check could see it. */
void *fopen(const char *path, const char *mode);
void *fopen(const char *path, const char *mode) {
    (void)path;
    (void)mode;
    return 0;
}
#endif

int main(void) {
    halInit();
    chSysInit();
    sdStart(&SD3, NULL);

    line_num("host: st_resolution=", (long)CH_CFG_ST_RESOLUTION);
    const int timing_ok = port_timing();

    int first = nros_app_start();
    line_num("host: start=", first);
    int again = nros_app_start();
    line_num("host: start again=", again);
    uint32_t running = beats_over(500);
    line_num("host: beats running=", (long)running);
    nros_app_stop();
    line("host: stopped");
    uint32_t after = beats_over(500);
    line_num("host: beats after stop=", (long)after);
    if (timing_ok && first == 0 && again == NROS_APP_ALREADY_STARTED && running > 0 && after == 0) {
        line("HOST OK");
    } else {
        line("HOST FAIL");
    }
    for (;;) {
        host_sleep_ms(1000);
    }
}

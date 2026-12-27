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
 *   HOST OK                      start was 0, the second -2, the image ran
 *                                (beats while running) and stopped (none
 *                                after)
 *   HOST FAIL                    any of those did not hold, so the test ends
 *                                at once instead of waiting out its timeout
 *
 * SPDX-License-Identifier: MIT OR Apache-2.0
 */

#include <string.h>

#include "ch.h"
#include "hal.h"

#include <nros/app_start_stop.h>

/* The image's beat counter (`beat_pkg`), an AtomicU32. */
extern volatile uint32_t nros_fixture_beats;

static uint32_t beats_over(uint32_t ms) {
    uint32_t before = nros_fixture_beats;
    chThdSleepMilliseconds(ms);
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
    if (first == 0 && again == NROS_APP_ALREADY_STARTED && running > 0 && after == 0) {
        line("HOST OK");
    } else {
        line("HOST FAIL");
    }
    for (;;) {
        chThdSleepMilliseconds(1000);
    }
}

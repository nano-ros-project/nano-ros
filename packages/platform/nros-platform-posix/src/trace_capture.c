/**
 * @file trace_capture.c
 * @brief The trace ring's capture file on a POSIX host image.
 *
 * `nros run --trace FILE` sets NROS_TRACE_OUT, and the image streams its
 * trace ring into that file. The ring lives in `nros-node`; this TU only owns
 * the file and the drain thread. The ring's default install starts it, for
 * every hosted image: Rust, C and C++, a boot-funnel entry or a test binary
 * that opens an executor directly. It used to be the Linux Rust board's
 * boot funnel alone, so a C or C++ host image filled the ring and wrote
 * nothing.
 *
 * Its own translation unit for the reason `termination.c` is (issue 1776): a
 * static archive member is linked whole when any symbol in it is needed, and
 * only an image built with the trace ring references this one.
 *
 * The drain thread runs at SCHED_OTHER, stated rather than inherited, below every
 * real-time tier the image runs, and wakes every 100 ms. The process's
 * exit drains what is left: the termination guard turns SIGTERM / SIGINT into
 * an ordinary return from the spin, so `atexit` runs on the path `nros run`
 * uses to stop an image. Writes go straight to the file descriptor, with no
 * stdio buffer, so what a flush wrote is on disk even if a second signal ends
 * the process by the default action.
 */
/* GitHub #7963. */
#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

/** One piece of the capture, handed to the drain's writer. */
typedef void (*nros_posix_trace_write_fn)(void* ctx, const uint8_t* data, uint32_t len);
/** `nros_trace_ring_stream_drain`'s shape: drain the ring through `write`;
 * `UINT32_MAX` when another caller is draining right now. */
typedef uint32_t (*nros_posix_trace_drain_fn)(nros_posix_trace_write_fn write, void* ctx);

/** How often the drain thread flushes, in milliseconds. */
#define NROS_POSIX_TRACE_FLUSH_MS 100

static atomic_int trace_started;
static int trace_fd = -1;
static nros_posix_trace_drain_fn trace_drain;

static void trace_write(void* ctx, const uint8_t* data, uint32_t len) {
    (void)ctx;
    while (len > 0) {
        ssize_t n = write(trace_fd, data, len);
        if (n < 0) {
            if (errno == EINTR) {
                continue;
            }
            return;
        }
        data += n;
        len -= (uint32_t)n;
    }
}

static void trace_flush_at_exit(void) {
    /* The drain thread may be mid-flush; the ring refuses a second drainer, so
     * wait for it rather than skip the tail. */
    const struct timespec ms = {0, 1000000L};
    for (int i = 0; i < 200; ++i) {
        if (trace_drain(trace_write, NULL) != UINT32_MAX) {
            return;
        }
        nanosleep(&ms, NULL);
    }
}

static void* trace_drain_thread(void* arg) {
    (void)arg;
    const struct timespec period = {0, NROS_POSIX_TRACE_FLUSH_MS * 1000000L};
    for (;;) {
        nanosleep(&period, NULL);
        (void)trace_drain(trace_write, NULL);
    }
    return NULL;
}

/**
 * Start streaming the trace ring to the file `path` (`len` bytes, not
 * NUL-terminated) through `drain`. Idempotent: the first call opens the file
 * and starts the thread; every later call does nothing.
 *
 * @return 1 when the capture is running (now or already), 0 when there is no
 *         path, -1 when the file could not be created (the trace stays in
 *         RAM, and stderr says why).
 */
int nros_posix_trace_capture_start(const char* path, size_t len, nros_posix_trace_drain_fn drain) {
    if (path == NULL || len == 0 || drain == NULL) {
        return 0;
    }
    int expected = 0;
    if (!atomic_compare_exchange_strong(&trace_started, &expected, 1)) {
        return 1;
    }
    char name[4096];
    if (len >= sizeof(name)) {
        fprintf(stderr,
                "nros: trace capture: NROS_TRACE_OUT is %zu bytes, over the %zu this "
                "reads; the trace stays in RAM\n",
                len, sizeof(name) - 1);
        return -1;
    }
    memcpy(name, path, len);
    name[len] = '\0';
    int fd = open(name, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0644);
    if (fd < 0) {
        fprintf(stderr, "nros: trace capture: cannot create %s: %s; the trace stays in RAM\n", name,
                strerror(errno));
        return -1;
    }
    trace_fd = fd;
    trace_drain = drain;
    (void)atexit(trace_flush_at_exit);

    pthread_attr_t attr;
    pthread_t thread;
    int rc = pthread_attr_init(&attr);
    if (rc == 0) {
        (void)pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
        /* A thread inherits its creator's policy by default, and the ring may
         * be installed from a SCHED_FIFO tier: state SCHED_OTHER instead. */
        struct sched_param prio = {0};
        (void)pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED);
        (void)pthread_attr_setschedpolicy(&attr, SCHED_OTHER);
        (void)pthread_attr_setschedparam(&attr, &prio);
        rc = pthread_create(&thread, &attr, trace_drain_thread, NULL);
        (void)pthread_attr_destroy(&attr);
    }
    if (rc != 0) {
        fprintf(stderr, "nros: trace capture: no drain thread (%s); the file is written at exit\n",
                strerror(rc));
    }
    return 1;
}

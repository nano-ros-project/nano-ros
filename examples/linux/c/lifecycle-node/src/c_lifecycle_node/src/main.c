/// @file main.c
/// @brief C lifecycle example — one managed node, driven by `ros2 lifecycle`.
///
/// The node is bound to the executor (`rclc_executor_node_init`), then made a
/// lifecycle node with rclc's lifecycle API (`rclc_make_node_a_lifecycle_node`).
/// Its five REP-2002 lifecycle services are served under the node's own name,
/// as a stock rclcpp lifecycle node's are. Run it and, while
/// it spins, drive it from ROS 2:
///
/// ```console
/// $ ./c_lifecycle_node &
/// $ ros2 lifecycle nodes
/// $ ros2 lifecycle get  /c_lifecycle_node
/// $ ros2 lifecycle set  /c_lifecycle_node configure
/// $ ros2 lifecycle set  /c_lifecycle_node activate
/// ```
///
/// (Add `--no-daemon` if a `ros2` daemon from an earlier session still holds a
/// stale graph.)
///
/// Each transition callback prints one line, so a test can see that the
/// node's own code ran. `NROS_SPIN_MS` bounds the run; unset, it spins until
/// killed.
/* `clock_gettime` and `CLOCK_MONOTONIC` under a strict C standard. */
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

#include <rclc/executor.h>
#include <rclc/init.h>
#include <rclc/node.h>
#include <rclc_lifecycle/rclc_lifecycle.h>

/* Static allocation: every nros struct lives in .bss, not on the stack. */
static struct {
    rclc_support_t support;
    rclc_executor_t executor;
    rcl_node_t node;
    rcl_lifecycle_state_machine_t state_machine;
    rclc_lifecycle_node_t lifecycle_node;
    rclc_lifecycle_service_context_t lifecycle_context;
} app;

/* The transition callbacks, as rclc writes them: `RCL_RET_OK` is success,
 * anything else failure. All succeed. */
static int on_configure(void) {
    printf("on_configure\n");
    return RCL_RET_OK;
}

static int on_activate(void) {
    printf("on_activate\n");
    return RCL_RET_OK;
}

static int on_deactivate(void) {
    printf("on_deactivate\n");
    return RCL_RET_OK;
}

static int on_cleanup(void) {
    printf("on_cleanup\n");
    return RCL_RET_OK;
}

static int on_shutdown(void) {
    printf("on_shutdown\n");
    return RCL_RET_OK;
}

/* How long to spin, in ms. Unset or 0: until the process is killed. */
static unsigned spin_ms(void) {
    const char* s = getenv("NROS_SPIN_MS");
    if (s == NULL || *s == '\0') {
        return 0u;
    }
    long v = strtol(s, NULL, 10);
    return v > 0 ? (unsigned)v : 0u;
}

/* Milliseconds on the monotonic clock. The spin budget is wall time: a
 * `spin_some` returns as soon as it has done work, so counting calls as
 * 100 ms each ends a busy run early. */
static uint64_t monotonic_ms(void) {
    struct timespec ts;
    (void)clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000u + (uint64_t)ts.tv_nsec / 1000000u;
}

static int run(void) {
    rcl_allocator_t allocator = rcl_get_default_allocator();
    RCLC_CHECK_RET(rclc_support_init(&app.support, 0, NULL, &allocator), 1);
    /* 8 handles: the five lifecycle services plus headroom. */
    RCLC_CHECK_RET(rclc_executor_init(&app.executor, &app.support.context, 8, NULL), 1);

    /* The namespace is explicit: NULL options leave it EMPTY, and an empty
     * namespace is not the root one. */
    rcl_node_options_t node_opts = rcl_node_get_default_options();
    node_opts.namespace_[0] = (uint8_t)'/';
    node_opts.namespace_len = 1;
    RCLC_CHECK_RET(
        rclc_executor_node_init(&app.executor, &app.node, "c_lifecycle_node", &node_opts), 1);

    /* A lifecycle node: its own state machine, and the five REP-2002
     * services on the node bound above (/c_lifecycle_node/get_state,
     * /c_lifecycle_node/change_state, ...). */
    app.state_machine = rcl_lifecycle_get_zero_initialized_state_machine();
    RCLC_CHECK_RET(rclc_make_node_a_lifecycle_node(&app.lifecycle_node, &app.node,
                                                   &app.state_machine, &allocator, true),
                   2);
    app.lifecycle_context.lifecycle_node = &app.lifecycle_node;
    RCLC_CHECK_RET(rclc_lifecycle_init_get_state_server(&app.lifecycle_context, &app.executor), 2);
    RCLC_CHECK_RET(
        rclc_lifecycle_init_get_available_states_server(&app.lifecycle_context, &app.executor), 2);
    RCLC_CHECK_RET(rclc_lifecycle_init_change_state_server(&app.lifecycle_context, &app.executor),
                   2);
    RCLC_CHECK_RET(rclc_lifecycle_register_on_configure(&app.lifecycle_node, on_configure), 3);
    RCLC_CHECK_RET(rclc_lifecycle_register_on_activate(&app.lifecycle_node, on_activate), 3);
    RCLC_CHECK_RET(rclc_lifecycle_register_on_deactivate(&app.lifecycle_node, on_deactivate), 3);
    RCLC_CHECK_RET(rclc_lifecycle_register_on_cleanup(&app.lifecycle_node, on_cleanup), 3);
    /* rclc keys shutdown by the transition it is: one from each primary state. */
    RCLC_CHECK_RET(rclc_lifecycle_register_callback(&app.lifecycle_node,
                                                    RCLC_LIFECYCLE_TRANSITION_SHUTDOWN_UNCONFIGURED,
                                                    on_shutdown),
                   3);
    RCLC_CHECK_RET(rclc_lifecycle_register_callback(&app.lifecycle_node,
                                                    RCLC_LIFECYCLE_TRANSITION_SHUTDOWN_INACTIVE,
                                                    on_shutdown),
                   3);
    RCLC_CHECK_RET(rclc_lifecycle_register_callback(
                       &app.lifecycle_node, RCLC_LIFECYCLE_TRANSITION_SHUTDOWN_ACTIVE, on_shutdown),
                   3);

    printf("Lifecycle services registered on /c_lifecycle_node\n");
    printf("Ready. Drive it with `ros2 lifecycle set /c_lifecycle_node configure`.\n");

    /* Each spin drains the lifecycle services, so `ros2 lifecycle` round-trips. */
    const unsigned budget = spin_ms();
    const uint64_t start = monotonic_ms();
    while (budget == 0u || monotonic_ms() - start < budget) {
        (void)rclc_executor_spin_some(&app.executor, 100ULL * 1000ULL * 1000ULL);
    }

    rclc_lifecycle_node_fini(&app.lifecycle_node, &allocator);
    rclc_executor_fini(&app.executor);
    rclc_support_fini(&app.support);
    return 0;
}

int main(int argc, char** argv) {
    (void)argc;
    (void)argv;
    // Line-buffer stdout: glibc full-buffers non-tty stdout, so when piped to
    // a test harness each line must flush on its newline.
#ifdef _IOLBF
    setvbuf(stdout, NULL, _IOLBF, 0);
#endif
    return run();
}

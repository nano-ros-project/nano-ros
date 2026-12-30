/// @file main.c
/// @brief Two managed C nodes in one image, each with its own lifecycle.
///
/// `/lc_alpha` and `/lc_beta` are both bound to one executor
/// (`rclc_executor_node_init`). Each is made a lifecycle node with rclc's
/// lifecycle API (`rclc_make_node_a_lifecycle_node`), so it has its own five
/// REP-2002 services and its own state machine, and `ros2 lifecycle` drives
/// one without moving the other:
///
/// ```console
/// $ ./c_lifecycle_pair &
/// $ ros2 lifecycle nodes
/// $ ros2 lifecycle set /lc_alpha configure
/// $ ros2 lifecycle set /lc_alpha activate
/// $ ros2 topic echo /lc_alpha/chatter std_msgs/msg/String
/// ```
///
/// Each node publishes `<node>: <n>` on `/<node>/chatter` from one shared
/// timer. Nothing goes out until that node is `active`: a managed node's
/// publishers follow its state. Publishing stops at `deactivate` and resumes
/// at the next `activate`. Each `on_activate` also publishes one
/// `<node>: activated` line, which goes out because a node's publishers are
/// active by the time its `on_activate` runs.
///
/// Every transition callback prints `<node> on_<transition>`, so a test can
/// see which node's own code ran. `NROS_SPIN_MS` bounds the run; unset, it
/// spins until killed.
/* `clock_gettime` and `CLOCK_MONOTONIC` under a strict C standard. */
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include <rclc/executor.h>
#include <rclc/init.h>
#include <rclc/node.h>
#include <rclc/publisher.h>
#include <rclc/timer.h>
#include <rclc_lifecycle/rclc_lifecycle.h>

#include "std_msgs.h"

#define NODE_COUNT 2

typedef struct {
    const char* name;
    const char* topic;
    rcl_node_t node;
    rcl_lifecycle_state_machine_t state_machine;
    rclc_lifecycle_node_t lifecycle_node;
    rcl_publisher_t publisher;
    std_msgs__msg__String message;
    std_msgs__msg__String__Storage storage;
    int count;
} managed_t;

/* Static allocation: every nros struct lives in .bss, not on the stack. */
static struct {
    rclc_support_t support;
    rclc_executor_t executor;
    rcl_timer_t timer;
    managed_t nodes[NODE_COUNT];
} app = {
    .nodes =
        {
            {.name = "lc_alpha", .topic = "/lc_alpha/chatter"},
            {.name = "lc_beta", .topic = "/lc_beta/chatter"},
        },
};

/* Publish `<node>: <text>` on the node's own topic. A node that is not
 * active drops it: the publisher follows the node's state. */
static void say(managed_t* m, const char* text) {
    snprintf(m->message.data.data, m->message.data.capacity, "%s: %s", m->name, text);
    m->message.data.size = strlen(m->message.data.data);
    (void)rcl_publish(&m->publisher, &m->message, NULL);
}

static void timer_callback(struct rcl_timer_t* timer, int64_t last_call_time) {
    (void)timer;
    (void)last_call_time;
    char text[16];
    for (int i = 0; i < NODE_COUNT; ++i) {
        managed_t* m = &app.nodes[i];
        snprintf(text, sizeof text, "%d", ++m->count);
        say(m, text);
    }
}

/* The transition callbacks. rclc's take no argument, so each node has its
 * own set, reaching its `managed_t` through file-scope state, as a stock
 * rclc callback reaches its data. */
static int configure_node(int i) {
    printf("%s on_configure\n", app.nodes[i].name);
    return RCL_RET_OK;
}

static int activate_node(int i) {
    printf("%s on_activate\n", app.nodes[i].name);
    say(&app.nodes[i], "activated");
    return RCL_RET_OK;
}

static int deactivate_node(int i) {
    printf("%s on_deactivate\n", app.nodes[i].name);
    return RCL_RET_OK;
}

static int cleanup_node(int i) {
    printf("%s on_cleanup\n", app.nodes[i].name);
    return RCL_RET_OK;
}

static int shutdown_node(int i) {
    printf("%s on_shutdown\n", app.nodes[i].name);
    return RCL_RET_OK;
}

#define NODE_CALLBACKS(i)                                                                          \
    static int on_configure_##i(void) {                                                            \
        return configure_node(i);                                                                  \
    }                                                                                              \
    static int on_activate_##i(void) {                                                             \
        return activate_node(i);                                                                   \
    }                                                                                              \
    static int on_deactivate_##i(void) {                                                           \
        return deactivate_node(i);                                                                 \
    }                                                                                              \
    static int on_cleanup_##i(void) {                                                              \
        return cleanup_node(i);                                                                    \
    }                                                                                              \
    static int on_shutdown_##i(void) {                                                             \
        return shutdown_node(i);                                                                   \
    }

NODE_CALLBACKS(0)
NODE_CALLBACKS(1)

typedef struct {
    int (*configure)(void);
    int (*activate)(void);
    int (*deactivate)(void);
    int (*cleanup)(void);
    int (*shutdown)(void);
} callbacks_t;

static const callbacks_t CALLBACKS[NODE_COUNT] = {
    {on_configure_0, on_activate_0, on_deactivate_0, on_cleanup_0, on_shutdown_0},
    {on_configure_1, on_activate_1, on_deactivate_1, on_cleanup_1, on_shutdown_1},
};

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

/* Bind one node, give it a publisher, and make it a lifecycle node with its
 * own services and its own callbacks. */
static rcl_ret_t make_managed(int i, rcl_allocator_t* allocator) {
    managed_t* m = &app.nodes[i];
    const callbacks_t* cb = &CALLBACKS[i];
    /* The namespace is explicit: NULL options leave it EMPTY, and an empty
     * namespace is not the root one. */
    rcl_node_options_t opts = rcl_node_get_default_options();
    opts.namespace_[0] = (uint8_t)'/';
    opts.namespace_len = 1;
    rcl_ret_t ret = rclc_executor_node_init(&app.executor, &m->node, m->name, &opts);
    if (ret != RCL_RET_OK) {
        return ret;
    }
    ret = rclc_publisher_init_default(&m->publisher, &m->node,
                                      ROSIDL_GET_MSG_TYPE_SUPPORT(std_msgs, msg, String), m->topic);
    if (ret != RCL_RET_OK) {
        return ret;
    }
    std_msgs__msg__String__init_in(&m->message, &m->storage);

    /* /<node>/get_state, /<node>/change_state, ... and a machine of its own. */
    m->state_machine = rcl_lifecycle_get_zero_initialized_state_machine();
    ret = rclc_make_node_a_lifecycle_node(&m->lifecycle_node, &m->node, &m->state_machine,
                                          allocator, true);
    if (ret != RCL_RET_OK) {
        return ret;
    }
    rclc_lifecycle_node_t* ln = &m->lifecycle_node;
    if ((ret = rclc_lifecycle_register_on_configure(ln, cb->configure)) != RCL_RET_OK ||
        (ret = rclc_lifecycle_register_on_activate(ln, cb->activate)) != RCL_RET_OK ||
        (ret = rclc_lifecycle_register_on_deactivate(ln, cb->deactivate)) != RCL_RET_OK ||
        (ret = rclc_lifecycle_register_on_cleanup(ln, cb->cleanup)) != RCL_RET_OK) {
        return ret;
    }
    /* rclc keys shutdown by the transition it is: one from each primary state. */
    const unsigned shutdowns[] = {RCLC_LIFECYCLE_TRANSITION_SHUTDOWN_UNCONFIGURED,
                                  RCLC_LIFECYCLE_TRANSITION_SHUTDOWN_INACTIVE,
                                  RCLC_LIFECYCLE_TRANSITION_SHUTDOWN_ACTIVE};
    for (size_t k = 0; k < sizeof shutdowns / sizeof shutdowns[0]; ++k) {
        if ((ret = rclc_lifecycle_register_callback(ln, shutdowns[k], cb->shutdown)) !=
            RCL_RET_OK) {
            return ret;
        }
    }
    return RCL_RET_OK;
}

static int run(void) {
    rcl_allocator_t allocator = rcl_get_default_allocator();
    RCLC_CHECK_RET(rclc_support_init(&app.support, 0, NULL, &allocator), 1);
    /* 16 handles: five lifecycle services per node, the timer, headroom. */
    RCLC_CHECK_RET(rclc_executor_init(&app.executor, &app.support.context, 16, NULL), 1);

    for (int i = 0; i < NODE_COUNT; ++i) {
        RCLC_CHECK_RET(make_managed(i, &allocator), 2);
        printf("Lifecycle services registered on /%s\n", app.nodes[i].name);
    }

    /* One timer for both nodes: each tick tries both publishers. */
    RCLC_CHECK_RET(rclc_timer_init_default(&app.timer, &app.support, 200000000ULL, timer_callback),
                   3);
    RCLC_CHECK_RET(rclc_executor_add_timer(&app.executor, &app.timer), 3);

    printf("Ready. Drive them with `ros2 lifecycle set /lc_alpha configure`.\n");

    const unsigned budget = spin_ms();
    const uint64_t start = monotonic_ms();
    while (budget == 0u || monotonic_ms() - start < budget) {
        (void)rclc_executor_spin_some(&app.executor, 100ULL * 1000ULL * 1000ULL);
    }

    rcl_timer_fini(&app.timer);
    for (int i = 0; i < NODE_COUNT; ++i) {
        rclc_lifecycle_node_fini(&app.nodes[i].lifecycle_node, &allocator);
        rcl_publisher_fini(&app.nodes[i].publisher, &app.nodes[i].node);
    }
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

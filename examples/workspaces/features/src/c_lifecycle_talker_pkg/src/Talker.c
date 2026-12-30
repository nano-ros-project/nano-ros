/// @file Talker.c
/// @brief Managed-node C component.
///
/// Publishes a monotonic counter on /chatter (std_msgs/Int32) every 1 s with the
/// C API (`rcl_publish`).
/// The component makes its own node a lifecycle node with rclc's lifecycle API
/// (`rclc_make_node_a_lifecycle_node`) and registers its transition callbacks;
/// the launch file's autostart then drives it to `active`. `on_configure`
/// resets the counter and `on_activate` prints one line, so the e2e test can
/// see that the component's own code ran, beside `ros2 lifecycle get /talker`
/// returning `active` at boot. The publisher follows the node's state.

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include <rclc/rclc.h>
#include <rclc_lifecycle/rclc_lifecycle.h>

#include "std_msgs.h"

typedef struct {
    rcl_publisher_t pub;
    rcl_timer_t timer;
    int32_t counter;
    rcl_lifecycle_state_machine_t state_machine;
    rclc_lifecycle_node_t lifecycle_node;
} talker_t;

/* rclc's callbacks take no argument: they reach the component through
 * file-scope state, as a stock rclc callback reaches its data. One talker
 * per image here. */
static talker_t* g_talker;

static int on_configure(void) {
    g_talker->counter = 0;
    return RCL_RET_OK;
}

/* MIRRORED by nros_tests::output::LIFECYCLE_COMPONENT_ACTIVATED. */
static int on_activate(void) {
    printf("lifecycle talker: activated\n");
    return RCL_RET_OK;
}

static void on_tick(rcl_timer_t* timer, int64_t last_call_time) {
    talker_t* self = RCLC_CONTAINER_OF(timer, talker_t, timer);
    (void)last_call_time;
    std_msgs__msg__Int32 msg;
    memset(&msg, 0, sizeof(msg));
    msg.data = self->counter;
    if (rcl_publish(&self->pub, &msg, NULL) == RCL_RET_OK) {
        printf("Published: %d\n", self->counter);
    }
    self->counter++;
}

static rcl_ret_t talker_configure(rcl_node_t* node, rclc_executor_t* executor, talker_t* self) {
    setvbuf(stdout, NULL, _IOLBF, 0);
    self->counter = 0;
    self->pub = rcl_get_zero_initialized_publisher();
    rcl_ret_t rc = rclc_publisher_init_default(
        &self->pub, node, ROSIDL_GET_MSG_TYPE_SUPPORT(std_msgs, msg, Int32), "/chatter");
    if (rc != RCL_RET_OK) {
        return rc;
    }
    self->timer = rcl_get_zero_initialized_timer();
    rcl_ret_t trc = rclc_timer_init_default(&self->timer, NULL, 1000ULL * 1000000ULL, on_tick);
    if (trc != RCL_RET_OK) {
        return trc;
    }
    trc = rclc_executor_add_timer(executor, &self->timer);
    if (trc != RCL_RET_OK) {
        return trc;
    }
    /* A lifecycle node: its own machine and services, and these callbacks. */
    g_talker = self;
    rcl_allocator_t allocator = rcl_get_default_allocator();
    self->state_machine = rcl_lifecycle_get_zero_initialized_state_machine();
    trc = rclc_make_node_a_lifecycle_node(&self->lifecycle_node, node, &self->state_machine,
                                          &allocator, true);
    if (trc != RCL_RET_OK) {
        return trc;
    }
    trc = rclc_lifecycle_register_on_configure(&self->lifecycle_node, on_configure);
    if (trc != RCL_RET_OK) {
        return trc;
    }
    return rclc_lifecycle_register_on_activate(&self->lifecycle_node, on_activate);
}

RCLC_C_COMPONENT(talker_t, talker_configure)

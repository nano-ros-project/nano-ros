/*
 * The C datagram sender image: every 100 ms it sends `nros-datagram-c-<n>`
 * through the `panel` sender its system.toml declares.
 */
#include <stdio.h>

#include <rclc/datagram.h>
#include <rclc/rclc.h>

typedef struct {
    rcl_timer_t timer;
    rclc_datagram_sender_t tx;
    unsigned sent;
} sender_t;

/* A timer callback carries no context, and this component has one instance. */
static sender_t* g_sender;

static void on_send(rcl_timer_t* timer, int64_t last_call_time) {
    (void)timer;
    (void)last_call_time;
    sender_t* self = g_sender;
    if (self == NULL) {
        return;
    }
    char payload[64];
    int len = snprintf(payload, sizeof(payload), "nros-datagram-c-%u", self->sent);
    if (len > 0 &&
        rclc_datagram_send(&self->tx, (const uint8_t*)payload, (size_t)len) == RCL_RET_OK) {
        self->sent++;
    }
}

static rcl_ret_t sender_configure(rcl_node_t* node, rclc_executor_t* executor, sender_t* self) {
    rcl_ret_t rc = rclc_datagram_sender_init(&self->tx, node, "panel");
    if (rc != RCL_RET_OK) {
        printf("dg_c: no datagram sender `panel`\n");
        return rc;
    }
    self->sent = 0;
    g_sender = self;
    self->timer = rcl_get_zero_initialized_timer();
    rc = rclc_timer_init_default(&self->timer, NULL, 100ULL * 1000000ULL, on_send);
    if (rc != RCL_RET_OK) {
        return rc;
    }
    return rclc_executor_add_timer(executor, &self->timer);
}

RCLC_C_COMPONENT(sender_t, sender_configure)

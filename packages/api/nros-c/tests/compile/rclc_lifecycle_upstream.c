/* An rclc lifecycle program written against upstream rclc's
 * `<rclc_lifecycle/rclc_lifecycle.h>`, in the shape rclc's own lifecycle
 * example takes: make the node a lifecycle node, add the three service
 * servers to the executor, register `int (*)(void)` callbacks, and drive it.
 * Every declaration upstream's header has is reached, with upstream's types.
 *
 * Syntax-only, -Werror (`just check c`): what this pins is a name, a type or
 * a signature that differs from upstream's, and each one fails to compile.
 * A `lifecycle_msgs` include is the image's own generated package, so this
 * TU spells the transition ids it needs as numbers instead.
 *
 * The node here comes from `rclc_executor_node_init`, bound before it is made
 * a lifecycle node. rclc's own order -- `rclc_node_init_default`, then the
 * executor at the `rclc_lifecycle_init_*_server` calls -- is rclc's example
 * itself, run unchanged by `tests/run/rclc_lifecycle_upstream_order.c`.
 */

#include <rcl/error_handling.h>
#include <rcutils/logging_macros.h>

#include <rclc/executor.h>
#include <rclc/rclc.h>

#include "rclc_lifecycle/rclc_lifecycle.h"

#include <stdbool.h>
#include <stdio.h>

#define RCCHECK(fn)                                                                                \
    {                                                                                              \
        rcl_ret_t temp_rc = fn;                                                                    \
        if ((temp_rc != RCL_RET_OK)) {                                                             \
            printf("Failed status on line %d: %d. Aborting.\n", __LINE__, (int)temp_rc);           \
            return 1;                                                                              \
        }                                                                                          \
    }

static int configures;

/* upstream's callbacks are `int (*)(void)`; a `rcl_ret_t` return is that. */
rcl_ret_t my_on_configure(void);
rcl_ret_t my_on_configure(void) {
    configures++;
    return RCL_RET_OK;
}

static int my_on_activate(void) {
    return RCL_RET_OK;
}
static int my_on_deactivate(void) {
    return RCL_RET_OK;
}
static int my_on_cleanup(void) {
    return RCL_RET_OK;
}
static int my_on_shutdown(void) {
    return RCL_RET_OK;
}

int main(int argc, const char* argv[]) {
    rcl_allocator_t allocator = rcl_get_default_allocator();
    rclc_support_t support;
    RCCHECK(rclc_support_init(&support, argc, argv, &allocator));

    rclc_executor_t executor = rclc_executor_get_zero_initialized_executor();
    RCCHECK(rclc_executor_init(&executor, &support.context, 4, &allocator));

    rcl_node_t my_node = rcl_get_zero_initialized_node();
    RCCHECK(rclc_executor_node_init(&executor, &my_node, "lifecycle_node", NULL));

    rcl_lifecycle_state_machine_t state_machine_ =
        rcl_lifecycle_get_zero_initialized_state_machine();
    rclc_lifecycle_node_t lifecycle_node;
    RCCHECK(rclc_make_node_a_lifecycle_node(&lifecycle_node, &my_node, &state_machine_, &allocator,
                                            true));

    rclc_lifecycle_service_context_t context;
    context.lifecycle_node = &lifecycle_node;
    RCCHECK(rclc_lifecycle_init_get_state_server(&context, &executor));
    RCCHECK(rclc_lifecycle_init_get_available_states_server(&context, &executor));
    RCCHECK(rclc_lifecycle_init_change_state_server(&context, &executor));

    RCCHECK(rclc_lifecycle_register_on_configure(&lifecycle_node, &my_on_configure));
    RCCHECK(rclc_lifecycle_register_on_activate(&lifecycle_node, &my_on_activate));
    RCCHECK(rclc_lifecycle_register_on_deactivate(&lifecycle_node, &my_on_deactivate));
    RCCHECK(rclc_lifecycle_register_on_cleanup(&lifecycle_node, &my_on_cleanup));
    /* 6 = TRANSITION_INACTIVE_SHUTDOWN */
    RCCHECK(rclc_lifecycle_register_callback(&lifecycle_node, 6u, &my_on_shutdown));

    /* 1 = TRANSITION_CONFIGURE, 3 = TRANSITION_ACTIVATE */
    RCCHECK(rclc_lifecycle_execute_callback(&lifecycle_node, 1u));
    RCCHECK(rclc_lifecycle_change_state(&lifecycle_node, 1u, true));
    RCCHECK(rclc_lifecycle_change_state(&lifecycle_node, 3u, true));

    /* The fields upstream's struct has, with upstream's types. */
    rcl_node_t* node = lifecycle_node.node;
    rcl_lifecycle_state_machine_t* sm = lifecycle_node.state_machine;
    bool publishes = lifecycle_node.publish_transitions;
    bool has_configure = lifecycle_node.callbacks.goal_states[1];
    int (*configure)(void) = lifecycle_node.callbacks.fun_ptrs[1];
    (void)node;
    (void)sm;
    (void)publishes;
    (void)has_configure;
    (void)configure;

    RCCHECK(rclc_executor_spin_some(&executor, RCL_MS_TO_NS(100)));

    rcl_ret_t rc = rclc_lifecycle_node_fini(&lifecycle_node, &allocator);
    rc += rcl_node_fini(&my_node);
    rc += rclc_executor_fini(&executor);
    rc += rclc_support_fini(&support);
    return rc == RCL_RET_OK ? 0 : 1;
}

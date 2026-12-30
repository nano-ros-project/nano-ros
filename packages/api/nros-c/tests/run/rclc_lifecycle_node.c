/* rclc's lifecycle API on a node bound to an executor: what a C component
 * does from its configure function.
 *
 * - A node that is not initialized, and a node without its communication
 *   interface, are refused, each with its own code.
 * - The first configure is refused by its callback: the node stays
 *   unconfigured, `rclc_lifecycle_change_state` still answers RCL_RET_OK as
 *   upstream's does, and the retry configures it.
 * - activate and deactivate run their callbacks; the shutdown callback is
 *   the one registered under the shutdown transition taken from the state
 *   the node is in (6 from inactive), not the other two.
 * - A second lifecycle node on the same executor has its own machine: none
 *   of the first node's transitions move it, and its callbacks are its own.
 * - An invalid transition is RCL_RET_ERROR; `rclc_lifecycle_execute_callback`
 *   runs a callback without moving the node; after `rclc_lifecycle_node_fini`
 *   the machine runs no callback of the node's.
 *
 * - A callback calls back into its executor: `on_activate` publishes on the
 *   node's own publisher and reads the node's state. The callback runs with
 *   no borrow of the executor or the machine live, so this is sound, and the
 *   lane builds this archive with the RELEASE profile, where an aliasing
 *   mistake shows up as a lost store. The publish goes out, because a node's
 *   publishers are active by the time `on_activate` runs; one from
 *   `on_configure`, while the node is not active, does not.
 *
 * - A node from `rclc_node_init_default`, which no executor has bound (GitHub
 *   #8151): making it a lifecycle node succeeds and binds nothing; a
 *   transition before it meets its executor is RCL_RET_NOT_INIT; the first
 *   `rclc_lifecycle_init_*_server` binds it to that executor, a later one on
 *   the same executor finds it, and one naming another executor is refused.
 *   A publisher made before the bind is not gated (it is warned about, and
 *   sends while the node is unconfigured); one made after is.
 *
 * The state is read through the deprecated per-node getter, which is also
 * what proves that getter still works.
 *
 * Stub backend, switched to accept entities so the lifecycle services can
 * be created: no router and no network.
 */

#include <rclc/rclc.h>
#include <rclc/detail/rcl_compat.h>
#include <rclc_lifecycle/rclc_lifecycle.h>

#include <std_msgs/msg/string.h>
#include <stdio.h>
#include <string.h>

#include "stub_rmw_backend.h"

static int g_failures;

#define CHECK(cond, ...)                                                                           \
    do {                                                                                           \
        if (!(cond)) {                                                                             \
            g_failures++;                                                                          \
            printf("FAIL %s:%d: ", __FILE__, __LINE__);                                            \
            printf(__VA_ARGS__);                                                                   \
            printf("\n");                                                                          \
        }                                                                                          \
    } while (0)

void nros_app_register_backends(void);
void nros_app_register_backends(void) {
    (void)nros_stub_rmw_register();
}

#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wdeprecated-declarations"
static uint8_t state_of(const rcl_node_t* node) {
    return rclc_node_lifecycle_get_current_state(node);
}
#pragma GCC diagnostic pop

/* File-scope state, as a stock rclc callback reaches its data. */
static int configures, activates, deactivates, cleanups;
static rcl_node_t* g_a;
static rcl_publisher_t g_pub;
static std_msgs__msg__String g_msg;
static std_msgs__msg__String__Storage g_storage;
static uint32_t g_published_in_configure, g_published_in_activate;
static uint8_t g_state_in_activate;

/* A publish from inside a callback: through the executor the transition
 * is running on. Returns how many messages reached the backend. */
static uint32_t publish_once(void) {
    uint32_t before = nros_stub_rmw_publish_count();
    g_msg.data.size = (size_t)snprintf(g_msg.data.data, g_msg.data.capacity, "lifecycle");
    (void)rcl_publish(&g_pub, &g_msg, NULL);
    return nros_stub_rmw_publish_count() - before;
}
static int shutdowns[8];
static int b_configures;

static int on_configure(void) {
    configures++;
    g_published_in_configure += publish_once();
    return configures == 1 ? RCL_RET_ERROR : RCL_RET_OK;
}
static int on_activate(void) {
    activates++;
    g_published_in_activate += publish_once();
    g_state_in_activate = state_of(g_a);
    return RCL_RET_OK;
}
static int on_deactivate(void) {
    deactivates++;
    return RCL_RET_OK;
}
static int on_cleanup(void) {
    cleanups++;
    return RCL_RET_OK;
}
static int on_shutdown_5(void) {
    shutdowns[5]++;
    return RCL_RET_OK;
}
static int on_shutdown_6(void) {
    shutdowns[6]++;
    return RCL_RET_OK;
}
static int on_shutdown_7(void) {
    shutdowns[7]++;
    return RCL_RET_OK;
}
static int b_on_configure(void) {
    b_configures++;
    return RCL_RET_OK;
}

int main(void) {
    struct rclc_support_t support;
    rclc_executor_t executor = rclc_executor_get_zero_initialized_executor();
    rcl_node_t a, b, unbound;
    rcl_allocator_t allocator = rcl_get_default_allocator();
    rcl_lifecycle_state_machine_t sm_a = rcl_lifecycle_get_zero_initialized_state_machine();
    rcl_lifecycle_state_machine_t sm_b = rcl_lifecycle_get_zero_initialized_state_machine();
    static rclc_lifecycle_node_t ln_a, ln_b, ln_x;

    memset(&support, 0, sizeof(support));
    memset(&a, 0, sizeof(a));
    memset(&b, 0, sizeof(b));
    memset(&unbound, 0, sizeof(unbound));

    nros_stub_rmw_set_accept_entities(true);
    CHECK(rclc_support_init_rmw(&support, NULL, 0, "rclc_lifecycle_node", NROS_STUB_RMW_NAME) ==
              RCL_RET_OK,
          "support init");
    CHECK(rclc_executor_init(&executor, &support.context, 8, NULL) == RCL_RET_OK, "executor init");
    CHECK(rclc_executor_node_init(&executor, &a, "node_a", NULL) == RCL_RET_OK, "node a init");
    CHECK(rclc_executor_node_init(&executor, &b, "node_b", NULL) == RCL_RET_OK, "node b init");
    g_a = &a;
    CHECK(rclc_publisher_init_default(&g_pub, &a, ROSIDL_GET_MSG_TYPE_SUPPORT(std_msgs, msg, String),
                                      "chatter") == RCL_RET_OK,
          "publisher on a");
    std_msgs__msg__String__init_in(&g_msg, &g_storage);
    if (g_failures != 0) {
        printf("rclc_lifecycle_node: %d setup failure(s)\n", g_failures);
        return 1;
    }

    /* Refusals. */
    CHECK(rclc_make_node_a_lifecycle_node(&ln_x, &unbound, &sm_a, &allocator, true) ==
              RCL_RET_NOT_INIT,
          "a node that is not initialized was accepted");
    CHECK(rclc_make_node_a_lifecycle_node(&ln_x, &a, &sm_a, &allocator, false) ==
              RCL_RET_UNSUPPORTED,
          "a lifecycle node without its services was accepted");
    CHECK(rclc_make_node_a_lifecycle_node(NULL, &a, &sm_a, &allocator, true) ==
              RCL_RET_INVALID_ARGUMENT,
          "a NULL lifecycle node was accepted");

    /* Two lifecycle nodes on one executor. */
    CHECK(rclc_make_node_a_lifecycle_node(&ln_a, &a, &sm_a, &allocator, true) == RCL_RET_OK,
          "make a");
    CHECK(rclc_make_node_a_lifecycle_node(&ln_b, &b, &sm_b, &allocator, true) == RCL_RET_OK,
          "make b");
    CHECK(ln_a.node == &a && ln_a.state_machine == &sm_a && ln_a.publish_transitions,
          "the lifecycle node does not record what it was made from");

    rclc_lifecycle_service_context_t ctx_a = {.lifecycle_node = &ln_a};
    CHECK(rclc_lifecycle_init_get_state_server(&ctx_a, &executor) == RCL_RET_OK, "get_state");
    CHECK(rclc_lifecycle_init_get_available_states_server(&ctx_a, &executor) == RCL_RET_OK,
          "get_available_states");
    CHECK(rclc_lifecycle_init_change_state_server(&ctx_a, &executor) == RCL_RET_OK, "change_state");
    CHECK(rclc_lifecycle_init_get_state_server(NULL, &executor) == RCL_RET_INVALID_ARGUMENT,
          "a NULL service context was accepted");

    CHECK(rclc_lifecycle_register_on_configure(&ln_a, on_configure) == RCL_RET_OK, "reg cfg");
    CHECK(rclc_lifecycle_register_on_activate(&ln_a, on_activate) == RCL_RET_OK, "reg act");
    CHECK(rclc_lifecycle_register_on_deactivate(&ln_a, on_deactivate) == RCL_RET_OK, "reg deact");
    CHECK(rclc_lifecycle_register_on_cleanup(&ln_a, on_cleanup) == RCL_RET_OK, "reg cleanup");
    CHECK(rclc_lifecycle_register_callback(&ln_a, 5u, on_shutdown_5) == RCL_RET_OK, "reg 5");
    CHECK(rclc_lifecycle_register_callback(&ln_a, 6u, on_shutdown_6) == RCL_RET_OK, "reg 6");
    CHECK(rclc_lifecycle_register_callback(&ln_a, 7u, on_shutdown_7) == RCL_RET_OK, "reg 7");
    CHECK(rclc_lifecycle_register_callback(&ln_a, RCLC_LIFECYCLE_MAX_NUMBER_OF_STATES,
                                           on_cleanup) == RCL_RET_INVALID_ARGUMENT,
          "a key past the map was accepted");
    CHECK(rclc_lifecycle_register_callback(&ln_a, 1u, NULL) == RCL_RET_INVALID_ARGUMENT,
          "a NULL callback was accepted");
    CHECK(rclc_lifecycle_register_on_configure(&ln_b, b_on_configure) == RCL_RET_OK, "reg b");

    CHECK(state_of(&a) == RCLC_LIFECYCLE_STATE_UNCONFIGURED, "a starts unconfigured");

    /* A refused configure: still RCL_RET_OK, and the node stays put. */
    CHECK(rclc_lifecycle_change_state(&ln_a, RCLC_LIFECYCLE_TRANSITION_CONFIGURE, true) ==
              RCL_RET_OK,
          "a refused configure did not answer RCL_RET_OK");
    CHECK(configures == 1, "on_configure ran %d times, not once", configures);
    CHECK(state_of(&a) == RCLC_LIFECYCLE_STATE_UNCONFIGURED,
          "a refused configure moved the node to %u", state_of(&a));

    /* The retry configures it. */
    CHECK(rclc_lifecycle_change_state(&ln_a, RCLC_LIFECYCLE_TRANSITION_CONFIGURE, true) ==
              RCL_RET_OK,
          "retry configure");
    CHECK(configures == 2, "on_configure ran %d times, not twice", configures);
    CHECK(state_of(&a) == RCLC_LIFECYCLE_STATE_INACTIVE, "a is %u, not inactive", state_of(&a));

    /* The other node moved with none of it. */
    CHECK(state_of(&b) == RCLC_LIFECYCLE_STATE_UNCONFIGURED, "b moved with a");
    CHECK(b_configures == 0, "b's callback ran for a's transition");

    CHECK(rclc_lifecycle_change_state(&ln_a, RCLC_LIFECYCLE_TRANSITION_ACTIVATE, true) ==
              RCL_RET_OK,
          "activate");
    CHECK(activates == 1 && state_of(&a) == RCLC_LIFECYCLE_STATE_ACTIVE, "a is not active");
    CHECK(g_published_in_activate == 1,
          "a publish from on_activate reached the backend %u times, not once",
          g_published_in_activate);
    CHECK(g_published_in_configure == 0,
          "a publish from on_configure, before the node was active, went out %u times",
          g_published_in_configure);
    CHECK(g_state_in_activate == RCLC_LIFECYCLE_STATE_INACTIVE,
          "on_activate read the node's state as %u, not the state it leaves (inactive)",
          g_state_in_activate);
    CHECK(rclc_lifecycle_change_state(&ln_a, RCLC_LIFECYCLE_TRANSITION_DEACTIVATE, true) ==
              RCL_RET_OK,
          "deactivate");
    CHECK(deactivates == 1 && state_of(&a) == RCLC_LIFECYCLE_STATE_INACTIVE, "a is not inactive");

    /* An invalid transition. */
    CHECK(rclc_lifecycle_change_state(&ln_a, RCLC_LIFECYCLE_TRANSITION_DEACTIVATE, true) ==
              RCL_RET_ERROR,
          "deactivate from inactive was not refused");
    CHECK(rclc_lifecycle_change_state(&ln_a, 200u, true) == RCL_RET_ERROR,
          "an unknown transition id was not refused");

    /* execute_callback runs the callback and moves nothing. */
    CHECK(rclc_lifecycle_execute_callback(&ln_a, RCLC_LIFECYCLE_TRANSITION_CLEANUP) == RCL_RET_OK,
          "execute_callback");
    CHECK(cleanups == 1 && state_of(&a) == RCLC_LIFECYCLE_STATE_INACTIVE,
          "execute_callback moved the node or ran nothing");
    CHECK(rclc_lifecycle_execute_callback(&ln_a, 42u) == RCL_RET_OK,
          "an id with no callback is not RCL_RET_OK");

    /* b goes its own way. */
    CHECK(rclc_lifecycle_change_state(&ln_b, RCLC_LIFECYCLE_TRANSITION_CONFIGURE, true) ==
              RCL_RET_OK,
          "b configure");
    CHECK(b_configures == 1 && configures == 2, "b's configure ran a's callback");
    CHECK(state_of(&b) == RCLC_LIFECYCLE_STATE_INACTIVE, "b is not inactive");

    /* Shutdown from inactive runs the callback registered under 6 alone. */
    CHECK(rclc_lifecycle_change_state(&ln_a, RCLC_LIFECYCLE_TRANSITION_SHUTDOWN_INACTIVE, true) ==
              RCL_RET_OK,
          "shutdown");
    CHECK(shutdowns[6] == 1 && shutdowns[5] == 0 && shutdowns[7] == 0,
          "shutdown from inactive ran 5:%d 6:%d 7:%d", shutdowns[5], shutdowns[6], shutdowns[7]);
    CHECK(state_of(&a) == RCLC_LIFECYCLE_STATE_FINALIZED, "a is %u, not finalized", state_of(&a));

    /* After fini, b's machine runs none of b's callbacks. */
    CHECK(rclc_lifecycle_node_fini(&ln_b, &allocator) == RCL_RET_OK, "fini b");
    CHECK(rclc_lifecycle_change_state(&ln_b, RCLC_LIFECYCLE_TRANSITION_CLEANUP, true) == RCL_RET_OK,
          "cleanup after fini");
    CHECK(rclc_lifecycle_change_state(&ln_b, RCLC_LIFECYCLE_TRANSITION_CONFIGURE, true) ==
              RCL_RET_OK,
          "configure after fini");
    CHECK(b_configures == 1, "a callback ran after fini");

    /* GitHub #8151 -- a node from rclc_node_init_default, made a lifecycle
     * node before any executor bound it: the first init_*_server binds it. */
    {
        rcl_node_t lg;
        memset(&lg, 0, sizeof(lg));
        rcl_lifecycle_state_machine_t sm_lg = rcl_lifecycle_get_zero_initialized_state_machine();
        static rclc_lifecycle_node_t ln_lg;
        static rcl_publisher_t pre, post;
        CHECK(rclc_node_init_default(&lg, "legacy_lc", "", &support) == RCL_RET_OK, "legacy node");
        CHECK(rclc_make_node_a_lifecycle_node(&ln_lg, &lg, &sm_lg, &allocator, true) == RCL_RET_OK,
              "a node no executor bound yet was refused");
        CHECK(lg.executor == NULL, "making it a lifecycle node bound it already");
        CHECK(rclc_lifecycle_change_state(&ln_lg, RCLC_LIFECYCLE_TRANSITION_CONFIGURE, true) ==
                  RCL_RET_NOT_INIT,
              "a transition before the node met its executor was not refused NOT_INIT");

        /* A publisher made before the bind: warned, and never gated. */
        CHECK(rclc_publisher_init_default(&pre, &lg,
                                          ROSIDL_GET_MSG_TYPE_SUPPORT(std_msgs, msg, String),
                                          "pre_bind") == RCL_RET_OK,
              "publisher before the bind");

        rclc_executor_t other = rclc_executor_get_zero_initialized_executor();
        CHECK(rclc_executor_init(&other, &support.context, 4, NULL) == RCL_RET_OK, "2nd executor");
        rclc_lifecycle_service_context_t ctx_lg = {.lifecycle_node = &ln_lg};
        CHECK(rclc_lifecycle_init_get_state_server(&ctx_lg, &executor) == RCL_RET_OK,
              "the first server call did not bind the node");
        CHECK(lg.executor == &executor, "the node is not bound to the server call's executor");
        CHECK(rclc_lifecycle_init_change_state_server(&ctx_lg, &executor) == RCL_RET_OK,
              "a second server call on the same executor");
        CHECK(rclc_lifecycle_init_get_available_states_server(&ctx_lg, &other) ==
                  RCL_RET_INVALID_ARGUMENT,
              "a server call naming another executor was accepted");
        CHECK(state_of(&lg) == RCLC_LIFECYCLE_STATE_UNCONFIGURED, "the bound node is not unconfigured");

        CHECK(rclc_publisher_init_default(&post, &lg,
                                          ROSIDL_GET_MSG_TYPE_SUPPORT(std_msgs, msg, String),
                                          "post_bind") == RCL_RET_OK,
              "publisher after the bind");
        g_msg.data.size = (size_t)snprintf(g_msg.data.data, g_msg.data.capacity, "x");
        uint32_t before = nros_stub_rmw_publish_count();
        (void)rcl_publish(&pre, &g_msg, NULL);
        CHECK(nros_stub_rmw_publish_count() - before == 1,
              "the publisher made before the bind did not send while unconfigured");
        before = nros_stub_rmw_publish_count();
        (void)rcl_publish(&post, &g_msg, NULL);
        CHECK(nros_stub_rmw_publish_count() == before,
              "the publisher made after the bind sent while the node is unconfigured");

        CHECK(rclc_lifecycle_change_state(&ln_lg, RCLC_LIFECYCLE_TRANSITION_CONFIGURE, true) ==
                  RCL_RET_OK,
              "configure after the bind");
        CHECK(state_of(&lg) == RCLC_LIFECYCLE_STATE_INACTIVE, "the bound node did not configure");
        CHECK(rclc_lifecycle_change_state(&ln_lg, RCLC_LIFECYCLE_TRANSITION_ACTIVATE, true) ==
                  RCL_RET_OK,
              "activate after the bind");
        before = nros_stub_rmw_publish_count();
        (void)rcl_publish(&post, &g_msg, NULL);
        CHECK(nros_stub_rmw_publish_count() - before == 1,
              "the publisher made after the bind did not send once the node is active");
    }

    if (g_failures != 0) {
        printf("rclc_lifecycle_node: %d failure(s)\n", g_failures);
        return 1;
    }
    printf("rclc_lifecycle_node: OK\n");
    return 0;
}

/* GitHub #8151 -- rclc's own lifecycle example, run UNCHANGED.
 *
 * Everything between the two "upstream" markers below is
 * rclc_examples/src/example_lifecycle_node.c from ros2/rclc, branch humble,
 * as written (Apache-2.0; its notice is kept with it). Its node comes from
 * `rclc_node_init_default` and is made a lifecycle node BEFORE any executor
 * exists; the executor meets it at the three `rclc_lifecycle_init_*_server`
 * calls. That order is what this file pins.
 *
 * Four things are not upstream's, and none of them edits its text:
 * - its `main` is renamed by a macro, and this file's `main` calls it, with
 *   the stack dirtied first, because upstream declares `rcl_node_t my_node;`
 *   and `rclc_executor_t executor;` without initializers;
 * - `rclc_executor_spin` is a macro for `drive`, which drives the node through
 *   its services over the stub backend and returns, instead of spinning
 *   forever;
 * - `rclc_lifecycle_init_get_state_server` is a macro that records the
 *   service context and then calls the real function, so `drive` can reach
 *   the node;
 * - upstream's six lifecycle_msgs includes resolve to empty stand-ins
 *   (`upstream-lifecycle-msgs/`): the example uses none of their declarations,
 *   and in an image they are the application's generated package.
 *
 * Run twice by the lane. With `$NROS_NODE_NAMESPACE` set, the node's
 * namespace is replaced both when it is made (on the support path) and when
 * the first server call binds it to the executor, and the services must be
 * served under that one namespace; with `--no-env`, under upstream's own.
 * The callbacks are upstream's, which only print: the lane checks their four
 * lines in this program's output.
 */

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <rcl/error_handling.h>
#include <rcutils/logging_macros.h>
#include <rclc/executor.h>
#include <rclc/rclc.h>
#include "rclc_lifecycle/rclc_lifecycle.h"

#include "stub_rmw_backend.h"

static int g_failures;
static int g_drove;
static rclc_lifecycle_service_context_t* g_ctx;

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
    nros_stub_rmw_set_accept_entities(true);
    (void)nros_stub_rmw_register();
}

static rcl_ret_t drive(rclc_executor_t* executor);

#define main upstream_main
#define rclc_executor_spin(executor) drive(executor)
#define rclc_lifecycle_init_get_state_server(context, executor)                                    \
    (g_ctx = (context), rclc_lifecycle_init_get_state_server((context), (executor)))

/* ---- upstream: rclc_examples/src/example_lifecycle_node.c (humble) ---- */
// Copyright (c) 2020 - for information on the respective copyright owner
// see the NOTICE file and/or the repository https://github.com/ros2/rclc.
// Copyright 2014 Open Source Robotics Foundation, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#include <stdio.h>

#include <rcl/error_handling.h>
#include <rcutils/logging_macros.h>

#include <lifecycle_msgs/msg/transition_description.h>
#include <lifecycle_msgs/msg/transition_event.h>
#include <lifecycle_msgs/srv/change_state.h>
#include <lifecycle_msgs/srv/get_state.h>
#include <lifecycle_msgs/srv/get_available_states.h>
#include <lifecycle_msgs/srv/get_available_transitions.h>

#include <rclc/executor.h>

#include "rclc_lifecycle/rclc_lifecycle.h"

#define RCCHECK(fn) {rcl_ret_t temp_rc = fn; if ((temp_rc != RCL_RET_OK)) {printf( \
        "Failed status on line %d: %d. Aborting.\n", __LINE__, (int)temp_rc); return 1;}}
#define RCSOFTCHECK(fn) {rcl_ret_t temp_rc = fn; if ((temp_rc != RCL_RET_OK)) {printf( \
        "Failed status on line %d: %d. Continuing.\n", __LINE__, (int)temp_rc);}}

rcl_ret_t my_on_configure()
{
  printf("  >>> lifecycle_node: on_configure() callback called.\n");
  return RCL_RET_OK;
}

rcl_ret_t my_on_activate()
{
  printf("  >>> lifecycle_node: on_activate() callback called.\n");
  return RCL_RET_OK;
}

rcl_ret_t my_on_deactivate()
{
  printf("  >>> lifecycle_node: on_deactivate() callback called.\n");
  return RCL_RET_OK;
}

rcl_ret_t my_on_cleanup()
{
  printf("  >>> lifecycle_node: on_cleanup() callback called.\n");
  return RCL_RET_OK;
}

int main(int argc, const char * argv[])
{
  rcl_allocator_t allocator = rcl_get_default_allocator();
  rclc_support_t support;
  rcl_ret_t rc;

  // create init_options
  rc = rclc_support_init(&support, argc, argv, &allocator);
  if (rc != RCL_RET_OK) {
    printf("Error rclc_support_init.\n");
    return -1;
  }

  // create rcl_node
  rcl_node_t my_node;
  rc = rclc_node_init_default(&my_node, "lifecycle_node", "rclc", &support);
  if (rc != RCL_RET_OK) {
    printf("Error in rclc_node_init_default\n");
    return -1;
  }

  // make it a lifecycle node
  printf("creating lifecycle node...\n");
  rcl_lifecycle_state_machine_t state_machine_ = rcl_lifecycle_get_zero_initialized_state_machine();
  rclc_lifecycle_node_t lifecycle_node;
  rc = rclc_make_node_a_lifecycle_node(
    &lifecycle_node,
    &my_node,
    &state_machine_,
    &allocator,
    true);
  if (rc != RCL_RET_OK) {
    printf("Error in creating lifecycle node.\n");
    return -1;
  }

  // Executor
  // Note:
  // If you need more than the default number of publisher/subscribers, etc., you
  // need to configure the micro-ROS middleware also!
  // See documentation in the executor.h at the function rclc_executor_init()
  // for more details.
  rclc_executor_t executor;
  RCCHECK(rclc_executor_init(
    &executor,
    &support.context,
    4,  // 1 for the node + 1 for each lifecycle service
    &allocator));

  unsigned int rcl_wait_timeout = 1000;  // in ms
  RCCHECK(rclc_executor_set_timeout(&executor, RCL_MS_TO_NS(rcl_wait_timeout)));

  // Register lifecycle services
  printf("registering lifecycle services...\n");
  rclc_lifecycle_service_context_t context;
  context.lifecycle_node = &lifecycle_node;
  RCCHECK(rclc_lifecycle_init_get_state_server(&context, &executor));
  RCCHECK(rclc_lifecycle_init_get_available_states_server(&context, &executor));
  RCCHECK(rclc_lifecycle_init_change_state_server(&context, &executor));

  // Register lifecycle service callbacks
  printf("registering callbacks...\n");
  rclc_lifecycle_register_on_configure(&lifecycle_node, &my_on_configure);
  rclc_lifecycle_register_on_activate(&lifecycle_node, &my_on_activate);
  rclc_lifecycle_register_on_deactivate(&lifecycle_node, &my_on_deactivate);
  rclc_lifecycle_register_on_cleanup(&lifecycle_node, &my_on_cleanup);

  // Run
  RCSOFTCHECK(rclc_executor_spin(&executor));

  // Cleanup
  printf("cleaning up...\n");
  rc = rclc_lifecycle_node_fini(&lifecycle_node, &allocator);
  rc += rcl_node_fini(&my_node);
  rc += rclc_executor_fini(&executor);
  rc += rclc_support_fini(&support);

  if (rc != RCL_RET_OK) {
    printf("Error while cleaning up!\n");
    return -1;
  }
  return 0;
}
/* ---- end of upstream ---------------------------------------------------- */

#undef main
#undef rclc_executor_spin
#undef rclc_lifecycle_init_get_state_server

/* The namespace the node must end up in: the environment's when this run
 * sets `$NROS_NODE_NAMESPACE`, else upstream's own ("rclc"). */
static const char* g_ns = "/envns";
static char g_suffix[96];

static const char* suffix(const char* service) {
    snprintf(g_suffix, sizeof(g_suffix), "%s/lifecycle_node/%s", g_ns, service);
    return g_suffix;
}

/* Answer the newest response the server named by `suffix` sent for `seq`,
 * spinning until it arrives; its bytes after the encapsulation header. */
static const uint8_t* respond(rclc_executor_t* executor, const char* suffix, int64_t seq,
                              const uint8_t* req, size_t req_len, size_t* body_len) {
    if (!nros_stub_rmw_stage_request(suffix, seq, req, req_len)) {
        return NULL;
    }
    for (int i = 0; i < 200; i++) {
        (void)rclc_executor_spin_some(executor, 1000000ULL);
        int64_t got_seq = -1;
        size_t len = 0;
        const uint8_t* got = nros_stub_rmw_last_response(suffix, &got_seq, &len);
        if (got != NULL && got_seq == seq && len >= 4) {
            *body_len = len - 4;
            return got + 4;
        }
    }
    return NULL;
}

/* `~/get_state`: the state id, or -1. */
static int get_state(rclc_executor_t* executor, int64_t seq) {
    static const uint8_t REQ[4] = {0x00, 0x01, 0x00, 0x00};
    size_t len = 0;
    const uint8_t* body =
        respond(executor, suffix("get_state"), seq, REQ, sizeof(REQ), &len);
    return body != NULL && len >= 1 ? body[0] : -1;
}

/* `~/change_state` with transition `id`: 1 on success, 0 on refusal, -1 if
 * no answer came. */
static int change_state(rclc_executor_t* executor, int64_t seq, uint8_t id) {
    /* Transition { uint8 id; string label = "" }. */
    const uint8_t req[13] = {0x00, 0x01, 0x00, 0x00, id, 0, 0, 0, 1, 0, 0, 0, 0};
    size_t len = 0;
    const uint8_t* body =
        respond(executor, suffix("change_state"), seq, req, sizeof(req), &len);
    return body != NULL && len >= 1 ? body[0] != 0 : -1;
}

static rcl_ret_t drive(rclc_executor_t* executor) {
    g_drove = 1;
    CHECK(g_ctx != NULL && g_ctx->lifecycle_node != NULL, "the service context was not recorded");
    if (g_failures != 0) {
        return RCL_RET_ERROR;
    }
    rcl_node_t* node = g_ctx->lifecycle_node->node;
    CHECK(node->executor == executor, "the first server call did not bind the node");
    /* GitHub #8161: the getter answers a relative namespace as written
     * ("rclc") where rcl answers "/rclc", on every node road; compared without
     * the leading slash until that is fixed. */
    const char* ns = rcl_node_get_namespace(node);
    CHECK(strcmp(ns + (ns[0] == '/'), g_ns + 1) == 0, "the node's namespace is `%s`, not `%s`", ns,
          g_ns);
    CHECK(strcmp(rcl_node_get_name(node), "lifecycle_node") == 0, "the node was renamed: `%s`",
          rcl_node_get_name(node));

    /* One record for the node, however many server calls named it: it is the
     * executor's first node, so it holds slot 0, and the next node takes 1. */
    CHECK(node->node_id == 0, "the bound node holds slot %u, not 0: records were made before it",
          (unsigned)node->node_id);
    rcl_node_t other;
    memset(&other, 0, sizeof(other));
    CHECK(rclc_executor_node_init(executor, &other, "other", NULL) == RCL_RET_OK,
          "a second node on the executor");
    CHECK(other.node_id == node->node_id + 1,
          "the bound node holds %u record(s) before the next node, not 1",
          (unsigned)(other.node_id - node->node_id));

    CHECK(get_state(executor, 1) == 1, "the node does not start unconfigured");
    CHECK(change_state(executor, 2, 1) == 1, "configure over ~/change_state");
    CHECK(get_state(executor, 3) == 2, "configure did not reach inactive");
    CHECK(change_state(executor, 4, 3) == 1, "activate over ~/change_state");
    CHECK(get_state(executor, 5) == 3, "activate did not reach active");
    CHECK(change_state(executor, 6, 4) == 1, "deactivate over ~/change_state");
    CHECK(change_state(executor, 7, 2) == 1, "cleanup over ~/change_state");
    CHECK(get_state(executor, 8) == 1, "cleanup did not return to unconfigured");
    CHECK(change_state(executor, 9, 4) == 0, "deactivate from unconfigured was accepted");

    (void)rcl_node_fini(&other);
    return RCL_RET_OK;
}

/* Fill a stretch of stack with non-zero bytes, so upstream's uninitialized
 * locals are garbage rather than a lucky zero. */
static void __attribute__((noinline)) dirty_stack(void) {
    volatile uint8_t junk[64 * 1024];
    for (size_t i = 0; i < sizeof(junk); i++) {
        junk[i] = (uint8_t)(0xA5 ^ i);
    }
}

/* `--no-env`: leave `$NROS_NODE_NAMESPACE` unset, so the node keeps
 * upstream's namespace through the bind. */
int main(int argc, char** argv_in) {
    setenv("NROS_RMW", NROS_STUB_RMW_NAME, 1);
    if (argc > 1 && strcmp(argv_in[1], "--no-env") == 0) {
        unsetenv("NROS_NODE_NAMESPACE");
        g_ns = "/rclc";
    } else {
        setenv("NROS_NODE_NAMESPACE", g_ns, 1);
    }
    const char* argv[] = {"rclc_lifecycle_upstream_order", NULL};
    dirty_stack();
    int rc = upstream_main(1, argv);
    CHECK(rc == 0, "upstream's main returned %d", rc);
    CHECK(g_drove, "upstream's main never reached rclc_executor_spin");
    if (g_failures != 0) {
        printf("rclc_lifecycle_upstream_order: %d failure(s)\n", g_failures);
        return 1;
    }
    printf("rclc_lifecycle_upstream_order: OK\n");
    return 0;
}

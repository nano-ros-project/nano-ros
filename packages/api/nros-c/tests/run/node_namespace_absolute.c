/* GitHub #8161 -- a node's namespace is stored in rcl's form on both C node
 * roads: what `rcl_node_get_namespace` answers and what the node carries into
 * the backend (the namespace its graph announcement names).
 *
 * rcl makes a namespace absolute at `rcl_node_init`: `rclc` is `/rclc`, and
 * `""` is `/`. Ours stored `rclc` as written, so `ros2 node list` showed a
 * namespace with no leading slash (zenoh mangles `/rclc` to `%rclc`, and
 * `rclc` to `rclc`), and the getter disagreed with rcl.
 *
 * For each road (`rclc_node_init_default`, and `rclc_executor_node_init` with a
 * namespace in its options): a relative namespace and the empty one; the getter, and the namespace the stub backend was handed with
 * the node's first publisher.
 */

#include "stub_rmw_backend.h"

#include <rclc/rclc.h>

#include <stdio.h>
#include <string.h>

void nros_app_register_backends(void);
void nros_app_register_backends(void) {
    (void)nros_stub_rmw_register();
}

static int s_failures = 0;

#define CHECK_STR(actual, expected, msg)                                                           \
    do {                                                                                           \
        const char* _a = (actual);                                                                 \
        if (_a == NULL || strcmp(_a, (expected)) != 0) {                                           \
            fprintf(stderr, "FAIL: %s -- got '%s', expected '%s' (%s:%d)\n", (msg),                \
                    _a == NULL ? "(null)" : _a, (expected), __FILE__, __LINE__);                   \
            s_failures++;                                                                          \
        }                                                                                          \
    } while (0)

#define CHECK_OK(expr, msg)                                                                        \
    do {                                                                                           \
        rcl_ret_t _r = (expr);                                                                     \
        if (_r != RCL_RET_OK) {                                                                    \
            fprintf(stderr, "FAIL: %s -- got %d (%s:%d)\n", (msg), (int)_r, __FILE__, __LINE__);   \
            s_failures++;                                                                          \
        }                                                                                          \
    } while (0)

static const rclc_message_type_t MSG_TYPE = {
    .type_name = "std_msgs::msg::dds_::Int32_",
    .type_hash = "RIHS01_0000000000000000000000000000000000000000000000000000000000000000",
    .serialized_size_max = 8,
};

/* The namespace the node announces: what the backend is handed with the
 * node's first publisher. */
static const char* announced(rcl_node_t* node, const char* topic) {
    static rcl_publisher_t pubs[8];
    static int next;
    nros_stub_rmw_clear_last_entity_name();
    if (rclc_publisher_init_default(&pubs[next++ % 8], node, &MSG_TYPE, topic) != RCL_RET_OK) {
        return NULL;
    }
    return nros_stub_rmw_last_entity_node_namespace();
}

static const struct {
    const char* stated;
    const char* stored;
} CASES[] = {
    {"rclc", "/rclc"},
    {"", "/"},
};
/* Two cases per road, four nodes: the stub image's RMW node table holds four.
 * An absolute namespace is unchanged, and a nested relative one gains one
 * slash; both are `nros_rmw::absolute_namespace`'s own unit test. */

int main(void) {
    rclc_support_t support;
    memset(&support, 0, sizeof(support));
    nros_stub_rmw_set_accept_entities(true);
    CHECK_OK(rclc_support_init_rmw(&support, NULL, 0, "node_namespace_absolute",
                                   NROS_STUB_RMW_NAME),
             "support init");
    rclc_executor_t executor = rclc_executor_get_zero_initialized_executor();
    CHECK_OK(rclc_executor_init(&executor, &support.context, 8, NULL), "executor init");
    if (s_failures != 0) return 1;

    char name[32];
    for (size_t i = 0; i < sizeof(CASES) / sizeof(CASES[0]); i++) {
        /* rclc_node_init_default: the legacy support road. */
        rcl_node_t legacy;
        memset(&legacy, 0, sizeof(legacy));
        snprintf(name, sizeof(name), "legacy_%zu", i);
        CHECK_OK(rclc_node_init_default(&legacy, name, CASES[i].stated, &support), "legacy node");
        CHECK_STR(rcl_node_get_namespace(&legacy), CASES[i].stored, "legacy getter");
        CHECK_STR(announced(&legacy, "legacy_out"), CASES[i].stored, "legacy announcement");

        /* rclc_executor_node_init: the executor road. */
        rcl_node_t bound;
        memset(&bound, 0, sizeof(bound));
        rcl_node_options_t opts = rcl_node_get_default_options();
        size_t n = strlen(CASES[i].stated);
        memcpy(opts.namespace_, CASES[i].stated, n);
        opts.namespace_len = n;
        snprintf(name, sizeof(name), "bound_%zu", i);
        CHECK_OK(rclc_executor_node_init(&executor, &bound, name, &opts), "bound node");
        CHECK_STR(rcl_node_get_namespace(&bound), CASES[i].stored, "bound getter");
        CHECK_STR(announced(&bound, "bound_out"), CASES[i].stored, "bound announcement");
    }

    if (s_failures != 0) {
        fprintf(stderr, "node_namespace_absolute: %d failure(s)\n", s_failures);
        return 1;
    }
    printf("node_namespace_absolute: OK\n");
    return 0;
}

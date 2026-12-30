// GitHub #8161 -- an rclcpp::Node's namespace is stored in rcl's form:
// `Node("n", "rclc")` answers `get_namespace() == "/rclc"`, as rclcpp does,
// and the node carries `/rclc` into the backend, which is the namespace its
// graph announcement names. An empty namespace is the root, `/`.
//
// Run on the stub backend (`just check cpp-runtime`).

#include <cstdio>
#include <cstring>

#include <rclcpp/rclcpp.hpp>

extern "C" {
#include "stub_rmw_backend.h"
}

extern "C" void nros_app_register_backends(void);
extern "C" void nros_app_register_backends(void) {
    nros_stub_rmw_set_accept_entities(true);
    (void)nros_stub_rmw_register();
}

namespace std_msgs {
namespace msg {
struct Int32 {
    int32_t data{0};
    static constexpr const char* TYPE_NAME = "std_msgs::msg::dds_::Int32_";
    static constexpr const char* TYPE_HASH = "RIHS01_stub";
    static constexpr ::size_t SERIALIZED_SIZE_MAX = 8;
    static int ffi_publish(void*, const void*) { return 0; }
    static int ffi_serialize(const void*, uint8_t*, ::size_t, ::size_t* len) {
        *len = 0;
        return 0;
    }
    static int ffi_deserialize(const uint8_t*, ::size_t, void*) { return 0; }
};
} // namespace msg
} // namespace std_msgs

namespace {

int g_failures = 0;
void check_str(const char* got, const char* want, const char* what) {
    if (got == nullptr || std::strcmp(got, want) != 0) {
        ++g_failures;
        std::printf("FAIL: %s: got '%s', expected '%s'\n", what, got ? got : "(null)", want);
    }
}

} // namespace

int main(int argc, char** argv) {
    rclcpp::init(argc, argv);
    {
        rclcpp::Node relative("rel", "rclc");
        check_str(relative.get_namespace(), "/rclc", "a relative namespace's getter");
        char fqn[64];
        if (!relative.get_fully_qualified_name(fqn, sizeof(fqn)).ok()) {
            fqn[0] = '\0';
        }
        check_str(fqn, "/rclc/rel", "its fully-qualified name");
        auto pub = relative.create_publisher<std_msgs::msg::Int32>("out", 10);
        check_str(nros_stub_rmw_last_entity_node_namespace(), "/rclc",
                  "the namespace the node announces");

        rclcpp::Node root("root", "");
        check_str(root.get_namespace(), "/", "an empty namespace's getter");
        auto pub2 = root.create_publisher<std_msgs::msg::Int32>("out2", 10);
        check_str(nros_stub_rmw_last_entity_node_namespace(), "/",
                  "the namespace the root node announces");
    }
    rclcpp::shutdown();
    if (g_failures != 0) {
        std::printf("node_namespace_absolute_runtime: %d failure(s)\n", g_failures);
        return 1;
    }
    std::printf("node_namespace_absolute_runtime: OK\n");
    return 0;
}

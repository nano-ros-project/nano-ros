// GitHub #5880 -- two `rclcpp_lifecycle::LifecycleNode`s on ONE executor
// each have their own REP-2002 machine. RUN against the stub backend:
//
// * both start Unconfigured; configuring one leaves the other where it is;
// * a node's `on_configure` creates its publisher, and the publisher sends
//   only while that node is Active (it is a managed entity of its node);
// * an `on_configure` that returns FAILURE keeps its node Unconfigured, and
//   leaves the other node's state alone;
// * each node's state is observable from the host, through its own
//   `~/get_state` service, as `ros2 lifecycle get` reads it.

#include <cstdio>
#include <cstring>

#include <rclcpp/rclcpp.hpp>
#include <rclcpp_lifecycle/lifecycle_node.hpp>
#include <rclcpp_lifecycle/lifecycle_publisher.hpp>

extern "C" {
#include "stub_rmw_backend.h"
}

extern "C" void nros_app_register_backends(void);
extern "C" void nros_app_register_backends(void) {
    nros_stub_rmw_set_accept_entities(true);
    nros_stub_rmw_set_entity_wake_supported(false);
    (void)nros_stub_rmw_register();
}

namespace std_msgs {
namespace msg {
// Mirror of a codegen'd message (cf. std_msgs/msg/Int32).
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
void check(bool cond, const char* what) {
    if (!cond) {
        ++g_failures;
        std::printf("FAIL: %s\n", what);
    }
}

using CallbackReturn = rclcpp_lifecycle::node_interfaces::LifecycleNodeInterface::CallbackReturn;

class Managed : public rclcpp_lifecycle::LifecycleNode {
  public:
    Managed(const char* name, const char* topic, bool refuse_configure)
        : rclcpp_lifecycle::LifecycleNode(name), topic_(topic), refuse_(refuse_configure) {}

    CallbackReturn on_configure(const rclcpp_lifecycle::State&) override {
        ++configured;
        if (refuse_) {
            return CallbackReturn::FAILURE;
        }
        pub = create_publisher<std_msgs::msg::Int32>(topic_, 10);
        return CallbackReturn::SUCCESS;
    }
    CallbackReturn on_activate(const rclcpp_lifecycle::State& s) override {
        ++activated;
        return rclcpp_lifecycle::LifecycleNode::on_activate(s);
    }

    rclcpp_lifecycle::LifecyclePublisher<std_msgs::msg::Int32>::SharedPtr pub;
    int configured = 0;
    int activated = 0;

  private:
    const char* topic_;
    bool refuse_;
};

/// The state id `~/get_state` answers for `node`, or -1.
int remote_state(const rclcpp::Node::SharedPtr& spin_node, const char* service, int64_t seq) {
    // GetState_Request is empty: the header and one padding byte.
    const uint8_t request[5] = {0x00, 0x01, 0x00, 0x00, 0x00};
    if (!nros_stub_rmw_stage_request(service, seq, request, sizeof request)) {
        return -1;
    }
    for (int i = 0; i < 50; ++i) {
        rclcpp::spin_some(spin_node);
        int64_t got_seq = -1;
        size_t got_len = 0;
        const uint8_t* got = nros_stub_rmw_last_response(service, &got_seq, &got_len);
        if (got != nullptr && got_seq == seq && got_len >= 5) {
            return got[4]; // State.id, after the encapsulation header
        }
    }
    return -1;
}

constexpr uint8_t UNCONFIGURED = 1;
constexpr uint8_t INACTIVE = 2;
constexpr uint8_t ACTIVE = 3;

} // namespace

int main(int argc, char** argv) {
    rclcpp::init(argc, argv);
    Managed a("lc_a", "/a_out", false);
    Managed b("lc_b", "/b_out", true);
    check(a.ok() && b.ok(), "two LifecycleNodes construct on one executor");
    rclcpp::Node::SharedPtr spin_node(&a);

    check(a.get_current_state().id() == UNCONFIGURED && b.get_current_state().id() == UNCONFIGURED,
          "both start Unconfigured");

    check(a.configure().id() == INACTIVE, "configuring a takes a to Inactive");
    check(b.get_current_state().id() == UNCONFIGURED, "...and leaves b Unconfigured");
    check(a.configured == 1 && b.configured == 0, "only a's on_configure ran");
    check(static_cast<bool>(a.pub) && !a.pub->is_activated(),
          "a's on_configure created its publisher, inactive");

    check(b.configure().id() == UNCONFIGURED, "b's refusing on_configure keeps b Unconfigured");
    check(b.configured == 1, "...after running it");
    check(a.get_current_state().id() == INACTIVE, "...and leaves a Inactive");

    check(a.activate().id() == ACTIVE, "activating a takes a to Active");
    check(a.activated == 1 && b.activated == 0, "only a's on_activate ran");
    check(a.pub->is_activated(), "a's publisher sends while a is Active");
    check(b.get_current_state().id() == UNCONFIGURED, "b is still Unconfigured");

    check(remote_state(spin_node, "/lc_a/get_state", 1) == ACTIVE,
          "a's ~/get_state answers Active");
    check(remote_state(spin_node, "/lc_b/get_state", 2) == UNCONFIGURED,
          "b's ~/get_state answers Unconfigured");

    check(a.deactivate().id() == INACTIVE && !a.pub->is_activated(),
          "deactivating a gates its publisher again");

    rclcpp::shutdown();
    if (g_failures != 0) {
        std::printf("lifecycle_two_nodes_runtime: %d failure(s)\n", g_failures);
        return 1;
    }
    std::printf("lifecycle_two_nodes_runtime: OK\n");
    return 0;
}

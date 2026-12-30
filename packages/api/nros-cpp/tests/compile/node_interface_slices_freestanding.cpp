// GitHub #7785 -- the topics, timers and services node-interface slices and
// the free `rclcpp::create_timer(base, timers, ...)`, FREESTANDING: no
// `NROS_CPP_STD`, no exceptions, no RTTI. Syntax-only (`just check
// cpp-headers`); the run is `tf2_ros_create_timer_port_runtime.cpp`.
//
// Every claim is a use the compiler must accept: the slices from a `Node` and
// from a `LifecycleNode`, `resolve_topic_name` into a fixed `ResolvedName`,
// the topics slice naming its base and timers slices, `create_timer` over the
// two handles with an `rclcpp::Duration` and with a `tf2::Duration`, a
// capturing callable, and a `CallbackGroup::SharedPtr` group.

#include <rclcpp/create_timer.hpp>
#include <rclcpp/rclcpp.hpp>
#include <rclcpp_lifecycle/lifecycle_node.hpp>
#include <tf2/time.hpp>

namespace {

int g_ticks = 0;

struct Owner {
    explicit Owner(rclcpp::Node& node) : node_(node) {}

    void make() {
        rclcpp::node_interfaces::NodeBaseInterface::SharedPtr base =
            node_.get_node_base_interface();
        rclcpp::node_interfaces::NodeTimersInterface::SharedPtr timers =
            node_.get_node_timers_interface();
        rclcpp::node_interfaces::NodeTopicsInterface::SharedPtr topics =
            node_.get_node_topics_interface();
        rclcpp::node_interfaces::NodeServicesInterface::SharedPtr services =
            node_.get_node_services_interface();
        (void)services;

        rclcpp::ResolvedName name = topics->resolve_topic_name("chatter");
        const char* text = name.c_str();
        (void)text;
        (void)name.size();
        static_assert(rclcpp::ResolvedName::capacity() ==
                          NROS_CPP_RESOLVED_NAME_LEN,
                      "a resolved name holds the resolver's bound");
        rclcpp::node_interfaces::NodeBaseInterface also_base = topics->get_node_base_interface();
        (void)also_base;

        rclcpp::CallbackGroup::SharedPtr group = nullptr;
        int* ticks = &g_ticks;
        timer_ = rclcpp::create_timer(base, timers, node_.get_clock(),
                                      rclcpp::Duration::from_nanoseconds(100000000),
                                      [ticks]() { ++*ticks; }, group);
        rclcpp::TimerBase::SharedPtr tf2_timer =
            rclcpp::create_timer(base, timers, node_.get_clock(),
                                 tf2::Duration(50000000), [ticks]() { ++*ticks; });
        (void)tf2_timer->cancel();
    }

    rclcpp::Node& node_;
    rclcpp::TimerBase::SharedPtr timer_;
};

class Managed : public rclcpp_lifecycle::LifecycleNode {
  public:
    Managed() : rclcpp_lifecycle::LifecycleNode("managed") {}
    void slices() {
        rclcpp::node_interfaces::NodeTopicsInterface t = get_node_topics_interface();
        rclcpp::node_interfaces::NodeTimersInterface m = get_node_timers_interface();
        rclcpp::node_interfaces::NodeServicesInterface s = get_node_services_interface();
        (void)t;
        (void)m;
        (void)s;
    }
};

} // namespace

void use_slices(rclcpp::Node& node);
void use_slices(rclcpp::Node& node) {
    Owner owner(node);
    owner.make();
    Managed managed;
    managed.slices();
}

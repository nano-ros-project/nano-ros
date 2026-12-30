// GitHub #7785 -- `NodeServicesInterface` is REFUSE-LOUD: the name exists, so a
// signature taking the slice compiles, but a service is created through the
// node, never built elsewhere and handed in, so `add_service` must not compile,
// and must say why. Consumer: tests/cpp_node_interface_refusals.rs.
#include <rclcpp/rclcpp.hpp>

void add_one(rclcpp::Node& node, int service);
void add_one(rclcpp::Node& node, int service) {
    rclcpp::node_interfaces::NodeServicesInterface::SharedPtr services =
        node.get_node_services_interface();
    services->add_service(service, nullptr);
}

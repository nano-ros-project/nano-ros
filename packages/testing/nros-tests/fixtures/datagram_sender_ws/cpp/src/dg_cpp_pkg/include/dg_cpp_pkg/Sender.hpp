#pragma once

#include <rclcpp/rclcpp.hpp>

namespace dg_cpp_pkg {

/// Every 100 ms it sends `nros-datagram-cpp-<n>` through the `panel` sender its
/// system.toml declares.
class Sender : public ::rclcpp::NodeWithTimers<1> {
    ::rclcpp::DatagramSender tx_;
    unsigned sent_ = 0;
    void on_timer();

  public:
    explicit Sender(::rclcpp::NodeHandle h);
};

} // namespace dg_cpp_pkg

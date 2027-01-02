#pragma once

#include <rclcpp/rclcpp.hpp>

namespace cpp_plugin_talker_pkg {

/// PluginTalker — creates the `polygon_base::RegularPolygon` plugin its
/// `plugin` parameter names, through pluginlib's `ClassLoader`, and prints
/// the plugin's area once a second, with whether an undeclared name is
/// available (it must not be).
class PluginTalker {
    ::rclcpp::Timer timer_;
    char line_[160] = {0};

    void on_tick();

  public:
    ::rclcpp::Result configure(::rclcpp::Node& node);
};

} // namespace cpp_plugin_talker_pkg

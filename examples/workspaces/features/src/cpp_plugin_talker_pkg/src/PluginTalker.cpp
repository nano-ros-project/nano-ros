// PluginTalker — a package choosing a plugin by a parameter, the way a ported
// ROS package does (nav2's planner_plugins, ros2_control's hardware plugins):
// pluginlib's ClassLoader over a base package and a base class, and the lookup
// name from the node's parameter.

#include "cpp_plugin_talker_pkg/PluginTalker.hpp"

#include <pluginlib/class_loader.hpp>
#include <polygon_base/regular_polygon.hpp>

#include <cstdio>

namespace cpp_plugin_talker_pkg {

void PluginTalker::on_tick() {
    std::printf("%s\n", line_);
}

::rclcpp::Result PluginTalker::configure(::rclcpp::Node& node) {
    ::setvbuf(stdout, nullptr, _IOLBF, 0);
    // The launch file sets `plugin`; a string parameter reads through
    // rclcpp::Parameter, which every build of the headers has.
    ::rclcpp::Parameter param;
    const char* name = "awesome_triangle";
    if (node.get_parameter("plugin", param)) {
        name = param.as_string().c_str();
    }

    pluginlib::ClassLoader<polygon_base::RegularPolygon> loader("polygon_base",
                                                                "polygon_base::RegularPolygon");
    const bool other = loader.isClassAvailable("awesome_triangle");
    const bool undeclared = loader.isClassAvailable("polygon_plugins::Hexagon");
    auto polygon = loader.createUniqueInstance(name);
    polygon->initialize(10.0);
    std::snprintf(line_, sizeof line_, "plugin %s: area=%.2f other=%d undeclared=%d", name,
                  polygon->area(), other ? 1 : 0, undeclared ? 1 : 0);

    return node.create_wall_timer<PluginTalker, &PluginTalker::on_tick>(timer_, 1000, this);
}

} // namespace cpp_plugin_talker_pkg

#pragma once

#include <rclcpp/rclcpp.hpp>

namespace cpp_assets_talker_pkg {

/// AssetsTalker — reads `config/assets.yaml` from its package's share
/// directory, found through `ament_index_cpp`, and prints what it read once a
/// second: the file's first line, whether a file the package does not install
/// opens (it must not), and whether its resource marker is indexed.
class AssetsTalker {
    ::rclcpp::Timer timer_;
    char line_[64] = {0};
    bool missing_opened_ = false;
    bool marker_ = false;

    void on_tick();

  public:
    ::rclcpp::Result configure(::rclcpp::Node& node);
};

} // namespace cpp_assets_talker_pkg

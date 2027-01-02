// AssetsTalker — a package reading its own configuration file, the way a
// ported ROS package does: ask ament_index_cpp for the share directory, append
// the file's path, and open it with the C library.

#include "cpp_assets_talker_pkg/AssetsTalker.hpp"

#include <ament_index_cpp/get_package_share_directory.hpp>
#include <ament_index_cpp/has_resource.hpp>

#include <cstdio>
#include <cstring>

namespace cpp_assets_talker_pkg {

void AssetsTalker::on_tick() {
    std::printf("asset read: %s missing_opened=%d marker=%d\n", line_, missing_opened_ ? 1 : 0,
                marker_ ? 1 : 0);
}

::rclcpp::Result AssetsTalker::configure(::rclcpp::Node& node) {
    ::setvbuf(stdout, nullptr, _IOLBF, 0);
    const ament_index_cpp::SharePath share =
        ament_index_cpp::get_package_share_directory("cpp_assets_talker_pkg");

    char path[600];
    std::snprintf(path, sizeof path, "%s/config/assets.yaml", share.c_str());
    if (std::FILE* f = std::fopen(path, "r")) {
        if (::fgets(line_, sizeof line_, f) != nullptr) {
            line_[std::strcspn(line_, "\n")] = '\0';
        }
        std::fclose(f);
    } else {
        std::snprintf(line_, sizeof line_, "<cannot open %s>", path);
    }

    std::snprintf(path, sizeof path, "%s/config/not_installed.yaml", share.c_str());
    if (std::FILE* f = std::fopen(path, "r")) {
        missing_opened_ = true;
        std::fclose(f);
    }
    marker_ = ament_index_cpp::has_resource("nros_assets_demo", "cpp_assets_talker_pkg");

    return node.create_wall_timer<AssetsTalker, &AssetsTalker::on_tick>(timer_, 1000, this);
}

} // namespace cpp_assets_talker_pkg

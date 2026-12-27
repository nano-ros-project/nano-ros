// Stand-in for the codegen'd `geometry_msgs/msg/transform_stamped.hpp` (GitHub #7981).
//
// The fields are upstream's and the generated struct's, which is all the tf2
// port reads. The rest of the generated struct (bounds, FFI,
// serialization) is left out, so the tf2 tests need no codegen and parse
// freestanding.

#ifndef NROS_TF2_TEST_GEOMETRY_MSGS_MSG_TRANSFORM_STAMPED_HPP
#define NROS_TF2_TEST_GEOMETRY_MSGS_MSG_TRANSFORM_STAMPED_HPP
#include "geometry_msgs/msg/transform.hpp"
#include "rclcpp/fixed_string.hpp"
#include "std_msgs/msg/header.hpp"

namespace geometry_msgs {
namespace msg {

struct TransformStamped {
    ::std_msgs::msg::Header header = {};
    ::rclcpp::FixedString<64> child_frame_id = {};
    ::geometry_msgs::msg::Transform transform = {};

    static constexpr const char* TYPE_NAME = "geometry_msgs::msg::dds_::TransformStamped_";
};

} // namespace msg
} // namespace geometry_msgs

#endif

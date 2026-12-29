// Stand-in for the codegen'd `geometry_msgs/msg/vector3_stamped.hpp` (GitHub #8093).
//
// The fields are upstream's and the generated struct's, which is all the tf2
// port reads. The rest of the generated struct (bounds, FFI,
// serialization) is left out, so the tf2 tests need no codegen and parse
// freestanding.

#ifndef NROS_TF2_TEST_GEOMETRY_MSGS_MSG_VECTOR3_STAMPED_HPP
#define NROS_TF2_TEST_GEOMETRY_MSGS_MSG_VECTOR3_STAMPED_HPP
#include "geometry_msgs/msg/vector3.hpp"
#include "std_msgs/msg/header.hpp"

namespace geometry_msgs {
namespace msg {

struct Vector3Stamped {
    ::std_msgs::msg::Header header = {};
    ::geometry_msgs::msg::Vector3 vector = {};

    static constexpr const char* TYPE_NAME = "geometry_msgs::msg::dds_::Vector3Stamped_";
};

} // namespace msg
} // namespace geometry_msgs

#endif

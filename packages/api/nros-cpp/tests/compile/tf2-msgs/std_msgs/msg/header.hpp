// Stand-in for the codegen'd `std_msgs/msg/header.hpp` (GitHub #7981).
//
// The fields are upstream's and the generated struct's, which is all the tf2
// port reads. `frame_id` is an `rclcpp::FixedString<64>`, a capacity other
// than `tf2::FrameId`'s, as a generated Header has when a build sizes its
// strings below the default. The rest of the generated struct (bounds, FFI,
// serialization) is left out, so the tf2 tests need no codegen and parse
// freestanding.

#ifndef NROS_TF2_TEST_STD_MSGS_MSG_HEADER_HPP
#define NROS_TF2_TEST_STD_MSGS_MSG_HEADER_HPP
#include "builtin_interfaces/msg/time.hpp"
#include "rclcpp/fixed_string.hpp"

namespace std_msgs {
namespace msg {

struct Header {
    ::builtin_interfaces::msg::Time stamp = {};
    ::rclcpp::FixedString<64> frame_id = {};

    static constexpr const char* TYPE_NAME = "std_msgs::msg::dds_::Header_";
};

} // namespace msg
} // namespace std_msgs

#endif

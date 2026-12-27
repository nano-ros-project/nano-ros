// Stand-in for the codegen'd `builtin_interfaces/msg/time.hpp` (GitHub #7981).
//
// The fields are upstream's and the generated struct's, which is all the tf2
// port reads. The rest of the generated struct (bounds, FFI,
// serialization) is left out, so the tf2 tests need no codegen and parse
// freestanding.

#ifndef NROS_TF2_TEST_BUILTIN_INTERFACES_MSG_TIME_HPP
#define NROS_TF2_TEST_BUILTIN_INTERFACES_MSG_TIME_HPP
#include "stdint.h"

namespace builtin_interfaces {
namespace msg {

struct Time {
    int32_t sec = 0;
    uint32_t nanosec = 0;

    static constexpr const char* TYPE_NAME = "builtin_interfaces::msg::dds_::Time_";
};

} // namespace msg
} // namespace builtin_interfaces

#endif

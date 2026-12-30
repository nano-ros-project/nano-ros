// nros-cpp: the one report a bounded message field makes when it is handed
// more than it holds.

/**
 * @file capacity_report.hpp
 * @ingroup grp_support
 * @brief `rclcpp::detail::report_capacity_overflow` — what a bounded
 *        sequence or string does with elements it has no room for.
 */

#ifndef NROS_RCLCPP_DETAIL_CAPACITY_REPORT_HPP
#define NROS_RCLCPP_DETAIL_CAPACITY_REPORT_HPP

#include <stddef.h>
#include <stdint.h>

// Every generated message header reaches this one (through `FixedSequence`
// and `FixedString`), so it includes nothing of the runtime's: not
// `logging.hpp`, which includes `fixed_string.hpp` and the C log header, and
// not the FFI header. The report goes to the first of: a sink the program
// defined (`NROS_LOG_SINK`, as for the logging macros), stderr on a hosted
// build, and otherwise the runtime's logger through the one C entry declared
// here, which `nros_cpp_ffi.h` declares identically.
#if !defined(NROS_LOG_SINK) &&                                                                     \
    (defined(NROS_CPP_STD) || (__STDC_HOSTED__ + 0)) // hosted-family: hosted-console
#include <stdio.h>
#elif !defined(NROS_LOG_SINK)
extern "C" void nros_cpp_report_capacity_overflow(const char* what, size_t wanted, size_t capacity,
                                                  uint64_t count);
#endif

namespace rclcpp {
namespace detail {

/// A bounded field (`FixedSequence<T, N>`, `FixedString<N>`) was handed
/// `wanted` elements and holds `capacity`. Stock ROS's field is an unbounded
/// `std::vector` / `std::string`, so ported code never checks; the field keeps
/// its first `capacity` elements and this says, as an ERROR, that the rest
/// were dropped and which knob sizes the field (`[fields]` in
/// `nros-codegen.toml`). Never silent.
///
/// Reported on the 1st, 2nd, 4th, 8th, ... overflow of each field TYPE
/// (`Tag`, the container's own type) in the process, each with that type's
/// running count, so a loop that overflows every cycle reports without
/// flooding the log, and one field's overflows never hide another's.
template <typename Tag>
inline void report_capacity_overflow(const char* what, size_t wanted, size_t capacity) {
    // A sink may discard its arguments (`NROS_LOG_SINK_DISCARD`).
    (void)what;
    (void)wanted;
    (void)capacity;
    static uint64_t count = 0;
    ++count;
    if ((count & (count - 1)) != 0) {
        return;
    }
#define NROS_CAPACITY_REPORT_FMT                                                                   \
    "%s: %lu element(s) do not fit its capacity of %lu; the first %lu are kept and the rest are "  \
    "dropped (overflow %lu of this field type in this process). Raise the field's bound under "    \
    "[fields] in "                                                                                 \
    "nros-codegen.toml to keep them."
#if defined(NROS_LOG_SINK)
    NROS_LOG_SINK("ERROR", __FILE__, __LINE__, NROS_CAPACITY_REPORT_FMT, what,
                  static_cast<unsigned long>(wanted), static_cast<unsigned long>(capacity),
                  static_cast<unsigned long>(capacity), static_cast<unsigned long>(count));
#elif defined(NROS_CPP_STD) || (__STDC_HOSTED__ + 0) // hosted-family: hosted-console
    ::fprintf(stderr, "[ERROR] " NROS_CAPACITY_REPORT_FMT "\n", what,
              static_cast<unsigned long>(wanted), static_cast<unsigned long>(capacity),
              static_cast<unsigned long>(capacity), static_cast<unsigned long>(count));
#else
    nros_cpp_report_capacity_overflow(what, wanted, capacity, count);
#endif
#undef NROS_CAPACITY_REPORT_FMT
}

} // namespace detail
} // namespace rclcpp

#endif // NROS_RCLCPP_DETAIL_CAPACITY_REPORT_HPP

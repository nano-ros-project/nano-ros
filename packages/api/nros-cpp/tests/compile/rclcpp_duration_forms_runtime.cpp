// The rclcpp::Duration / rclcpp::Time forms a ported trajectory follower
// uses (Autoware's motion_utils, mpc lateral and pid longitudinal, about 25
// call sites), through <rclcpp/rclcpp.hpp> alone, with upstream's values:
//
//   1. rclcpp::Duration(const builtin_interfaces::msg::Duration&).seconds()
//   2. builtin_interfaces::msg::Duration = rclcpp::Duration::from_seconds(x)
//   3. rclcpp::Duration + builtin_interfaces::msg::Duration -> Duration
//   4. rclcpp::Time - rclcpp::Time -> Duration, then .seconds()
//   5. rclcpp::Time + rclcpp::Duration
//
// plus the sibling form the same defect broke (6, time - duration_msg).
// Form 3 was AMBIGUOUS: Time's implicit message constructor took any
// {sec, nanosec} struct, the Duration message included, so
// `Duration + Time` was a candidate beside `Duration + Duration`.
//
// Hosted: built and run (main below). Freestanding: parsed with
// -ffreestanding, where the forms and the static_asserts still apply.
// GitHub #8116.
#include <rclcpp/rclcpp.hpp>

#include "builtin_interfaces/msg/duration.hpp"
#include "builtin_interfaces/msg/time.hpp"

// The Duration message is not a Time message, and the Time message is.
static_assert(!rclcpp::detail::is_time_msg<builtin_interfaces::msg::Duration>::value,
              "a Duration message must not convert to rclcpp::Time");
static_assert(rclcpp::detail::is_time_msg<builtin_interfaces::msg::Time>::value,
              "a Time message converts to rclcpp::Time");
static_assert(!rclcpp::detail::is_time_msg<rclcpp::Duration>::value,
              "rclcpp::Duration is not a message");

namespace {

int failures = 0;

void check(bool ok) {
    if (!ok) {
        ++failures;
    }
}

builtin_interfaces::msg::Duration duration_msg(int32_t sec, uint32_t nanosec) {
    builtin_interfaces::msg::Duration m{};
    m.sec = sec;
    m.nanosec = nanosec;
    return m;
}

// Each form exactly as a ported source writes it, with its value.
int duration_forms_failures() {
    failures = 0;
    const builtin_interfaces::msg::Duration two_and_a_half = duration_msg(2, 500000000u);

    // 1. resample.cpp: rclcpp::Duration(point.time_from_start).seconds()
    check(rclcpp::Duration(two_and_a_half).seconds() == 2.5);
    check(rclcpp::Duration(duration_msg(-1, 250000000u)).nanoseconds() == -750000000LL);

    // 2. resample.cpp: point.time_from_start = rclcpp::Duration::from_seconds(t)
    builtin_interfaces::msg::Duration assigned{};
    assigned = rclcpp::Duration::from_seconds(1.25);
    check(assigned.sec == 1 && assigned.nanosec == 250000000u);
    builtin_interfaces::msg::Duration initialised = rclcpp::Duration::from_seconds(0.75);
    check(initialised.sec == 0 && initialised.nanosec == 750000000u);

    // 3. rclcpp::Duration + builtin_interfaces::msg::Duration -> Duration
    const rclcpp::Duration sum = rclcpp::Duration::from_seconds(0.5) + two_and_a_half;
    check(sum.nanoseconds() == 3000000000LL);
    check((rclcpp::Duration::from_seconds(0.5) - two_and_a_half).nanoseconds() == -2000000000LL);

    // 4. rclcpp::Time - rclcpp::Time -> Duration, .seconds()
    const rclcpp::Time later(10, 0u);
    const rclcpp::Time earlier(7, 250000000u);
    const rclcpp::Duration elapsed = later - earlier;
    check(elapsed.seconds() == 2.75);
    check((earlier - later).nanoseconds() == -2750000000LL);

    // 5. rclcpp::Time + rclcpp::Duration
    const rclcpp::Time moved = earlier + rclcpp::Duration::from_seconds(2.75);
    check(moved == later);
    check(moved.get_clock_type() == earlier.get_clock_type());

    // 6. rclcpp::Time - builtin_interfaces::msg::Duration -> Time
    const rclcpp::Time back = later - two_and_a_half;
    check(back.nanoseconds() == 7500000000LL);

    // A Time message still converts both ways.
    builtin_interfaces::msg::Time stamp{};
    stamp = later;
    check(stamp.sec == 10 && stamp.nanosec == 0u);
    check((rclcpp::Time(stamp) - earlier).seconds() == 2.75);
    return failures;
}

} // namespace

#if defined(NROS_CPP_STD)
#include <cstdio>

// Linked against the runtime for the message conversions; no backend is used.
extern "C" void nros_app_register_backends(void);
extern "C" void nros_app_register_backends(void) {}

int main() {
    const int failed = duration_forms_failures();
    if (failed != 0) {
        std::printf("rclcpp_duration_forms_runtime: %d check(s) failed\n", failed);
        return 1;
    }
    std::printf("rclcpp_duration_forms_runtime: all forms hold\n");
    return 0;
}
#else
// Freestanding: parsed only. The pointer references the function so
// -Wunused-function stays quiet; a namespace-scope const has internal linkage,
// so the pointer itself is [[maybe_unused]] (clang's -Wunused-const-variable).
[[maybe_unused]] int (*const rclcpp_duration_forms_entry)() = duration_forms_failures;
#endif

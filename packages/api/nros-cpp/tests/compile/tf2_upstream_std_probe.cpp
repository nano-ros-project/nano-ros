// GitHub #8045.
// Each ported tf2 / angles header, included ALONE by the harness
// (`-include <header>`) on the porting surface (`NROS_CPP_STD`), brings in the
// standard headers upstream's brings in, so ported code that names
// `std::optional` or `std::array` without including them still compiles. The
// harness passes one `-DOWES_<NAME>` per standard header that header owes; this
// file includes no standard header of its own.
//
// Measured against ROS Humble: Autoware's autoware_utils_geometry geometry.hpp
// names `std::optional` and gets `<optional>` only through
// tf2_geometry_msgs.hpp -> tf2_ros/buffer_interface.hpp -> rclcpp/rclcpp.hpp.
//
// GitHub #8116: the same chain is how Autoware's motion_utils
// interpolation.cpp reaches `rclcpp::Duration` (measured with `g++ -H` on
// Humble: rclcpp/logging.hpp, its only rclcpp include, never reaches
// duration.hpp; tf2_ros/buffer_interface.hpp does). `OWES_RCLCPP_DURATION`
// checks its call shapes; `OWES_RCLCPP_TIME` checks `rclcpp::Time`, which
// the same `rclcpp.hpp` brings in.

#ifdef OWES_OPTIONAL
std::optional<int> probe_optional;
#endif
#ifdef OWES_FUNCTIONAL
std::function<int(int)> probe_function;
#endif
#ifdef OWES_ARRAY
std::array<double, 3> probe_array{};
#endif
#ifdef OWES_CHRONO
std::chrono::nanoseconds probe_chrono{0};
#endif
#ifdef OWES_STRING
std::string probe_string;
#endif
#ifdef OWES_ALGORITHM
int probe_algorithm() {
    int a[2] = {2, 1};
    std::sort(a, a + 2);
    return std::clamp(a[0], 0, 1);
}
#endif
#ifdef OWES_CMATH
double probe_cmath(double x) {
    return std::fabs(x) + std::hypot(x, x);
}
#endif
#ifdef OWES_RCLCPP_DURATION
// interpolation.cpp: a trajectory point's time from start (a
// builtin_interfaces Duration field) through rclcpp::Duration, and back from
// seconds.
double probe_duration_seconds(const builtin_interfaces::msg::Duration& m) {
    return rclcpp::Duration(m).seconds();
}
builtin_interfaces::msg::Duration probe_duration_from_seconds(double s) {
    return rclcpp::Duration::from_seconds(s);
}
#endif
#ifdef OWES_RCLCPP_TIME
double probe_time_seconds(const builtin_interfaces::msg::Time& m) {
    return rclcpp::Time(m).seconds();
}
#endif
#ifdef OWES_CASSERT
void probe_cassert(int x) {
    assert(x != 42);
}
#endif

int main() {
    return 0;
}

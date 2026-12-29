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
#ifdef OWES_CASSERT
void probe_cassert(int x) {
    assert(x != 42);
}
#endif

int main() {
    return 0;
}

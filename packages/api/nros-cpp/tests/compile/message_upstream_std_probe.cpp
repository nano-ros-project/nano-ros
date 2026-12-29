// GitHub #8046.
// A generated message header, included alone on the porting surface
// (`NROS_CPP_STD`), brings in the standard header rosidl's generated headers
// bring in: ROS 2 code calls `std::sort` / `std::clamp` after including only a
// message header. This file includes no standard header of its own.

#include "Shapes.hpp"

// The calls below compile on libstdc++ 11 to 13 even without `<algorithm>`:
// `std_detect.hpp`'s `<functional>` drags in `bits/stl_algo.h` there. So the
// probe also asks for `<algorithm>` itself, by its include guard, which is
// what a standard library that stops doing that (libc++, a later libstdc++)
// would need.
#if !defined(_GLIBCXX_ALGORITHM) && !defined(_LIBCPP_ALGORITHM)
#error "the generated header does not bring in <algorithm>"
#endif

int probe_algorithm() {
    int a[2] = {2, 1};
    std::sort(a, a + 2);
    return std::clamp(a[0], 0, 1);
}

int main() {
    return probe_algorithm() == 1 ? 0 : 1;
}

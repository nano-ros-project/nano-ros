// GitHub #8284 (RFC-0163 D1) -- nano-ros's ament_index_cpp, parsed for a
// freestanding target: `just check cpp-runtime` compiles this
// `-ffreestanding`, and `-nostdinc++` against each minimal libcpp shim, with
// -fno-exceptions and -Werror. Upstream's headers fail there on <string>.
// Every entry point is called with a `const char*` and with a user string type
// that has `c_str()` and a (pointer, length) constructor, the shape an
// embedded string class takes. `ament_index_cpp_port_runtime.cpp` checks values.
#include <stddef.h>
#include <string.h>

#include "ament_index_cpp/get_package_prefix.hpp"
#include "ament_index_cpp/get_package_share_directory.hpp"
#include "ament_index_cpp/get_packages_with_prefixes.hpp"
#include "ament_index_cpp/get_resource.hpp"
#include "ament_index_cpp/get_resources.hpp"
#include "ament_index_cpp/get_search_paths.hpp"
#include "ament_index_cpp/has_resource.hpp"
#include "ament_index_cpp/version.h"

namespace {

class Text {
  public:
    Text() : n_(0) { buf_[0] = '\0'; }
    Text(const char* s, size_t n) : n_(n < sizeof buf_ ? n : sizeof buf_ - 1) {
        memcpy(buf_, s, n_);
        buf_[n_] = '\0';
    }
    const char* c_str() const { return buf_; }

  private:
    char buf_[64];
    size_t n_;
};

} // namespace

static_assert(AMENT_INDEX_CPP_VERSION_GTE(1, 4, 1), "stands in for ament_index_cpp 1.4.1");

int nros_ament_index_cpp_freestanding_probe() {
    const Text pkg("pkg_a", 5);
    Text dir = ament_index_cpp::get_package_share_directory(pkg);
    const ament_index_cpp::SharePath yaml =
        ament_index_cpp::get_package_share_directory("pkg_a") + "/config/x.yaml";
    const Text prefix = ament_index_cpp::get_package_prefix("pkg_a");
    Text content;
    Text where;
    bool ok = ament_index_cpp::get_resource("rclcpp_components", pkg, content, &where);
    ok = ament_index_cpp::has_resource("packages", "pkg_a") && ok;
    ok = ament_index_cpp::has_resource(pkg, pkg, &where) && ok;
    size_t n = 0;
    for (const auto& entry : ament_index_cpp::get_resources("rclcpp_components")) {
        n += strlen(entry.first) + strlen(entry.second);
    }
    for (const auto& entry : ament_index_cpp::get_packages_with_prefixes()) {
        n += strlen(entry.first);
    }
    for (const char* path : ament_index_cpp::get_search_paths()) {
        n += strlen(path);
    }
    (void)dir;
    return ok && n > 0 && yaml.size() > 0 && prefix.c_str()[0] == '/' ? 0 : 1;
}

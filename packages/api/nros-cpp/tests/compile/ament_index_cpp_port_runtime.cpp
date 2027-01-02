// GitHub #8284 (RFC-0163 D1, D2) -- nano-ros's ament_index_cpp, RUN against a
// fixed index: every upstream call site in
// ament_index_cpp_upstream_call_sites.hpp returns the known answer, and every
// miss is loud (PackageNotFoundError, or the fatal path), never an empty
// success.
//
// `just check cpp-runtime` builds this twice: with exceptions, and with
// -fno-exceptions, where a miss takes nros_ament_index_fatal. The test's
// nros_ament_index_fatal records the call and longjmps back, so the fatal path
// is observable. A third build sets a small NROS_AMENT_INDEX_PATH_CAPACITY to
// pin that an append past it is the fatal path, never a truncation.
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <list>
#include <map>
#include <string>

#if defined(__cpp_exceptions)
#include "ament_index_cpp_upstream_call_sites.hpp"
#else
#include "ament_index_cpp/get_package_prefix.hpp"
#include "ament_index_cpp/get_package_share_directory.hpp"
#include "ament_index_cpp/get_packages_with_prefixes.hpp"
#include "ament_index_cpp/get_resource.hpp"
#include "ament_index_cpp/get_resources.hpp"
#include "ament_index_cpp/get_search_paths.hpp"
#include "ament_index_cpp/has_resource.hpp"
#endif

// ---- the fixed index, the prefix and the fatal path ------------------------

static const char* const k_packages[] = {"pkg_a", "pkg_b", "autoware_utils_system"};
#define RES(type, name, content)                                                                   \
    { type, name, content, sizeof(content) - 1 }
static const nros_ament_index_resource_t k_resources[] = {
    RES("rclcpp_components", "pkg_a", "pkg_a::Talker;lib/libtalker.so\n"),
    RES("parameter_templates", "pkg_b", ""),
    RES("rclcpp_components", "pkg_b", "pkg_b::Listener;lib/liblistener.so\n"),
};
static const nros_ament_index_t k_index = {k_packages, 3, k_resources, 3};

extern "C" const nros_ament_index_t* nros_ament_index(void) {
    return &k_index;
}
extern "C" const char* nros_ament_index_prefix(void) {
    return "/nros";
}

static jmp_buf g_fatal_jump;
static bool g_fatal_armed = false;
static char g_fatal_subject[1024];

extern "C" void nros_ament_index_fatal(const char* what, const char* subject) {
    snprintf(g_fatal_subject, sizeof g_fatal_subject, "%s", subject);
    if (!g_fatal_armed) {
        fprintf(stderr, "unexpected fatal: %s: %s\n", what, subject);
        abort();
    }
    g_fatal_armed = false;
    longjmp(g_fatal_jump, 1);
}

// True if `body` reached the fatal path; its subject is in g_fatal_subject.
#define TAKES_FATAL(body)                                                                          \
    ([&]() -> bool {                                                                               \
        g_fatal_subject[0] = '\0';                                                                 \
        g_fatal_armed = true;                                                                      \
        if (setjmp(g_fatal_jump) == 0) {                                                           \
            body;                                                                                  \
            g_fatal_armed = false;                                                                 \
            return false;                                                                          \
        }                                                                                          \
        return true;                                                                               \
    }())

static int g_failures = 0;
#define CHECK(cond)                                                                                \
    do {                                                                                           \
        if (!(cond)) {                                                                             \
            fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);                        \
            ++g_failures;                                                                          \
        }                                                                                          \
    } while (0)

namespace aic = ament_index_cpp;

#if !defined(NROS_TEST_SMALL_CAPACITY)
static void known_answers() {
    // get_package_prefix / get_package_share_directory, every argument form.
    CHECK(std::string(aic::get_package_prefix("pkg_a")) == "/nros");
    CHECK(std::string(aic::get_package_share_directory("pkg_b")) == "/nros/share/pkg_b");
    const std::string name = "autoware_utils_system";
    const std::string dir = aic::get_package_share_directory(name);
    CHECK(dir == "/nros/share/autoware_utils_system");
    const std::string yaml = aic::get_package_share_directory("pkg_a") + "/config/x.yaml";
    CHECK(yaml == "/nros/share/pkg_a/config/x.yaml");
    CHECK(strcmp(aic::get_package_share_directory("pkg_a").c_str(), "/nros/share/pkg_a") == 0);
    CHECK(aic::get_package_share_directory("pkg_a").size() == strlen("/nros/share/pkg_a"));

    // get_packages_with_prefixes: the closure, each with the prefix.
    const std::map<std::string, std::string> pkgs = aic::get_packages_with_prefixes();
    CHECK(pkgs.size() == 3);
    CHECK(pkgs.count("pkg_a") == 1 && pkgs.at("pkg_a") == "/nros");
    CHECK(pkgs.count("autoware_utils_system") == 1);
    CHECK(aic::get_packages_with_prefixes().count("pkg_b") == 1);
    CHECK(aic::get_packages_with_prefixes().count("nope") == 0);

    // get_resources: only the asked type; iteration and structured bindings.
    const std::map<std::string, std::string> comps = aic::get_resources("rclcpp_components");
    CHECK(comps.size() == 2 && comps.count("pkg_a") == 1 && comps.count("pkg_b") == 1);
    CHECK(comps.at("pkg_b") == "/nros");
    CHECK(aic::get_resources("parameter_templates").size() == 1);
    CHECK(aic::get_resources("no_such_type").empty());
    CHECK(aic::get_resources("packages").size() == 3);
    int seen = 0;
    for (const auto& kv : aic::get_resources(std::string("rclcpp_components"))) {
        CHECK(strcmp(kv.second, "/nros") == 0);
        ++seen;
    }
    CHECK(seen == 2);
    for (auto& [res, prefix] : aic::get_resources("parameter_templates")) {
        CHECK(strcmp(res, "pkg_b") == 0 && strcmp(prefix, "/nros") == 0);
    }

    // get_resource: content and prefix; false leaves both untouched.
    std::string content = "untouched";
    std::string prefix = "untouched";
    CHECK(aic::get_resource("rclcpp_components", "pkg_b", content, &prefix));
    CHECK(content == "pkg_b::Listener;lib/liblistener.so\n" && prefix == "/nros");
    CHECK(aic::get_resource("packages", std::string("pkg_a"), content));
    CHECK(content.empty());
    content = "untouched";
    prefix = "untouched";
    CHECK(!aic::get_resource("rclcpp_components", "autoware_utils_system", content, &prefix));
    CHECK(!aic::get_resource("packages", "nope", content, &prefix));
    CHECK(content == "untouched" && prefix == "untouched");

    // has_resource, with and without the prefix.
    CHECK(aic::has_resource("packages", "pkg_b"));
    CHECK(!aic::has_resource("packages", "nope"));
    CHECK(aic::has_resource(std::string("parameter_templates"), "pkg_b", &prefix));
    CHECK(prefix == "/nros");
    prefix = "untouched";
    CHECK(!aic::has_resource("parameter_templates", "pkg_a", &prefix));
    CHECK(prefix == "untouched");

    // get_search_paths: one entry, the prefix.
    const std::list<std::string> paths = aic::get_search_paths();
    CHECK(paths.size() == 1 && paths.front() == "/nros");
    int n = 0;
    for (auto& p : aic::get_search_paths()) {
        CHECK(strcmp(p, "/nros") == 0);
        ++n;
    }
    CHECK(n == 1);

#if defined(__cpp_exceptions)
    // The upstream spellings, as call_sites writes them.
    CHECK(call_sites::config_path("pkg_b") == "/nros/share/pkg_b/config/params.yaml");
    CHECK(call_sites::inline_config_path() == "/nros/share/pkg_a/config/x.yaml");
    CHECK(call_sites::joined_path(std::string("/meshes/m.stl")) ==
          "/nros/share/pkg_a/meshes/m.stl");
    CHECK(!call_sites::open_in_share());
    CHECK(call_sites::prefix_of("pkg_b") == "/nros");
    CHECK(call_sites::packages().size() == 3);
    CHECK(call_sites::resources("rclcpp_components").size() == 2);
    CHECK(call_sites::search_paths() == std::list<std::string>{"/nros"});
    std::string c;
    std::string p;
    CHECK(call_sites::resource("rclcpp_components", "pkg_a", c, &p));
    CHECK(c == "pkg_a::Talker;lib/libtalker.so\n" && p == "/nros");
    CHECK(call_sites::resource_no_prefix("packages", "pkg_b", c) && c.empty());
    CHECK(call_sites::has("packages", "pkg_a") && !call_sites::has("packages", "x"));
    CHECK(call_sites::has_with_prefix("rclcpp_components", "pkg_b", p) && p == "/nros");

    // The miss: upstream's type, base and message.
    CHECK(call_sites::share_or_message("nope") ==
          "not found: package 'nope' not found, searching: [/nros]");
    CHECK(call_sites::missing_is_out_of_range("nope"));
    try {
        (void)aic::get_package_share_directory(std::string("not_declared"));
        CHECK(false);
    } catch (const aic::PackageNotFoundError& e) {
        CHECK(std::string(e.package_name) == "not_declared");
        CHECK(e.package_name.size() == strlen("not_declared"));
    }
    // An empty resource type or name is upstream's std::runtime_error.
    bool threw = false;
    try {
        (void)aic::has_resource("", "pkg_a");
    } catch (const std::runtime_error& e) {
        threw = strcmp(e.what(),
                       "ament_index_cpp::has_resource() resource type must not be empty") == 0;
    }
    CHECK(threw);
    threw = false;
    try {
        (void)aic::get_resources("");
    } catch (const std::runtime_error&) {
        threw = true;
    }
    CHECK(threw);
    // A very long unknown name is kept, truncated, only in the diagnostic.
    try {
        (void)aic::get_package_prefix(std::string(400, 'x'));
        CHECK(false);
    } catch (const aic::PackageNotFoundError& e) {
        CHECK(e.package_name.size() == 255);
        CHECK(std::string(e.package_name).substr(252) == "...");
    }
#else
    // Without exceptions every miss is the fatal path, naming the subject.
    CHECK(TAKES_FATAL((void)aic::get_package_share_directory("nope")));
    CHECK(strcmp(g_fatal_subject, "nope") == 0);
    CHECK(TAKES_FATAL((void)aic::get_package_prefix(std::string("not_declared"))));
    CHECK(strcmp(g_fatal_subject, "not_declared") == 0);
    std::string out;
    CHECK(TAKES_FATAL((void)aic::get_resource("packages", "", out)));
    CHECK(TAKES_FATAL((void)aic::get_resources("")));
    // A found package is not the fatal path.
    CHECK(!TAKES_FATAL((void)aic::get_package_share_directory("pkg_a")));
#endif
}
#else
// NROS_AMENT_INDEX_PATH_CAPACITY is small here: 32 bytes, 31 characters.
static void capacity_is_fatal_never_truncated() {
    // "/nros/share/pkg_a" is 17 characters; 13 more fit, 14 fill it exactly,
    // and 15 overflow.
    std::string exact;
    CHECK(!TAKES_FATAL(exact = aic::get_package_share_directory("pkg_a") + "/config/ab.ya"));
    CHECK(exact == "/nros/share/pkg_a/config/ab.ya");
    CHECK(!TAKES_FATAL(exact = aic::get_package_share_directory("pkg_a") + "/config/ab.yam"));
    CHECK(exact.size() == 31);
    CHECK(TAKES_FATAL(exact = aic::get_package_share_directory("pkg_a") + "/config/ab.yaml"));
    CHECK(strcmp(g_fatal_subject, "/nros/share/pkg_a") == 0);
    CHECK(exact.size() == 31);
    // The share directory itself can be the overflow.
    CHECK(TAKES_FATAL((void)aic::get_package_share_directory("autoware_utils_system")));
}
#endif

int main() {
#if !defined(NROS_TEST_SMALL_CAPACITY)
    known_answers();
#else
    capacity_is_fatal_never_truncated();
#endif
    if (g_failures != 0) {
        fprintf(stderr, "ament_index_cpp_port_runtime: %d check(s) failed\n", g_failures);
        return 1;
    }
    return 0;
}

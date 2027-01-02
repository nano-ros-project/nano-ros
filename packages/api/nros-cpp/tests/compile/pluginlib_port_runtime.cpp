// GitHub #8297 (RFC-0164 W1) -- nano-ros's pluginlib and class_loader, RUN
// against a fixed plugin table: every upstream call site in
// pluginlib_upstream_call_sites.hpp creates the plugin it names and answers
// the known value, and every miss is loud (upstream's exception with
// upstream's message, or the fatal path), never a null pointer.
//
// `just check cpp` builds this twice: with exceptions, and with
// -fno-exceptions, where a miss takes nros_plugin_fatal. The test's
// nros_plugin_fatal records the call and longjmps back, so the fatal path is
// observable.
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <string>
#include <vector>

#include "pluginlib_upstream_call_sites.hpp"

// ---- the fixed table, as the generated entry would write it ----------------

namespace other {
// A base whose strings a row claims, to pin that the C++ base decides.
class Impostor {
  public:
    virtual ~Impostor() {}
};
} // namespace other

using namespace nros_plugin_detail;

static const Row k_rows[] = {
    {"polygon_plugins/square", "polygon_plugins::Square", "polygon_base::RegularPolygon",
     "polygon_plugins", "polygon_base", "A square.", "polygon_plugins",
     "/nros/share/polygon_plugins/plugins.xml", base_tag<polygon_base::RegularPolygon>(),
     &row_construct<polygon_plugins::Square, polygon_base::RegularPolygon>,
     &row_create<polygon_plugins::Square, polygon_base::RegularPolygon>,
     &layout<polygon_plugins::Square, polygon_base::RegularPolygon>},
    {"polygon_plugins/triangle", "polygon_plugins::Triangle", "polygon_base::RegularPolygon",
     "polygon_plugins", "polygon_base", "An equilateral triangle.", "polygon_plugins",
     "/nros/share/polygon_plugins/plugins.xml", base_tag<polygon_base::RegularPolygon>(),
     &row_construct<polygon_plugins::Triangle, polygon_base::RegularPolygon>,
     &row_create<polygon_plugins::Triangle, polygon_base::RegularPolygon>,
     &layout<polygon_plugins::Triangle, polygon_base::RegularPolygon>},
    {"tools/hammer", "tools::Hammer", "tools::Tool", "tools", "tools", "", "tools",
     "/nros/share/tools/plugins.xml", base_tag<tools::Tool>(),
     &row_construct<tools::Hammer, tools::Tool>, &row_create<tools::Hammer, tools::Tool>,
     &layout<tools::Hammer, tools::Tool>},
    // Claims the polygon strings, over another C++ base: no polygon loader
    // may hand it out. Its pointers are never called.
    {"polygon_plugins/impostor", "other::Impostor", "polygon_base::RegularPolygon",
     "polygon_plugins", "polygon_base", "", "polygon_plugins",
     "/nros/share/polygon_plugins/plugins.xml", base_tag<other::Impostor>(), nullptr, nullptr,
     nullptr},
};
static const Table k_table = {k_rows, sizeof k_rows / sizeof k_rows[0]};

const Table* nros_plugin_table() {
    return &k_table;
}

static jmp_buf g_fatal_jump;
static bool g_fatal_armed = false;
static char g_fatal_subject[1024];

void nros_plugin_fatal(const char* what, const char* subject) {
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

static bool near(double a, double b) {
    return a - b < 1e-9 && b - a < 1e-9;
}

static const char k_unknown_message[] =
    "According to the loaded plugin descriptions the class polygon_plugins/hexagon with base "
    "class type polygon_base::RegularPolygon does not exist. Declared types are  "
    "polygon_plugins/square polygon_plugins/triangle";

static void known_answers() {
    using namespace call_sites;
    // Create, by every form, and the plugin computes.
    CHECK(near(shared_area("polygon_plugins/square", 3.0), 9.0));
    CHECK(near(unique_area("polygon_plugins/triangle", 2.0), 4 * 0.4330127018922193));
    CHECK(near(unmanaged_area("polygon_plugins/square", 0.5), 0.25));

    // Lookups, from the table. The impostor row is never this loader's.
    CHECK((declared() ==
           std::vector<std::string>{"polygon_plugins/square", "polygon_plugins/triangle"}));
    CHECK(available("polygon_plugins/square"));
    CHECK(!available("polygon_plugins/hexagon"));
    CHECK(!available("polygon_plugins/impostor"));
    CHECK(name_of("polygon_plugins/square") == "square");
    CHECK(name_of("plain") == "plain");
    CHECK(type_of("polygon_plugins/triangle") == "polygon_plugins::Triangle");
    CHECK(type_of("polygon_plugins/hexagon").empty());
    CHECK(description_of("polygon_plugins/square") == "A square.");
    CHECK(package_of("polygon_plugins/square") == "polygon_plugins");
    CHECK(library_of("polygon_plugins/square") == "polygon_plugins");
    CHECK(manifest_of("polygon_plugins/square") == "/nros/share/polygon_plugins/plugins.xml");
    CHECK(manifest_of("polygon_plugins/hexagon").empty());
    CHECK((libraries() == std::vector<std::string>{"polygon_plugins"}));
    CHECK((manifests() == std::vector<std::string>{"/nros/share/polygon_plugins/plugins.xml"}));
    CHECK(base_type() == "polygon_base::RegularPolygon");
    CHECK(load_then_check("polygon_plugins/square"));
    CHECK(unload("polygon_plugins/square") == 0);

    // The class_loader layer, by target name and by library file.
    CHECK(tool_ids("tools") == 21);
    CHECK(tool_ids("/opt/x/lib/libtools.so") == 21);
    CHECK((tool_classes("tools") == std::vector<std::string>{"tools::Hammer"}));
    CHECK(tool_available("libtools.so", "tools::Hammer"));
    CHECK(!tool_available("tools", "tools::Saw"));
    CHECK(multi_tool_id("tools") == 15);
    CHECK((multi_classes() == std::vector<std::string>{"tools::Hammer"}));

    // A size the pools (RFC-0164 D5) will place by.
    const PluginLayout sq = k_rows[0].layout();
    CHECK(sq.size == sizeof(polygon_plugins::Square));
    CHECK(sq.align == alignof(polygon_plugins::Square));
    alignas(polygon_plugins::Square) unsigned char slot[sizeof(polygon_plugins::Square)];
    auto* placed = static_cast<polygon_base::RegularPolygon*>(k_rows[0].construct(slot));
    placed->initialize(4.0);
    CHECK(near(placed->area(), 16.0));
    placed->~RegularPolygon();
}

#if defined(__cpp_exceptions)
template <class E, class F> static std::string raises(F f) {
    try {
        f();
    } catch (const E& e) {
        return e.what();
    } catch (...) {
        return "<another exception>";
    }
    return "<no exception>";
}

static void misses_throw() {
    using namespace call_sites;
    // Upstream's exception and message, on every creating form.
    CHECK(raises<pluginlib::LibraryLoadException>(
              [] { shared_area("polygon_plugins/hexagon", 1.0); }) == k_unknown_message);
    CHECK(raises<pluginlib::LibraryLoadException>(
              [] { unique_area("polygon_plugins/hexagon", 1.0); }) == k_unknown_message);
    CHECK(raises<pluginlib::LibraryLoadException>(
              [] { unmanaged_area("polygon_plugins/hexagon", 1.0); }) == k_unknown_message);
    CHECK(raises<pluginlib::LibraryLoadException>(
              [] { load_then_check("polygon_plugins/hexagon"); }) == k_unknown_message);
    CHECK(raises<pluginlib::LibraryUnloadException>([] { unload("polygon_plugins/hexagon"); }) ==
          k_unknown_message);
    CHECK(raises<pluginlib::LibraryLoadException>([] { library_of("polygon_plugins/hexagon"); }) ==
          "Could not find library corresponding to plugin polygon_plugins/hexagon. Make sure the "
          "plugin description XML file has the correct name of the library.");
    // A row with the loader's strings over another C++ base says so.
    const std::string impostor =
        raises<pluginlib::PluginlibException>([] { unique_area("polygon_plugins/impostor", 1.0); });
    CHECK(impostor.find("over a different C++ base class") != std::string::npos);
    // Plugin description files are not read.
    CHECK(raises<pluginlib::ClassLoaderException>([] {
              pluginlib::ClassLoader<call_sites::Polygon> l(
                  "polygon_base", "polygon_base::RegularPolygon", "plugin", {"/x/plugins.xml"});
          }).find("reads no plugin description files") != std::string::npos);
    // class_loader's messages.
    CHECK(raises<class_loader::CreateClassException>([] {
              class_loader::ClassLoader l("tools");
              l.createUnmanagedInstance<tools::Tool>("tools::Saw");
          }) == "Could not create instance of type tools::Saw");
    CHECK(raises<class_loader::LibraryLoadException>([] {
              class_loader::ClassLoader l("saws");
          }).find("Could not load library saws") == 0);
    CHECK(raises<class_loader::CreateClassException>([] {
              class_loader::MultiLibraryClassLoader l(false);
              l.createInstance<tools::Tool>("tools::Saw");
          }) == "MultiLibraryClassLoader: Could not create object of class type tools::Saw as no "
                "factory exists for it. Make sure that the library exists and was explicitly "
                "loaded through MultiLibraryClassLoader::loadLibrary()");
    CHECK(raises<class_loader::NoClassLoaderExistsException>([] {
              class_loader::MultiLibraryClassLoader l(false);
              l.createInstance<tools::Tool>("tools::Hammer", "saws");
          }) == "Could not create instance as there is no ClassLoader in MultiLibraryClassLoader "
                "bound to library saws Ensure you called MultiLibraryClassLoader::loadLibrary()");
}
#else
static void misses_take_the_fatal_path() {
    using namespace call_sites;
    CHECK(TAKES_FATAL(shared_area("polygon_plugins/hexagon", 1.0)));
    CHECK(strcmp(g_fatal_subject, k_unknown_message) == 0);
    CHECK(TAKES_FATAL(unique_area("polygon_plugins/hexagon", 1.0)));
    CHECK(TAKES_FATAL(unmanaged_area("polygon_plugins/hexagon", 1.0)));
    CHECK(TAKES_FATAL(load_then_check("polygon_plugins/hexagon")));
    CHECK(TAKES_FATAL(unload("polygon_plugins/hexagon")));
    CHECK(TAKES_FATAL(unique_area("polygon_plugins/impostor", 1.0)));
    CHECK(strstr(g_fatal_subject, "over a different C++ base class") != nullptr);
    CHECK(TAKES_FATAL(library_of("polygon_plugins/hexagon")));
    CHECK(TAKES_FATAL(tool_ids("saws")));
    CHECK(strncmp(g_fatal_subject, "Could not load library saws", 27) == 0);
    CHECK(TAKES_FATAL([] {
        class_loader::MultiLibraryClassLoader l(false);
        l.createInstance<tools::Tool>("tools::Saw");
    }()));
    // A name past the capacity is never truncated.
    const std::string long_name(NROS_PLUGIN_NAME_CAPACITY, 'x');
    CHECK(TAKES_FATAL([&long_name] { class_loader::ClassLoader l(long_name); }()));
    CHECK(strcmp(g_fatal_subject, long_name.c_str()) == 0);
}
#endif

int main() {
    known_answers();
#if defined(__cpp_exceptions)
    misses_throw();
#else
    misses_take_the_fatal_path();
#endif
    if (g_failures != 0) {
        fprintf(stderr, "pluginlib_port_runtime: %d failure(s)\n", g_failures);
        return 1;
    }
    printf("pluginlib_port_runtime: ok\n");
    return 0;
}

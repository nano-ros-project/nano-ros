// GitHub #8297 (RFC-0164 W1) -- nano-ros's pluginlib and class_loader, parsed
// for a freestanding target: `just check cpp` compiles this `-ffreestanding`,
// and `-nostdinc++` against each minimal libcpp shim, with -fno-exceptions,
// -fno-rtti and -Werror. Upstream's headers fail there on <string>, <map>
// and <functional>. A plugin is registered with and without the trailing
// semicolon, and every freestanding member is called with a `const char*` and
// with a user string type that has `c_str()`. `pluginlib_port_runtime.cpp`
// checks values.
#include <stddef.h>
#include <string.h>

#include <class_loader/class_loader.hpp>
#include <class_loader/multi_library_class_loader.hpp>
#include <pluginlib/class_list_macros.hpp>
#include <pluginlib/class_loader.hpp>

namespace probe_base {
class Filter {
  public:
    virtual ~Filter() {}
    virtual int apply(int x) = 0;
};
} // namespace probe_base

namespace probe_plugins {
class Doubler : public probe_base::Filter {
  public:
    int apply(int x) override { return 2 * x; }
};
class Negator : public probe_base::Filter {
  public:
    int apply(int x) override { return -x; }
};
} // namespace probe_plugins

PLUGINLIB_EXPORT_CLASS(probe_plugins::Doubler, probe_base::Filter)
CLASS_LOADER_REGISTER_CLASS(probe_plugins::Negator, probe_base::Filter);

namespace {

class Text {
  public:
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

// The rows a generated entry writes, over these two classes.
static const nros_plugin_detail::Row k_probe_rows[] = {
    {"probe_plugins/doubler", "probe_plugins::Doubler", "probe_base::Filter", "probe_plugins",
     "probe_base", "", "probe_plugins", "/nros/share/probe_plugins/plugins.xml",
     nros_plugin_detail::base_tag<probe_base::Filter>(),
     &nros_plugin_detail::row_construct<probe_plugins::Doubler, probe_base::Filter>,
     &nros_plugin_detail::row_create<probe_plugins::Doubler, probe_base::Filter>,
     &nros_plugin_detail::layout<probe_plugins::Doubler, probe_base::Filter>},
};

int nros_pluginlib_freestanding_probe() {
    pluginlib::ClassLoader<probe_base::Filter> loader("probe_base", "probe_base::Filter");
    pluginlib::UniquePtr<probe_base::Filter> a =
        loader.createUniqueInstance("probe_plugins/doubler");
    const Text name("probe_plugins/doubler", 21);
    pluginlib::UniquePtr<probe_base::Filter> b = loader.createUniqueInstance(name);
    probe_base::Filter* c = loader.createUnmanagedInstance(name);
    int sum = a->apply(1) + b->apply(2) + c->apply(3);
    delete c;
    sum += loader.isClassAvailable(name) ? 1 : 0;
    sum += loader.isClassLoaded("probe_plugins/doubler") ? 1 : 0;
    loader.loadLibraryForClass(name);
    loader.refreshDeclaredClasses();
    sum += loader.unloadLibraryForClass("probe_plugins/doubler");

    class_loader::ClassLoader cl("probe_plugins");
    class_loader::ClassLoader::UniquePtr<probe_base::Filter> d =
        cl.createUniqueInstance<probe_base::Filter>("probe_plugins::Negator");
    sum += d->apply(4) + (cl.isClassAvailable<probe_base::Filter>(Text("x", 1)) ? 1 : 0);
    sum += cl.isLibraryLoaded() ? 1 : 0;

    class_loader::MultiLibraryClassLoader ml(false);
    ml.loadLibrary("probe_plugins");
    probe_base::Filter* e =
        ml.createUnmanagedInstance<probe_base::Filter>("probe_plugins::Negator");
    sum += e->apply(5) + (ml.isLibraryAvailable("probe_plugins") ? 1 : 0);
    delete e;

    const nros_plugin_detail::PluginLayout l = k_probe_rows[0].layout();
    return sum + static_cast<int>(l.size);
}

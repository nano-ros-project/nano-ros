// GitHub #8297 (RFC-0164 W1) -- pluginlib and class_loader as upstream code
// calls them: the pluginlib tutorial's polygon plugins, exported with and
// without the trailing semicolon, a class_loader-only plugin, and one call of
// every member a port uses. Nothing here names nano-ros: it compiles against
// ROS Humble's own headers too (pluginlib 5.1.5, class_loader 2.2.0).
// `pluginlib_port_runtime.cpp` runs it against a fixed plugin table.
#ifndef NROS_TEST_PLUGINLIB_UPSTREAM_CALL_SITES_HPP
#define NROS_TEST_PLUGINLIB_UPSTREAM_CALL_SITES_HPP

#include <memory>
#include <string>
#include <vector>

#include <class_loader/class_loader.hpp>
#include <class_loader/multi_library_class_loader.hpp>
#include <pluginlib/class_list_macros.hpp>
#include <pluginlib/class_loader.hpp>

namespace polygon_base {
class RegularPolygon {
  public:
    virtual void initialize(double side_length) = 0;
    virtual double area() = 0;
    virtual ~RegularPolygon() {}

  protected:
    RegularPolygon() {}
};
} // namespace polygon_base

namespace polygon_plugins {
class Square : public polygon_base::RegularPolygon {
  public:
    void initialize(double side_length) override { side_length_ = side_length; }
    double area() override { return side_length_ * side_length_; }

  private:
    double side_length_ = 0.0;
};

class Triangle : public polygon_base::RegularPolygon {
  public:
    void initialize(double side_length) override { side_length_ = side_length; }
    // sqrt(3) / 4, the area of a unit equilateral triangle.
    double area() override { return 0.4330127018922193 * side_length_ * side_length_; }

  private:
    double side_length_ = 0.0;
};
} // namespace polygon_plugins

PLUGINLIB_EXPORT_CLASS(polygon_plugins::Square, polygon_base::RegularPolygon)
PLUGINLIB_EXPORT_CLASS(polygon_plugins::Triangle, polygon_base::RegularPolygon);

namespace tools {
class Tool {
  public:
    virtual int id() const = 0;
    virtual ~Tool() {}
};
class Hammer : public Tool {
  public:
    int id() const override { return 7; }
};
} // namespace tools

CLASS_LOADER_REGISTER_CLASS(tools::Hammer, tools::Tool)

namespace call_sites {

using Polygon = polygon_base::RegularPolygon;

inline pluginlib::ClassLoader<Polygon>& polygon_loader() {
    static pluginlib::ClassLoader<Polygon> loader("polygon_base", "polygon_base::RegularPolygon");
    return loader;
}

inline double shared_area(const std::string& lookup_name, double side) {
    std::shared_ptr<Polygon> p = polygon_loader().createSharedInstance(lookup_name);
    p->initialize(side);
    return p->area();
}

inline double unique_area(const std::string& lookup_name, double side) {
    pluginlib::UniquePtr<Polygon> p = polygon_loader().createUniqueInstance(lookup_name);
    p->initialize(side);
    return p->area();
}

inline double unmanaged_area(const std::string& lookup_name, double side) {
    Polygon* p = polygon_loader().createUnmanagedInstance(lookup_name);
    p->initialize(side);
    const double a = p->area();
    delete p;
    return a;
}

inline std::vector<std::string> declared() {
    return polygon_loader().getDeclaredClasses();
}

inline bool available(const std::string& lookup_name) {
    return polygon_loader().isClassAvailable(lookup_name);
}

inline std::string name_of(const std::string& lookup_name) {
    return polygon_loader().getName(lookup_name);
}

inline std::string type_of(const std::string& lookup_name) {
    return polygon_loader().getClassType(lookup_name);
}

inline std::string description_of(const std::string& lookup_name) {
    return polygon_loader().getClassDescription(lookup_name);
}

inline std::string package_of(const std::string& lookup_name) {
    return polygon_loader().getClassPackage(lookup_name);
}

inline std::string library_of(const std::string& lookup_name) {
    return polygon_loader().getClassLibraryPath(lookup_name);
}

inline std::string manifest_of(const std::string& lookup_name) {
    return polygon_loader().getPluginManifestPath(lookup_name);
}

inline std::vector<std::string> libraries() {
    return polygon_loader().getRegisteredLibraries();
}

inline std::vector<std::string> manifests() {
    return polygon_loader().getPluginXmlPaths();
}

inline std::string base_type() {
    return polygon_loader().getBaseClassType();
}

inline bool load_then_check(const std::string& lookup_name) {
    polygon_loader().loadLibraryForClass(lookup_name);
    polygon_loader().refreshDeclaredClasses();
    return polygon_loader().isClassLoaded(lookup_name);
}

inline int unload(const std::string& lookup_name) {
    return polygon_loader().unloadLibraryForClass(lookup_name);
}

// The class_loader layer, keyed by class name.
inline int tool_ids(const std::string& library_path) {
    class_loader::ClassLoader loader(library_path);
    std::shared_ptr<tools::Tool> shared = loader.createInstance<tools::Tool>("tools::Hammer");
    class_loader::ClassLoader::UniquePtr<tools::Tool> unique =
        loader.createUniqueInstance<tools::Tool>("tools::Hammer");
    tools::Tool* raw = loader.createUnmanagedInstance<tools::Tool>("tools::Hammer");
    const int sum = shared->id() + unique->id() + raw->id();
    delete raw;
    return sum;
}

inline std::vector<std::string> tool_classes(const std::string& library_path) {
    class_loader::ClassLoader loader(library_path);
    return loader.getAvailableClasses<tools::Tool>();
}

inline bool tool_available(const std::string& library_path, const std::string& class_name) {
    class_loader::ClassLoader loader(library_path);
    return loader.isClassAvailable<tools::Tool>(class_name) && loader.isLibraryLoaded();
}

inline int multi_tool_id(const std::string& library_path) {
    class_loader::MultiLibraryClassLoader loader(false);
    loader.loadLibrary(library_path);
    std::shared_ptr<tools::Tool> a = loader.createInstance<tools::Tool>("tools::Hammer");
    class_loader::ClassLoader::UniquePtr<tools::Tool> b =
        loader.createUniqueInstance<tools::Tool>("tools::Hammer", library_path);
    return a->id() + b->id() + (loader.isClassAvailable<tools::Tool>("tools::Hammer") ? 1 : 0);
}

inline std::vector<std::string> multi_classes() {
    class_loader::MultiLibraryClassLoader loader(false);
    return loader.getAvailableClasses<tools::Tool>();
}

} // namespace call_sites

#endif // NROS_TEST_PLUGINLIB_UPSTREAM_CALL_SITES_HPP

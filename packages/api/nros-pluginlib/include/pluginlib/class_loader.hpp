/*
 * Copyright (c) 2009, Willow Garage, Inc.
 * All rights reserved.
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted provided that the following conditions are met:
 *
 *     * Redistributions of source code must retain the above copyright
 *       notice, this list of conditions and the following disclaimer.
 *     * Redistributions in binary form must reproduce the above copyright
 *       notice, this list of conditions and the following disclaimer in the
 *       documentation and/or other materials provided with the distribution.
 *     * Neither the name of the Willow Garage, Inc. nor the names of its
 *       contributors may be used to endorse or promote products derived from
 *       this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
 * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
 * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
 * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
 * SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
 * INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
 * CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
 * ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
 * POSSIBILITY OF SUCH DAMAGE.
 */

// nano-ros stand-in for pluginlib 5.1.5's class_loader.hpp:
// `pluginlib::ClassLoader<T>` with upstream's members and messages, answered
// from the image's plugin table (`class_loader/nros_plugin.hpp`) instead of
// the plugin description files and `dlopen`. Every plugin the image can create
// is linked in at build time, so:
//
// - the constructor selects the rows whose base package and base class are
//   the two it is given, and whose C++ base is `T`; a non-default
//   `attrib_name`, or any `plugin_xml_paths`, is refused (there are no files
//   to read);
// - `isClassLoaded` is `isClassAvailable`, `loadLibraryForClass` checks only
//   that the name is linked, and `unloadLibraryForClass` and
//   `refreshDeclaredClasses` change nothing;
// - `getClassLibraryPath` names the library target, and
//   `getPluginManifestPath` the description file's path under the image's
//   share prefix; no call opens either;
// - an unknown name raises upstream's exception with upstream's message, or
//   takes nros_plugin_fatal with it where exceptions are off. It never
//   returns null.
//
// Where the surface has std::string and std::vector the members take and
// return them, exactly as upstream declares them. A freestanding build gets
// the creating members and the queries that return a bool, over any string
// argument (a `const char*` or anything with `c_str()`).
#ifndef PLUGINLIB__CLASS_LOADER_HPP_
#define PLUGINLIB__CLASS_LOADER_HPP_

#include "class_loader/class_loader.hpp"
#include "class_loader/multi_library_class_loader.hpp"
#include "pluginlib/class_desc.hpp"
#include "pluginlib/class_loader_base.hpp"
#include "pluginlib/exceptions.hpp"

#if defined(NROS_CPP_STD) || (defined(__STDC_HOSTED__) && __STDC_HOSTED__ && __has_include(<map>))
#include <map>
#define NROS_PLUGINLIB_HAS_MAP NROS_PLUGINLIB_HAS_BASE
#else
#define NROS_PLUGINLIB_HAS_MAP 0
#endif

namespace pluginlib {

template <typename T> using UniquePtr = class_loader::ClassLoader::UniquePtr<T>;

template <class T>
class ClassLoader
#if NROS_PLUGINLIB_HAS_BASE
    : public ClassLoaderBase
#endif
{
  public:
#if NROS_PLUGINLIB_HAS_MAP
    typedef typename std::map<std::string, ClassDesc>::iterator ClassMapIterator;
#endif

#if NROS_PLUGINLIB_HAS_BASE
    ClassLoader(std::string package, std::string base_class,
                std::string attrib_name = std::string("plugin"),
                std::vector<std::string> plugin_xml_paths = std::vector<std::string>())
        : package_(package.c_str()), base_class_(base_class.c_str()) {
        if (attrib_name != "plugin" || !plugin_xml_paths.empty()) {
            ::nros_plugin_detail::Message m;
            m << "pluginlib::ClassLoader for " << base_class.c_str()
              << ": this image links its plugins at build time and reads no plugin "
                 "description files, so attrib_name must be \"plugin\" and "
                 "plugin_xml_paths empty";
            NROS_PLUGIN_RAISE(ClassLoaderException, "pluginlib::ClassLoader", m);
        }
    }
#else
    template <class S1, class S2>
    ClassLoader(const S1& package, const S2& base_class)
        : package_(::nros_plugin_detail::cstr(package)),
          base_class_(::nros_plugin_detail::cstr(base_class)) {}
#endif

    ~ClassLoader() {}

#if NROS_PLUGINLIB_HAS_BASE
#if NROS_PLUGIN_HAS_HEAP
    [[deprecated]] T* createClassInstance(const std::string& lookup_name, bool auto_load = true) {
        (void)auto_load;
        return createUnmanagedInstance(lookup_name);
    }
#if NROS_PLUGIN_HAS_MEMORY
    std::shared_ptr<T> createSharedInstance(const std::string& lookup_name) {
        return createUniqueInstance(lookup_name);
    }
#endif
    UniquePtr<T> createUniqueInstance(const std::string& lookup_name) {
        return UniquePtr<T>(createRaw(lookup_name.c_str()), &::nros_plugin_detail::destroy_heap<T>);
    }
    T* createUnmanagedInstance(const std::string& lookup_name) {
        return createRaw(lookup_name.c_str());
    }
#endif

    std::vector<std::string> getPluginXmlPaths() override {
        std::vector<std::string> out;
        each([&out](const ::nros_plugin_detail::Row& r) { add_unique(out, r.manifest); });
        return out;
    }

    std::vector<std::string> getDeclaredClasses() override {
        std::vector<std::string> out;
        each([&out](const ::nros_plugin_detail::Row& r) { out.push_back(r.lookup_name); });
        return out;
    }

    std::string getName(const std::string& lookup_name) override {
        const size_t at = lookup_name.find_last_of("/:");
        return at == std::string::npos ? lookup_name : lookup_name.substr(at + 1);
    }

    std::string getBaseClassType() const override { return base_class_.c_str(); }

    std::string getClassType(const std::string& lookup_name) override {
        const ::nros_plugin_detail::Row* r = row(lookup_name.c_str());
        return r != nullptr ? r->type : "";
    }

    std::string getClassDescription(const std::string& lookup_name) override {
        const ::nros_plugin_detail::Row* r = row(lookup_name.c_str());
        return r != nullptr ? r->description : "";
    }

    std::string getClassLibraryPath(const std::string& lookup_name) override {
        const ::nros_plugin_detail::Row* r = row(lookup_name.c_str());
        if (r == nullptr) {
            ::nros_plugin_detail::Message m;
            m << "Could not find library corresponding to plugin " << lookup_name.c_str()
              << ". Make sure the plugin description XML file has the correct name of the "
                 "library.";
            NROS_PLUGIN_RAISE(LibraryLoadException, "pluginlib::ClassLoader::getClassLibraryPath",
                              m);
        }
        return r->library;
    }

    std::string getClassPackage(const std::string& lookup_name) override {
        const ::nros_plugin_detail::Row* r = row(lookup_name.c_str());
        return r != nullptr ? r->package : "";
    }

    std::string getPluginManifestPath(const std::string& lookup_name) override {
        const ::nros_plugin_detail::Row* r = row(lookup_name.c_str());
        return r != nullptr ? r->manifest : "";
    }

    std::vector<std::string> getRegisteredLibraries() override {
        std::vector<std::string> out;
        each([&out](const ::nros_plugin_detail::Row& r) { add_unique(out, r.library); });
        return out;
    }

    bool isClassLoaded(const std::string& lookup_name) override {
        return row(lookup_name.c_str()) != nullptr;
    }

    bool isClassAvailable(const std::string& lookup_name) override {
        return row(lookup_name.c_str()) != nullptr;
    }

    void loadLibraryForClass(const std::string& lookup_name) override {
        require(lookup_name.c_str(), "pluginlib::ClassLoader::loadLibraryForClass");
    }

    void refreshDeclaredClasses() override {}

    int unloadLibraryForClass(const std::string& lookup_name) override {
        if (row(lookup_name.c_str()) == nullptr) {
            ::nros_plugin_detail::Message m;
            unknown(m, lookup_name.c_str());
            NROS_PLUGIN_RAISE(LibraryUnloadException,
                              "pluginlib::ClassLoader::unloadLibraryForClass", m);
        }
        return 0;
    }
#else
    // Freestanding: the creating members and the bool queries, over any
    // string argument.
#if NROS_PLUGIN_HAS_HEAP
    template <class S> UniquePtr<T> createUniqueInstance(const S& lookup_name) {
        return UniquePtr<T>(createRaw(::nros_plugin_detail::cstr(lookup_name)),
                            &::nros_plugin_detail::destroy_heap<T>);
    }
    template <class S> T* createUnmanagedInstance(const S& lookup_name) {
        return createRaw(::nros_plugin_detail::cstr(lookup_name));
    }
#endif
    template <class S> bool isClassAvailable(const S& lookup_name) {
        return row(::nros_plugin_detail::cstr(lookup_name)) != nullptr;
    }
    template <class S> bool isClassLoaded(const S& lookup_name) {
        return isClassAvailable(lookup_name);
    }
    template <class S> void loadLibraryForClass(const S& lookup_name) {
        require(::nros_plugin_detail::cstr(lookup_name),
                "pluginlib::ClassLoader::loadLibraryForClass");
    }
    void refreshDeclaredClasses() {}
    template <class S> int unloadLibraryForClass(const S& lookup_name) {
        loadLibraryForClass(lookup_name);
        return 0;
    }
#endif

  private:
    ::nros_plugin_detail::Filter filter() const {
        return ::nros_plugin_detail::Filter{package_.c_str(), base_class_.c_str(), nullptr,
                                            ::nros_plugin_detail::base_tag<T>()};
    }

    const ::nros_plugin_detail::Row* row(const char* lookup_name) const {
        return ::nros_plugin_detail::find(filter(), lookup_name, true);
    }

    template <class F> void each(F f) const {
        const ::nros_plugin_detail::Table& t = ::nros_plugin_detail::table();
        const ::nros_plugin_detail::Filter flt = filter();
        for (size_t i = 0; i < t.count; ++i) {
            if (::nros_plugin_detail::admits(flt, t.rows[i])) {
                f(t.rows[i]);
            }
        }
    }

#if NROS_PLUGINLIB_HAS_BASE
    static void add_unique(std::vector<std::string>& out, const char* s) {
        for (const std::string& have : out) {
            if (have == s) {
                return;
            }
        }
        out.push_back(s);
    }
#endif

    /// Upstream's getErrorStringForUnknownClass, and, when the strings name a
    /// linked plugin of another C++ base, why it is not this loader's.
    void unknown(::nros_plugin_detail::Message& m, const char* lookup_name) const {
        m << "According to the loaded plugin descriptions the class " << lookup_name
          << " with base class type " << base_class_.c_str()
          << " does not exist. Declared types are ";
        ::nros_plugin_detail::append_declared(m, filter(), true);
        if (::nros_plugin_detail::find_by_strings(filter(), lookup_name, true) != nullptr) {
            m << " (" << lookup_name
              << " is linked with those strings, over a different C++ base class than this "
                 "loader's)";
        }
    }

    const ::nros_plugin_detail::Row* require(const char* lookup_name, const char* what) const {
        const ::nros_plugin_detail::Row* r = row(lookup_name);
        if (r == nullptr) {
            ::nros_plugin_detail::Message m;
            unknown(m, lookup_name);
            NROS_PLUGIN_RAISE(LibraryLoadException, what, m);
        }
        return r;
    }

#if NROS_PLUGIN_HAS_HEAP
    T* createRaw(const char* lookup_name) {
        const ::nros_plugin_detail::Row* r =
            require(lookup_name, "pluginlib::ClassLoader::createInstance");
        if (r->create == nullptr) {
            ::nros_plugin_detail::Message m;
            m << "Could not create instance of type " << r->type
              << ": the image has no heap, and the plugin is created from its pool";
            NROS_PLUGIN_RAISE(CreateClassException, "pluginlib::ClassLoader::createInstance", m);
        }
        return static_cast<T*>(r->create());
    }
#endif

    ::nros_plugin_detail::Name package_;
    ::nros_plugin_detail::Name base_class_;
};

} // namespace pluginlib

#endif // PLUGINLIB__CLASS_LOADER_HPP_

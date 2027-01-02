/*
 * Software License Agreement (BSD License)
 *
 * Copyright (c) 2012, Willow Garage, Inc.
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
 *     * Neither the name of the copyright holders nor the names of its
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

// nano-ros stand-in for class_loader 2.2.0's multi_library_class_loader.hpp:
// `class_loader::MultiLibraryClassLoader`, answered from the image's
// plugin table. Every library the image links is loaded from the start, so a
// class is found whether or not `loadLibrary` named its library;
// `loadLibrary` checks that the image links the library, and `unloadLibrary`
// unloads nothing. Misses carry upstream's messages.
#ifndef CLASS_LOADER__MULTI_LIBRARY_CLASS_LOADER_HPP_
#define CLASS_LOADER__MULTI_LIBRARY_CLASS_LOADER_HPP_

#include "class_loader/class_loader.hpp"

namespace class_loader {

class MultiLibraryClassLoader {
  public:
    explicit MultiLibraryClassLoader(bool enable_ondemand_loadunload)
        : ondemand_(enable_ondemand_loadunload) {}
    virtual ~MultiLibraryClassLoader() {}

#if NROS_PLUGIN_HAS_HEAP && NROS_PLUGIN_HAS_MEMORY
    template <class Base, class S> std::shared_ptr<Base> createInstance(const S& class_name) {
        return std::shared_ptr<Base>(
            createRaw<Base>(::nros_plugin_detail::cstr(class_name), nullptr, Miss::Factory),
            &::nros_plugin_detail::destroy_heap<Base>);
    }
    template <class Base, class S1, class S2>
    std::shared_ptr<Base> createInstance(const S1& class_name, const S2& library_path) {
        return std::shared_ptr<Base>(createRaw<Base>(::nros_plugin_detail::cstr(class_name),
                                                     ::nros_plugin_detail::cstr(library_path),
                                                     Miss::Factory),
                                     &::nros_plugin_detail::destroy_heap<Base>);
    }
#endif

#if NROS_PLUGIN_HAS_HEAP
    template <class Base, class S>
    ClassLoader::UniquePtr<Base> createUniqueInstance(const S& class_name) {
        return ClassLoader::UniquePtr<Base>(
            createRaw<Base>(::nros_plugin_detail::cstr(class_name), nullptr, Miss::Factory),
            &::nros_plugin_detail::destroy_heap<Base>);
    }
    template <class Base, class S1, class S2>
    ClassLoader::UniquePtr<Base> createUniqueInstance(const S1& class_name,
                                                      const S2& library_path) {
        return ClassLoader::UniquePtr<Base>(
            createRaw<Base>(::nros_plugin_detail::cstr(class_name),
                            ::nros_plugin_detail::cstr(library_path), Miss::Factory),
            &::nros_plugin_detail::destroy_heap<Base>);
    }
    template <class Base, class S> Base* createUnmanagedInstance(const S& class_name) {
        return createRaw<Base>(::nros_plugin_detail::cstr(class_name), nullptr, Miss::Unmanaged);
    }
    template <class Base, class S1, class S2>
    Base* createUnmanagedInstance(const S1& class_name, const S2& library_path) {
        return createRaw<Base>(::nros_plugin_detail::cstr(class_name),
                               ::nros_plugin_detail::cstr(library_path), Miss::Unmanaged);
    }
#endif

    template <class Base, class S> bool isClassAvailable(const S& class_name) const {
        return ::nros_plugin_detail::find(filter<Base>(nullptr),
                                          ::nros_plugin_detail::cstr(class_name),
                                          false) != nullptr;
    }

    template <class S> bool isLibraryAvailable(const S& library_path) const {
        return links(::nros_plugin_detail::cstr(library_path));
    }

#if NROS_PLUGIN_HAS_STRING && NROS_PLUGIN_HAS_VECTOR
    template <class Base> std::vector<std::string> getAvailableClasses() const {
        return classes<Base>(nullptr);
    }

    template <class Base, class S>
    std::vector<std::string> getAvailableClassesForLibrary(const S& library_path) {
        const char* lib = ::nros_plugin_detail::cstr(library_path);
        if (!links(lib)) {
            ::nros_plugin_detail::Message m;
            m << "There is no ClassLoader in MultiLibraryClassLoader bound to library " << lib
              << " Ensure you called MultiLibraryClassLoader::loadLibrary()";
            NROS_PLUGIN_RAISE(NoClassLoaderExistsException,
                              "class_loader::MultiLibraryClassLoader::getAvailableClassesForLibrary",
                              m);
        }
        return classes<Base>(lib);
    }

    /// The libraries the image links.
    std::vector<std::string> getRegisteredLibraries() const {
        std::vector<std::string> out;
        const ::nros_plugin_detail::Table& t = ::nros_plugin_detail::table();
        for (size_t i = 0; i < t.count; ++i) {
            bool seen = false;
            for (const std::string& have : out) {
                seen = seen || have == t.rows[i].library;
            }
            if (!seen) {
                out.push_back(t.rows[i].library);
            }
        }
        return out;
    }
#endif

    /// Checks that the image links `library_path`; nothing is loaded.
    template <class S> void loadLibrary(const S& library_path) {
        const char* lib = ::nros_plugin_detail::cstr(library_path);
        if (!links(lib)) {
            ::nros_plugin_detail::Message m;
            m << "Could not load library " << lib
              << ": the image links no plugin library of that name";
            NROS_PLUGIN_RAISE(LibraryLoadException,
                              "class_loader::MultiLibraryClassLoader::loadLibrary", m);
        }
    }

    /// Unloads nothing (every plugin is linked) and returns 0.
    template <class S> int unloadLibrary(const S& library_path) {
        (void)library_path;
        return 0;
    }

    bool isOnDemandLoadUnloadEnabled() const { return ondemand_; }

  private:
    enum class Miss { Factory, Unmanaged };

    template <class Base>::nros_plugin_detail::Filter filter(const char* library) const {
        return ::nros_plugin_detail::Filter{nullptr, nullptr, library,
                                            ::nros_plugin_detail::base_tag<Base>()};
    }

    static bool links(const char* library) {
        const ::nros_plugin_detail::Table& t = ::nros_plugin_detail::table();
        for (size_t i = 0; i < t.count; ++i) {
            if (::nros_plugin_detail::library_names(library, t.rows[i].library)) {
                return true;
            }
        }
        return false;
    }

#if NROS_PLUGIN_HAS_STRING && NROS_PLUGIN_HAS_VECTOR
    template <class Base> std::vector<std::string> classes(const char* library) const {
        std::vector<std::string> out;
        const ::nros_plugin_detail::Table& t = ::nros_plugin_detail::table();
        const ::nros_plugin_detail::Filter f = filter<Base>(library);
        for (size_t i = 0; i < t.count; ++i) {
            if (::nros_plugin_detail::admits(f, t.rows[i])) {
                out.push_back(t.rows[i].type);
            }
        }
        return out;
    }
#endif

#if NROS_PLUGIN_HAS_HEAP
    template <class Base> Base* createRaw(const char* name, const char* library, Miss miss) {
        if (library != nullptr && !links(library)) {
            ::nros_plugin_detail::Message m;
            m << "Could not create instance as there is no ClassLoader in "
                 "MultiLibraryClassLoader bound to library "
              << library << " Ensure you called MultiLibraryClassLoader::loadLibrary()";
            NROS_PLUGIN_RAISE(NoClassLoaderExistsException,
                              "class_loader::MultiLibraryClassLoader::createInstance", m);
        }
        const ::nros_plugin_detail::Row* r =
            ::nros_plugin_detail::find(filter<Base>(library), name, false);
        if (r == nullptr || r->create == nullptr) {
            ::nros_plugin_detail::Message m;
            if (library != nullptr) {
                m << "Could not create instance of type " << name;
            } else if (miss == Miss::Unmanaged) {
                m << "MultiLibraryClassLoader: Could not create class of type " << name;
            } else {
                m << "MultiLibraryClassLoader: Could not create object of class type " << name
                  << " as no factory exists for it. Make sure that the library exists and was "
                     "explicitly loaded through MultiLibraryClassLoader::loadLibrary()";
            }
            NROS_PLUGIN_RAISE(CreateClassException,
                              "class_loader::MultiLibraryClassLoader::createInstance", m);
        }
        return static_cast<Base*>(r->create());
    }
#endif

    bool ondemand_;
};

} // namespace class_loader

#endif // CLASS_LOADER__MULTI_LIBRARY_CLASS_LOADER_HPP_

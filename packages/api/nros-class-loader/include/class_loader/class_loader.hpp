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

// nano-ros stand-in for class_loader 2.2.0's class_loader.hpp: the
// same `class_loader::ClassLoader`, answered from the image's plugin table
// (`nros_plugin.hpp`) and keyed by class name. A library is "loaded" when the
// image links it: the constructor and `loadLibrary` check that it does, and
// `unloadLibrary` unloads nothing.
//
// Members that return a std type upstream keep it where the surface has it.
// The string arguments take a `const char*` or anything with `c_str()`.
#ifndef CLASS_LOADER__CLASS_LOADER_HPP_
#define CLASS_LOADER__CLASS_LOADER_HPP_

#include "class_loader/exceptions.hpp"
#include "class_loader/nros_plugin.hpp"
#include "class_loader/register_macro.hpp"
#include "class_loader/visibility_control.hpp"

namespace nros_plugin_detail {

#if !(NROS_PLUGIN_HAS_MEMORY && NROS_PLUGIN_HAS_FUNCTIONAL)
/// Upstream's `std::unique_ptr<Base, std::function<void(Base*)>>`, where the
/// surface has neither: move-only, destroying the object through its deleter.
template <typename Base> class UniquePtr {
  public:
    using Deleter = void (*)(Base*);
    UniquePtr() : p_(nullptr), d_(nullptr) {}
    UniquePtr(Base* p, Deleter d) : p_(p), d_(d) {}
    UniquePtr(UniquePtr&& o) : p_(o.p_), d_(o.d_) { o.p_ = nullptr; }
    UniquePtr& operator=(UniquePtr&& o) {
        if (this != &o) {
            reset();
            p_ = o.p_;
            d_ = o.d_;
            o.p_ = nullptr;
        }
        return *this;
    }
    UniquePtr(const UniquePtr&) = delete;
    UniquePtr& operator=(const UniquePtr&) = delete;
    ~UniquePtr() { reset(); }
    Base* get() const { return p_; }
    Base* operator->() const { return p_; }
    Base& operator*() const { return *p_; }
    explicit operator bool() const { return p_ != nullptr; }
    Base* release() {
        Base* p = p_;
        p_ = nullptr;
        return p;
    }
    void reset() {
        if (p_ != nullptr && d_ != nullptr) {
            d_(p_);
        }
        p_ = nullptr;
    }

  private:
    Base* p_;
    Deleter d_;
};
#endif

} // namespace nros_plugin_detail

namespace class_loader {

class ClassLoader {
  public:
#if NROS_PLUGIN_HAS_MEMORY && NROS_PLUGIN_HAS_FUNCTIONAL
    template <typename Base> using DeleterType = std::function<void(Base*)>;
    template <typename Base> using UniquePtr = std::unique_ptr<Base, DeleterType<Base>>;
#else
    template <typename Base> using UniquePtr = ::nros_plugin_detail::UniquePtr<Base>;
#endif

    /// Binds to `library_path`: the library's target name, or a file of it
    /// (`lib<target>.so`). Unless loading is on demand, a library the image
    /// does not link is refused here, as upstream refuses one it cannot load.
    template <class S>
    explicit ClassLoader(const S& library_path, bool ondemand_load_unload = false)
        : library_path_(::nros_plugin_detail::cstr(library_path)),
#if NROS_PLUGIN_HAS_STRING
          library_path_str_(library_path_.c_str()),
#endif
          ondemand_load_unload_(ondemand_load_unload) {
        if (!ondemand_load_unload_) {
            loadLibrary();
        }
    }

    virtual ~ClassLoader() {}

#if NROS_PLUGIN_HAS_STRING && NROS_PLUGIN_HAS_VECTOR
    /// The classes of base `Base` this library holds.
    template <class Base> std::vector<std::string> getAvailableClasses() const {
        std::vector<std::string> out;
        const ::nros_plugin_detail::Table& t = ::nros_plugin_detail::table();
        const ::nros_plugin_detail::Filter f = filter<Base>();
        for (size_t i = 0; i < t.count; ++i) {
            if (::nros_plugin_detail::admits(f, t.rows[i])) {
                out.push_back(t.rows[i].type);
            }
        }
        return out;
    }
#endif

#if NROS_PLUGIN_HAS_HEAP && NROS_PLUGIN_HAS_MEMORY
    template <class Base, class S> std::shared_ptr<Base> createInstance(const S& derived_class_name) {
        return std::shared_ptr<Base>(createRaw<Base>(::nros_plugin_detail::cstr(derived_class_name)),
                                     &::nros_plugin_detail::destroy_heap<Base>);
    }
#endif

#if NROS_PLUGIN_HAS_HEAP
    template <class Base, class S> UniquePtr<Base> createUniqueInstance(const S& derived_class_name) {
        return UniquePtr<Base>(createRaw<Base>(::nros_plugin_detail::cstr(derived_class_name)),
                               &::nros_plugin_detail::destroy_heap<Base>);
    }

    template <class Base, class S> Base* createUnmanagedInstance(const S& derived_class_name) {
        return createRaw<Base>(::nros_plugin_detail::cstr(derived_class_name));
    }
#endif

    template <class Base, class S> bool isClassAvailable(const S& class_name) const {
        return ::nros_plugin_detail::find(filter<Base>(), ::nros_plugin_detail::cstr(class_name),
                                          false) != nullptr;
    }

#if NROS_PLUGIN_HAS_STRING
    const std::string& getLibraryPath() const { return library_path_str_; }
#endif

    /// Whether the image links this library: always, once constructed
    /// without on-demand loading.
    bool isLibraryLoaded() const { return links(); }
    bool isLibraryLoadedByAnyClassloader() const { return links(); }
    bool isOnDemandLoadUnloadEnabled() const { return ondemand_load_unload_; }

    /// Checks that the image links this library; nothing is loaded.
    void loadLibrary() {
        if (!links()) {
            ::nros_plugin_detail::Message m;
            m << "Could not load library " << library_path_.c_str()
              << ": the image links no plugin library of that name";
            NROS_PLUGIN_RAISE(LibraryLoadException, "class_loader::ClassLoader::loadLibrary", m);
        }
    }

    /// Unloads nothing (every plugin is linked) and returns 0.
    int unloadLibrary() { return 0; }

  private:
    template <class Base>::nros_plugin_detail::Filter filter() const {
        return ::nros_plugin_detail::Filter{nullptr, nullptr, library_path_.c_str(),
                                            ::nros_plugin_detail::base_tag<Base>()};
    }

    bool links() const {
        const ::nros_plugin_detail::Table& t = ::nros_plugin_detail::table();
        for (size_t i = 0; i < t.count; ++i) {
            if (::nros_plugin_detail::library_names(library_path_.c_str(), t.rows[i].library)) {
                return true;
            }
        }
        return false;
    }

#if NROS_PLUGIN_HAS_HEAP
    template <class Base> Base* createRaw(const char* name) {
        const ::nros_plugin_detail::Row* r = ::nros_plugin_detail::find(filter<Base>(), name, false);
        if (r == nullptr || r->create == nullptr) {
            ::nros_plugin_detail::Message m;
            m << "Could not create instance of type " << name;
            NROS_PLUGIN_RAISE(CreateClassException, "class_loader::ClassLoader::createInstance", m);
        }
        return static_cast<Base*>(r->create());
    }
#endif

    ::nros_plugin_detail::Name library_path_;
#if NROS_PLUGIN_HAS_STRING
    std::string library_path_str_;
#endif
    bool ondemand_load_unload_;
};

} // namespace class_loader

#endif // CLASS_LOADER__CLASS_LOADER_HPP_

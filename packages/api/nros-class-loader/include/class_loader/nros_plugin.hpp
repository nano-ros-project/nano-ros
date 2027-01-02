// class_loader/nros_plugin.hpp -- the build-time plugin table.
//
// Not an upstream header. It holds the registration a plugin's translation
// unit makes, the table the image's entry generates, and the lookups every
// loader answers from. There is no run-time loading: every plugin the image
// can create is linked in, and the table names it.
//
// - Registration. `CLASS_LOADER_REGISTER_CLASS(Derived, Base)` (and
//   pluginlib's `PLUGINLIB_EXPORT_CLASS`, which expands to it) defines three
//   explicit specializations in the plugin's own translation unit, where
//   `Derived` is complete: `create<Derived, Base>()` (heap), `construct<Derived,
//   Base>(storage)` (placement) and `layout<Derived, Base>()` (its size and
//   alignment). No static constructor runs, and nothing depends on link order.
// - The table. The image's generated entry defines `nros_plugin_table()`: one
//   `Row` per linked plugin, holding its strings and pointers to those
//   specializations, which it declares over forward-declared classes. The
//   reference is what keeps a plugin's object in its static library.
// - Misses. An unknown name raises upstream's exception where exceptions are
//   enabled; otherwise the same message takes `nros_plugin_fatal`, which the
//   entry defines over the image's fatal path. A miss never returns null.
//
// Freestanding: nothing here needs a hosted library. The loaders' upstream
// return types (std::string, std::vector, std::map, std::shared_ptr) are
// offered where the surface has them.
#ifndef CLASS_LOADER__NROS_PLUGIN_HPP_
#define CLASS_LOADER__NROS_PLUGIN_HPP_

#include <stddef.h>
#include <string.h>

#include <new>
#include <utility>

#if defined(NROS_CPP_STD) ||                                                                       \
    (defined(__STDC_HOSTED__) && __STDC_HOSTED__ && __has_include(<string>))
#include <string>
#define NROS_PLUGIN_HAS_STRING 1
#else
#define NROS_PLUGIN_HAS_STRING 0
#endif
#if defined(NROS_CPP_STD) ||                                                                       \
    (defined(__STDC_HOSTED__) && __STDC_HOSTED__ && __has_include(<vector>))
#include <vector>
#define NROS_PLUGIN_HAS_VECTOR 1
#else
#define NROS_PLUGIN_HAS_VECTOR 0
#endif
#if defined(NROS_CPP_STD) ||                                                                       \
    (defined(__STDC_HOSTED__) && __STDC_HOSTED__ && __has_include(<memory>))
#include <memory>
#define NROS_PLUGIN_HAS_MEMORY 1
#else
#define NROS_PLUGIN_HAS_MEMORY 0
#endif
#if defined(NROS_CPP_STD) ||                                                                       \
    (defined(__STDC_HOSTED__) && __STDC_HOSTED__ && __has_include(<functional>))
#include <functional>
#define NROS_PLUGIN_HAS_FUNCTIONAL 1
#else
#define NROS_PLUGIN_HAS_FUNCTIONAL 0
#endif
#if defined(NROS_CPP_STD) ||                                                                       \
    (defined(__STDC_HOSTED__) && __STDC_HOSTED__ && __has_include(<stdexcept>))
#include <stdexcept>
#define NROS_PLUGIN_HAS_STDEXCEPT 1
#else
#define NROS_PLUGIN_HAS_STDEXCEPT 0
#endif

// Upstream's exceptions are thrown only where both exist; otherwise every
// miss takes the fatal path, naming it.
#if NROS_PLUGIN_HAS_STDEXCEPT && NROS_PLUGIN_HAS_STRING && defined(__cpp_exceptions)
#define NROS_PLUGIN_THROWS 1
#else
#define NROS_PLUGIN_THROWS 0
#endif

// The heap forms (`create`, `createUnmanagedInstance`, the heap UniquePtr).
// An image with no heap defines NROS_PLUGIN_NO_HEAP: the heap forms are not
// declared, and its plugins are placed in pools.
#if !defined(NROS_PLUGIN_NO_HEAP)
#define NROS_PLUGIN_HAS_HEAP 1
#else
#define NROS_PLUGIN_HAS_HEAP 0
#endif

// The longest lookup name, class name or base class a loader keeps a copy of.
// A longer one takes the fatal path, naming it, and is never truncated.
#ifndef NROS_PLUGIN_NAME_CAPACITY
#define NROS_PLUGIN_NAME_CAPACITY 128
#endif
#if NROS_PLUGIN_NAME_CAPACITY < 1
#error "NROS_PLUGIN_NAME_CAPACITY must be >= 1: it sizes a C array"
#endif

namespace nros_plugin_detail {

/// A plugin class's size and alignment, for a slot it is placed in.
struct PluginLayout {
    size_t size;
    size_t align;
};

// The three specializations a registration defines, in the plugin's own
// translation unit, and the entry declares.
template <typename D, typename B> B* construct(void* storage);
#if NROS_PLUGIN_HAS_HEAP
template <typename D, typename B> B* create();
#endif
template <typename D, typename B> PluginLayout layout();

/// One address per base class, so a row is never handed to a loader of
/// another base whose name happens to match. Taken over an incomplete type.
template <typename B> struct BaseTag {
    static const char id;
};
template <typename B> const char BaseTag<B>::id = 0;

template <typename B> const void* base_tag() {
    return &BaseTag<B>::id;
}

/// A row's `construct` and `create`: the specializations, type-erased to the
/// base pointer as `void*`. Instantiated over incomplete classes, as the
/// generated entry declares them.
template <typename D, typename B> void* row_construct(void* storage) {
    return construct<D, B>(storage);
}
#if NROS_PLUGIN_HAS_HEAP
template <typename D, typename B> void* row_create() {
    return create<D, B>();
}
#endif

/// One linked plugin.
struct Row {
    /// The lookup name, `<package>/<Name>` as the description file states it.
    const char* lookup_name;
    /// The class, as the description file's `type` spells it (`pkg::Derived`).
    const char* type;
    /// Its base, as `base_class_type` spells it (`pkg::Base`).
    const char* base_class_type;
    /// The package whose description file declares it.
    const char* package;
    /// The package the base class belongs to: the first argument of
    /// `pluginlib::ClassLoader`, and the key of its export tag.
    const char* base_pkg;
    /// The description file's `<description>`.
    const char* description;
    /// The library target that holds it (the `library path`).
    const char* library;
    /// The description file's path under the image's share prefix.
    const char* manifest;
    /// `base_tag<Base>()`.
    const void* base_tag;
    /// `construct<Derived, Base>`, type-erased to the base pointer as `void*`.
    void* (*construct)(void* storage);
    /// `create<Derived, Base>`, or null in an image with no heap.
    void* (*create)();
    /// `layout<Derived, Base>`.
    PluginLayout (*layout)();
};

/// The image's table.
struct Table {
    const Row* rows;
    size_t count;
};

} // namespace nros_plugin_detail

/// The image's plugin table, defined by its generated entry.
const nros_plugin_detail::Table* nros_plugin_table();

/// The fatal path for a miss where exceptions are off: `what` names the call,
/// `subject` the message upstream's exception would carry. Defined by the
/// generated entry over the image's fatal path; never returns.
[[noreturn]] void nros_plugin_fatal(const char* what, const char* subject);

namespace nros_plugin_detail {

// Any string argument: a `const char*`, or anything with `c_str()`, so an
// upstream `std::string` binds by deduction.
inline const char* cstr(const char* s) {
    return s != nullptr ? s : "";
}
template <class S> auto cstr(const S& s) -> decltype(static_cast<const char*>(s.c_str())) {
    return s.c_str();
}

inline bool same(const char* a, const char* b) {
    return a != nullptr && b != nullptr && strcmp(a, b) == 0;
}

/// A name held in a fixed buffer. Longer than the capacity is the fatal path.
class Name {
  public:
    Name() : n_(0) { buf_[0] = '\0'; }
    explicit Name(const char* s) : n_(0) { assign(s); }
    void assign(const char* s) {
        const size_t n = strlen(s);
        if (n >= sizeof buf_) {
            nros_plugin_fatal("a plugin name is longer than NROS_PLUGIN_NAME_CAPACITY", s);
        }
        memcpy(buf_, s, n + 1);
        n_ = n;
    }
    const char* c_str() const { return buf_; }
    size_t size() const { return n_; }

  private:
    char buf_[NROS_PLUGIN_NAME_CAPACITY];
    size_t n_;
};

/// A message built in a fixed buffer: appends past the end are cut, with
/// "..." in place of what did not fit. Only for an error's text.
class Message {
  public:
    Message() : n_(0) { buf_[0] = '\0'; }
    Message& operator<<(const char* s) {
        s = cstr(s);
        const size_t room = sizeof buf_ - 1 - n_;
        size_t k = strlen(s);
        if (k > room) {
            k = room;
        }
        memcpy(buf_ + n_, s, k);
        n_ += k;
        buf_[n_] = '\0';
        if (strlen(s) > k && n_ >= 3) {
            memcpy(buf_ + n_ - 3, "...", 3);
        }
        return *this;
    }
    const char* c_str() const { return buf_; }

  private:
    char buf_[512];
    size_t n_;
};

inline const Table& table() {
    const Table* t = nros_plugin_table();
    static const Table empty = {nullptr, 0};
    return t != nullptr ? *t : empty;
}

/// How a loader picks its rows.
struct Filter {
    /// `pluginlib`: the base package and base class strings. Null for
    /// `class_loader`, which keys by library and by class.
    const char* base_pkg;
    const char* base_class_type;
    /// `class_loader::ClassLoader`: the library; null for every library.
    const char* library;
    /// The base the loader creates, `base_tag<T>()`; null for any.
    const void* tag;
};

/// Whether `library` names `row_library`: the target name itself, or a
/// library file of it (`lib<target>.so`, `lib<target>.a`, with any directory).
inline bool library_names(const char* library, const char* row_library) {
    if (same(library, row_library)) {
        return true;
    }
    const char* base = strrchr(library, '/');
    base = base != nullptr ? base + 1 : library;
    const size_t n = strlen(row_library);
    if (strncmp(base, "lib", 3) != 0 || strncmp(base + 3, row_library, n) != 0) {
        return false;
    }
    const char* ext = base + 3 + n;
    return strcmp(ext, ".so") == 0 || strcmp(ext, ".a") == 0 || strcmp(ext, ".dylib") == 0;
}

inline bool admits(const Filter& f, const Row& r) {
    if (f.base_pkg != nullptr && !same(f.base_pkg, r.base_pkg)) {
        return false;
    }
    if (f.base_class_type != nullptr && !same(f.base_class_type, r.base_class_type)) {
        return false;
    }
    if (f.library != nullptr && !library_names(f.library, r.library)) {
        return false;
    }
    return f.tag == nullptr || f.tag == r.base_tag;
}

/// The row `f` admits whose lookup name (`by_lookup`) or class is `name`.
inline const Row* find(const Filter& f, const char* name, bool by_lookup) {
    const Table& t = table();
    for (size_t i = 0; i < t.count; ++i) {
        const Row& r = t.rows[i];
        if (admits(f, r) && same(by_lookup ? r.lookup_name : r.type, name)) {
            return &r;
        }
    }
    return nullptr;
}

/// Whether a row of another base, or of no loader's filter, names `name`:
/// the case where the strings match and the C++ base does not.
inline const Row* find_by_strings(const Filter& f, const char* name, bool by_lookup) {
    Filter untyped = f;
    untyped.tag = nullptr;
    return find(untyped, name, by_lookup);
}

/// Every name `f` admits, each after a space, as upstream lists them.
inline void append_declared(Message& m, const Filter& f, bool by_lookup) {
    const Table& t = table();
    for (size_t i = 0; i < t.count; ++i) {
        const Row& r = t.rows[i];
        if (admits(f, r)) {
            m << " " << (by_lookup ? r.lookup_name : r.type);
        }
    }
}

/// Destroys a plugin through its base, as upstream's deleter does. The base
/// needs a virtual destructor, as it does upstream.
template <typename B> void destroy_heap(B* p) {
    delete p;
}

} // namespace nros_plugin_detail

// The registration. `Derived` and `Base` are as written at the call site,
// which must be at global scope (as upstream's examples place it), because an
// explicit specialization is declared in the template's namespace or at global
// scope. It ends in a function body, so a trailing semicolon is optional, as
// it is upstream.
#if NROS_PLUGIN_HAS_HEAP
#define NROS_PLUGIN_REGISTER_HEAP_(Derived, Base)                                                  \
    template <> Base* ::nros_plugin_detail::create<Derived, Base>() {                              \
        return new Derived();                                                                      \
    }
#else
#define NROS_PLUGIN_REGISTER_HEAP_(Derived, Base)
#endif

#define NROS_PLUGIN_REGISTER(Derived, Base)                                                        \
    template <> Base* ::nros_plugin_detail::construct<Derived, Base>(void* storage) {              \
        return ::new (storage) Derived();                                                          \
    }                                                                                              \
    NROS_PLUGIN_REGISTER_HEAP_(Derived, Base)                                                      \
    template <>                                                                                    \
    auto ::nros_plugin_detail::layout<Derived, Base>()->::nros_plugin_detail::PluginLayout {       \
        return ::nros_plugin_detail::PluginLayout{sizeof(Derived), alignof(Derived)};              \
    }

#endif // CLASS_LOADER__NROS_PLUGIN_HPP_

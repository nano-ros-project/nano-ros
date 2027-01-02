// ament_index_cpp/nros_detail.hpp -- the value types nano-ros's
// ament_index_cpp returns in place of upstream's std::string, std::map and
// std::list.
//
// Not an upstream header. Upstream's API returns standard containers, which a
// freestanding target does not have, so every call here returns a view:
//
//   SharePath     a path in a fixed inline buffer. It converts to any string
//                 type constructible from (const char*, size_t), so
//                 `std::string dir = get_package_share_directory("p");` and
//                 `get_package_share_directory("p") + "/config/x.yaml"` compile
//                 unchanged where std::string exists.
//   ResourceList  a range of {first = name, second = prefix} entries that
//                 converts to any container constructible from an iterator
//                 pair, std::map<std::string, std::string> included.
//   PathList      a range of one path that converts the same way, to
//                 std::list<std::string> for example.
//
// No call allocates: every view points into the index's read-only data or
// holds its text inline.
//
// Capacity. A SharePath holds NROS_AMENT_INDEX_PATH_CAPACITY bytes, the
// terminating NUL included. The build that emits the image's index defines it
// as the longest path the image can return plus a fixed 128-byte margin for
// one appended relative path; the margin is not configurable. An append past
// the capacity is never truncated: it takes the fatal path, naming the path it
// could not hold.
#ifndef AMENT_INDEX_CPP__NROS_DETAIL_HPP_
#define AMENT_INDEX_CPP__NROS_DETAIL_HPP_

#include <stddef.h>
#include <string.h>

#include <type_traits>

#include "ament_index_cpp/nros_index.h"

// Both probes (the nros-cpp rule): a hosted compiler can run -nostdinc++
// against a minimal libcpp with no <stdexcept>, and under -ffreestanding a
// full libstdc++ has the file and refuses to be included.
#if defined(NROS_CPP_STD) || (defined(__STDC_HOSTED__) && __STDC_HOSTED__ && __has_include(<stdexcept>))
#include <stdexcept>
#define NROS_AMENT_INDEX_HAS_STDEXCEPT 1
#else
#define NROS_AMENT_INDEX_HAS_STDEXCEPT 0
#endif
#if defined(NROS_CPP_STD) || (defined(__STDC_HOSTED__) && __STDC_HOSTED__ && __has_include(<iterator>))
#include <iterator>
#define NROS_AMENT_INDEX_HAS_ITERATOR 1
#else
#define NROS_AMENT_INDEX_HAS_ITERATOR 0
#endif

#ifndef NROS_AMENT_INDEX_PATH_CAPACITY
// The build that emits the index defines the real value. This default serves
// a translation unit compiled without it (a compile test), and is large
// enough for a POSIX prefix plus a deep share path.
#define NROS_AMENT_INDEX_PATH_CAPACITY 512
#endif

namespace ament_index_cpp {
namespace nros_detail {

// The text of a name argument: a `const char*` (or string literal), or
// anything with `c_str()`, so an upstream `std::string` binds by deduction.
inline const char* cstr(const char* s) {
    return s;
}
template <class S> auto cstr(const S& s) -> decltype(static_cast<const char*>(s.c_str())) {
    return s.c_str();
}

template <class...> struct make_void {
    using type = void;
};

// True for anything cstr() accepts.
template <class S, class = void> struct has_cstr : std::false_type {};
template <class S>
struct has_cstr<S, typename make_void<decltype(cstr(std::declval<const S&>()))>::type>
    : std::true_type {};

// True for FixedString and every class derived from it (they carry the tag
// typedef). Spelled without std::is_base_of, which the minimal libcpp shims
// do not provide.
template <class S, class = void> struct is_fixed_string : std::false_type {};
template <class S>
struct is_fixed_string<S, typename make_void<typename S::nros_fixed_string_tag>::type>
    : std::true_type {};

// Text in an inline buffer of N bytes, NUL included.
template <size_t N> class FixedString {
    static_assert(N >= 2, "a FixedString holds at least one character");

  public:
    using nros_fixed_string_tag = void;

    FixedString() : size_(0) { buf_[0] = '\0'; }

    const char* c_str() const { return buf_; }
    const char* data() const { return buf_; }
    size_t size() const { return size_; }
    size_t length() const { return size_; }
    bool empty() const { return size_ == 0; }
    static constexpr size_t capacity() { return N - 1; }

    // Append n bytes. False, and unchanged, if they do not fit.
    bool try_append(const char* s, size_t n) {
        if (n > N - 1 - size_) {
            return false;
        }
        memcpy(buf_ + size_, s, n);
        size_ += n;
        buf_[size_] = '\0';
        return true;
    }

    // Any string type constructible from (pointer, length); never a pointer,
    // a number or another FixedString.
    template <class S, typename std::enable_if<
                           std::is_constructible<S, const char*, size_t>::value &&
                               !is_fixed_string<S>::value && !std::is_arithmetic<S>::value &&
                               !std::is_pointer<S>::value,
                           int>::type = 0>
    operator S() const {
        return S(buf_, size_);
    }

  private:
    char buf_[N];
    size_t size_;
};

// A package name kept for a diagnostic (PackageNotFoundError::package_name).
// It is the one text here that is truncated when too long, because it only
// ever reaches an error message.
class Name : public FixedString<256> {
  public:
    Name() = default;
    explicit Name(const char* s) {
        const size_t n = strlen(s);
        if (!try_append(s, n)) {
            static const char dots[] = "...";
            (void)try_append(s, capacity() - (sizeof dots - 1));
            (void)try_append(dots, sizeof dots - 1);
        }
    }
};

} // namespace nros_detail

// A path upstream returns as std::string. See the file comment.
class SharePath : public nros_detail::FixedString<NROS_AMENT_INDEX_PATH_CAPACITY> {
  public:
    SharePath() = default;

    // Appends, or takes the fatal path naming the path that did not fit.
    SharePath& append(const char* s, size_t n) {
        if (!try_append(s, n)) {
            nros_ament_index_fatal(
                "ament_index_cpp: a path exceeds NROS_AMENT_INDEX_PATH_CAPACITY; the index "
                "build sizes it from the longest bundled path plus 128 bytes",
                c_str());
        }
        return *this;
    }
    template <class S, typename std::enable_if<nros_detail::has_cstr<S>::value, int>::type = 0>
    SharePath& append(const S& s) {
        const char* t = nros_detail::cstr(s);
        return append(t, strlen(t));
    }
    template <class S, typename std::enable_if<nros_detail::has_cstr<S>::value, int>::type = 0>
    SharePath& operator+=(const S& s) {
        return append(s);
    }
};

// `get_package_share_directory("p") + "/rel"`, with a literal or a std::string.
template <class S, typename std::enable_if<nros_detail::has_cstr<S>::value, int>::type = 0>
SharePath operator+(const SharePath& path, const S& s) {
    SharePath out(path);
    out.append(s);
    return out;
}

namespace nros_detail {

inline const nros_ament_index_t& index() {
    return *nros_ament_index();
}

inline const char* prefix() {
    return nros_ament_index_prefix();
}

inline bool has_package(const char* name) {
    const nros_ament_index_t& ix = index();
    for (size_t i = 0; i < ix.package_count; ++i) {
        if (strcmp(ix.packages[i], name) == 0) {
            return true;
        }
    }
    return false;
}

inline const nros_ament_index_resource_t* find_resource(const char* type, const char* name) {
    const nros_ament_index_t& ix = index();
    for (size_t i = 0; i < ix.resource_count; ++i) {
        if (strcmp(ix.resources[i].type, type) == 0 && strcmp(ix.resources[i].name, name) == 0) {
            return &ix.resources[i];
        }
    }
    return nullptr;
}

inline bool is_packages_type(const char* type) {
    return strcmp(type, "packages") == 0;
}

// The index's own copy of a resource type, or nullptr if no resource has it.
inline const char* index_type(const char* type) {
    const nros_ament_index_t& ix = index();
    for (size_t i = 0; i < ix.resource_count; ++i) {
        if (strcmp(ix.resources[i].type, type) == 0) {
            return ix.resources[i].type;
        }
    }
    return nullptr;
}

// The default `S` of the optional prefix out-parameters, never constructed.
struct NoString {
    NoString(const char*, size_t) {}
};

// Upstream throws std::runtime_error for an empty resource type or name.
inline void require_nonempty(const char* s, const char* which) {
    if (s[0] != '\0') {
        return;
    }
#if NROS_AMENT_INDEX_HAS_STDEXCEPT && defined(__cpp_exceptions)
    throw std::runtime_error(which);
#else
    nros_ament_index_fatal(which, "");
#endif
}

template <class S> void assign(S* out, const char* s, size_t n) {
    if (out != nullptr) {
        *out = S(s, n);
    }
}

} // namespace nros_detail

// One entry of a ResourceList: upstream's std::map value, as two views.
struct ResourceEntry {
    const char* first;  // the resource (or package) name
    const char* second; // the install prefix it was found in

    // Any pair type constructible from two strings, std::map's value_type
    // among them, so a ResourceList converts to a map.
    template <class P,
              typename std::enable_if<std::is_constructible<P, const char*, const char*>::value &&
                                          !std::is_same<P, ResourceEntry>::value,
                                      int>::type = 0>
    operator P() const {
        return P(first, second);
    }
};

// The resources of one type, or every package, with the image's prefix.
class ResourceList {
  public:
    class const_iterator {
      public:
#if NROS_AMENT_INDEX_HAS_ITERATOR
        using iterator_category = std::input_iterator_tag;
#endif
        using value_type = ResourceEntry;
        using difference_type = ptrdiff_t;
        using pointer = const ResourceEntry*;
        using reference = const ResourceEntry&;

        const_iterator(const ResourceList* list, size_t at) : list_(list), at_(at) { settle(); }

        reference operator*() const { return cur_; }
        pointer operator->() const { return &cur_; }
        const_iterator& operator++() {
            ++at_;
            settle();
            return *this;
        }
        const_iterator operator++(int) {
            const_iterator was = *this;
            ++*this;
            return was;
        }
        bool operator==(const const_iterator& o) const { return at_ == o.at_; }
        bool operator!=(const const_iterator& o) const { return at_ != o.at_; }

      private:
        // Move to the next entry of the list's type, at or after `at_`.
        void settle() {
            const nros_ament_index_t& ix = nros_detail::index();
            if (list_->packages_) {
                if (at_ < ix.package_count) {
                    cur_.first = ix.packages[at_];
                    cur_.second = list_->prefix_;
                }
                return;
            }
            if (list_->type_ == nullptr) {
                at_ = ix.resource_count;
                return;
            }
            while (at_ < ix.resource_count && strcmp(ix.resources[at_].type, list_->type_) != 0) {
                ++at_;
            }
            if (at_ < ix.resource_count) {
                cur_.first = ix.resources[at_].name;
                cur_.second = list_->prefix_;
            }
        }

        const ResourceList* list_;
        size_t at_;
        ResourceEntry cur_{nullptr, nullptr};
    };

    // The type is looked up once and kept as the index's own string, so a
    // list made from a temporary std::string outlives it.
    explicit ResourceList(const char* type)
        : type_(nros_detail::index_type(type)), packages_(nros_detail::is_packages_type(type)),
          prefix_(nros_detail::prefix()) {}

    const_iterator begin() const { return const_iterator(this, 0); }
    const_iterator end() const {
        const nros_ament_index_t& ix = nros_detail::index();
        return const_iterator(this, packages_ ? ix.package_count : ix.resource_count);
    }

    size_t size() const {
        size_t n = 0;
        for (const_iterator it = begin(); it != end(); ++it) {
            ++n;
        }
        return n;
    }
    bool empty() const { return !(begin() != end()); }

    // std::map's count(): 1 if `name` is listed, else 0.
    template <class S> size_t count(const S& name) const {
        const char* n = nros_detail::cstr(name);
        for (const_iterator it = begin(); it != end(); ++it) {
            if (strcmp(it->first, n) == 0) {
                return 1;
            }
        }
        return 0;
    }

    template <class M, typename std::enable_if<
                           std::is_constructible<M, const_iterator, const_iterator>::value &&
                               !std::is_same<M, ResourceList>::value,
                           int>::type = 0>
    operator M() const {
        return M(begin(), end());
    }

  private:
    const char* type_;
    bool packages_;
    const char* prefix_;
};

// get_search_paths()'s one entry, the image's prefix.
class PathList {
  public:
    using const_iterator = const char* const*;

    PathList() : path_(nros_detail::prefix()) {}

    const_iterator begin() const { return &path_; }
    const_iterator end() const { return &path_ + 1; }
    size_t size() const { return 1; }
    bool empty() const { return false; }

    template <class C, typename std::enable_if<
                           std::is_constructible<C, const_iterator, const_iterator>::value &&
                               !std::is_same<C, PathList>::value,
                           int>::type = 0>
    operator C() const {
        return C(begin(), end());
    }

  private:
    const char* path_;
};

} // namespace ament_index_cpp

#endif // AMENT_INDEX_CPP__NROS_DETAIL_HPP_

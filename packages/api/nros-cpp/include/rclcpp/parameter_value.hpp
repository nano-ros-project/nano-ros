// nros-cpp: upstream's rclcpp::ParameterValue and rclcpp::Parameter
// Freestanding C++ — every form, held in fixed inline storage

/**
 * @file parameter_value.hpp
 * @ingroup grp_parameter
 * @brief `rclcpp::ParameterValue`, `rclcpp::Parameter` and the views their
 *        accessors return.
 *
 * Ported code builds a parameter as a VALUE of any parameter type and reads
 * one back the same way: `declare_parameter(name, rclcpp::ParameterValue(
 * std::vector<double>{0.5, 0.0, 2.5}))`, and an on-set callback that walks a
 * `std::vector<rclcpp::Parameter>` asking `get_type()` and `as_double_array()`.
 * Measured over Autoware 0.45.1, 183 source files name
 * `std::vector<rclcpp::Parameter>`.
 *
 * These are VALUE objects, not a store. The executor's `nros_params` table
 * stays the one store: `Node::declare_parameter(name, ParameterValue)`
 * dispatches on the tag to the typed `declare_parameter<T>`, and the on-set
 * callback's `Parameter` is built from the store's proposed write.
 *
 * ## Freestanding, with the same signature everywhere
 *
 * Nothing here names a standard-library type, and outside the porting surface
 * the header includes no standard-library header beyond `<cstddef>` and
 * `<cstdint>`. The accessors keep upstream's names and return views over the
 * value's own storage:
 *
 * | accessor | returns |
 * | --- | --- |
 * | `get_name()` | `const rclcpp::ParameterName&` |
 * | `as_string()` | `const rclcpp::ParameterString&` |
 * | `as_bool_array()`, `as_integer_array()`, `as_double_array()`, `as_byte_array()` | `const
 * rclcpp::ParameterArray<T>&` | | `as_string_array()` | `const
 * rclcpp::ParameterArray<rclcpp::ParameterString>&` |
 *
 * A text view offers `c_str()`, `size()`, `empty()` and `==` / `!=` against a
 * `const char*` or anything with `c_str()` and `size()`. An array view offers
 * `size()`, `empty()`, `operator[]`, `data()`, `begin()` / `end()` and `==`
 * against any range. Each view also converts, by deduction, to any type that
 * is constructible from its contents: a text view to anything built from
 * `(const char*, size_t)`, an array view to anything built from an iterator
 * pair. So on a toolchain that has them,
 *
 *     std::string s = p.as_string();
 *     std::vector<double> v = p.as_double_array();
 *     const std::vector<std::string>& names = p.as_string_array();
 *
 * compile unchanged, and so does `ParameterValue(std::vector<double>{...})`,
 * through constructors that accept any text or any range. Nothing here is
 * gated on whether those types exist. Only the caller's own choice of type
 * decides whether a standard container gets built.
 *
 * ## Storage
 *
 * A `ParameterValue` owns its value inline, in storage sized to the store's
 * largest slot. The capacities are the ones this build resolved for the
 * store (`NROS_CPP_PARAMS_MAX_*`, written into the per-build config header),
 * so a value the store can hold always fits here. Nothing allocates: copying
 * a `ParameterValue` or a `Parameter` copies its bytes, and a `Parameter`
 * borrows nothing, so keeping one past a callback is safe.
 *
 * The price is size. The largest slot is the string array, the string
 * capacity times the string-array length, so at the store's defaults (256
 * bytes x 32 strings) a `ParameterValue` is about 8.5 KiB. Place one where
 * that is affordable: a static, a member, or a hosted container rather than a
 * small task's stack. A board that lowers the store's capacities lowers this
 * with them.
 *
 * ## What does not fit
 *
 * A constructor given more than the store can hold (a string longer than the
 * string capacity, more elements than the array bound) yields a
 * `PARAMETER_NOT_SET` value rather than a truncated one, and a `Parameter`
 * whose name is longer than the name capacity is unnamed and not set. A
 * declaration or set with such a value then answers `NOT_SET`, which is
 * visible where a silently shortened value would not be.
 *
 * The store's array FFI carries bool, integer, double and string arrays. A
 * `ParameterValue` can still HOLD a byte array, so ported code that builds one
 * compiles, but declaring or setting one through a node answers `NOT_SET` /
 * `Unsupported`, never a silent empty array.
 *
 * ## Wrong-type reads
 *
 * Upstream throws `ParameterTypeException` from `as_double()` on an integer
 * value. There are no exceptions here, so a wrong-type read answers the type's
 * zero value: `0`, `0.0`, `false`, or an empty view. That is the same answer
 * `get_parameter<T>(name)` gives an undeclared name. Code that asks
 * `get_type()` first, which is how upstream code is written, sees no
 * difference.
 *
 * ## What the views do not offer
 *
 * A text view is not a `std::string`: it has no `find` or `substr`, and a
 * stream takes its `c_str()` (`os << p.get_name().c_str()`). Ported
 * code that needs one converts first, `std::string(p.get_name())`, which is
 * the deduced conversion above. A `std::string` plus `p.get_name()` works
 * everywhere such a string exists; `"prefix" + p.get_name()` works on the
 * porting surface (`NROS_CPP_STD`), because only a `std::string` can be that
 * expression's result.
 */

#ifndef NROS_RCLCPP_PARAMETER_VALUE_HPP
#define NROS_RCLCPP_PARAMETER_VALUE_HPP

#include <cstddef>
#include <cstdint>
#include <stddef.h>

#include "rclcpp/node_parameters.hpp" // rclcpp::ParameterType, ParameterWrite, capacities
#include "rclcpp/detail/traits.hpp"

#ifdef NROS_CPP_STD // hosted-family: parameter-interop
#include <string>
// Upstream's `rclcpp/parameter_value.hpp`, `parameter.hpp` and
// `node_interfaces/node_parameters_interface.hpp` include these, so code that
// includes `rclcpp/rclcpp.hpp` names `rcl_interfaces::msg::ParameterDescriptor`
// or `ParameterType` without including them (Nav2's `node_utils.hpp` and
// `velocity_smoother.cpp` do). They are generated in the USER's build when the
// package depends on `rcl_interfaces`, so they are included only when that
// build put them on the include path.
#if defined(__has_include)
#if __has_include("rcl_interfaces/msg/parameter_type.hpp")
#include "rcl_interfaces/msg/parameter_type.hpp"
#endif
#if __has_include("rcl_interfaces/msg/parameter_value.hpp")
#include "rcl_interfaces/msg/parameter_value.hpp"
#endif
#if __has_include("rcl_interfaces/msg/parameter.hpp")
#include "rcl_interfaces/msg/parameter.hpp"
#endif
#if __has_include("rcl_interfaces/msg/parameter_descriptor.hpp")
#include "rcl_interfaces/msg/parameter_descriptor.hpp"
#endif
#if __has_include("rcl_interfaces/msg/set_parameters_result.hpp")
#include "rcl_interfaces/msg/set_parameters_result.hpp"
#endif
#if __has_include("rcl_interfaces/msg/list_parameters_result.hpp")
#include "rcl_interfaces/msg/list_parameters_result.hpp"
#endif
#endif
#endif

namespace rclcpp {

class ParameterValue;
class Parameter;

namespace detail {
struct ParameterAccess;

/// The first member of every payload a `ParameterValue` can hold: which type
/// the value is, and how many characters or elements it has. Every view starts
/// with one, so the payload union can read the tag through any of its members
/// (they share this common initial sequence).
struct ParameterPayloadHeader {
    int32_t type;
    uint32_t len;
};

template <typename T> T&& pv_declval() noexcept;
template <typename... T> struct pv_void {
    using type = void;
};
template <int V> using pv_code = ::rclcpp::tr::integral_constant<int, V>;

/// Anything with `c_str()` and `size()`: `std::string`, a view.
template <typename T, typename = void> struct pv_has_c_str : ::rclcpp::tr::false_type {};
template <typename T>
struct pv_has_c_str<T, typename pv_void<decltype(pv_declval<const T&>().c_str()),
                                        decltype(pv_declval<const T&>().size())>::type>
    : ::rclcpp::tr::true_type {};

/// Anything iterable with a `value_type`: `std::vector`, an array view.
template <typename T, typename = void> struct pv_is_range : ::rclcpp::tr::false_type {};
template <typename T>
struct pv_is_range<
    T, typename pv_void<typename T::value_type, decltype(pv_declval<const T&>().begin()),
                        decltype(pv_declval<const T&>().end())>::type> : ::rclcpp::tr::true_type {};

/// Anything constructible from `(const char*, size_t)`: what a text view
/// converts to, and what `get<T>()` builds for a string.
template <typename T, typename = void> struct pv_from_text : ::rclcpp::tr::false_type {};
template <typename T>
struct pv_from_text<
    T, typename pv_void<decltype(T(static_cast<const char*>(nullptr), ::size_t{}))>::type>
    : ::rclcpp::tr::true_type {};

/// The array type a range of `E` builds: upstream's `std::vector<uint8_t>` is a
/// byte array, anything with `c_str()` a string array, and every other element
/// whatever `node_param_type` calls it. `0` for an element no array holds.
template <typename E> struct pv_array_code {
    using U = typename ::rclcpp::tr::remove_cv<E>::type;
    static constexpr int scalar = node_param_type<U>::value;
    static constexpr int value =
        ::rclcpp::tr::is_same<U, unsigned char>::value ? ::rclcpp::param_type::BYTE_ARRAY
        : pv_has_c_str<U>::value                       ? ::rclcpp::param_type::STRING_ARRAY
        : (scalar == ::rclcpp::param_type::BOOL || scalar == ::rclcpp::param_type::INTEGER ||
           scalar == ::rclcpp::param_type::DOUBLE)
            ? node_param_array_type(scalar)
            : 0;
};

/// Equality that is exact for every element type, spelled so a
/// `-Werror -Wfloat-equal` build (every PX4 module) accepts it. NaN is unequal
/// to itself, as upstream's `==` on a `std::vector<double>` answers.
template <typename A, typename B> inline bool pv_equal(const A& a, const B& b) {
    return a == b;
}
inline bool pv_equal(double a, double b) {
    return a <= b && a >= b;
}

inline ::size_t pv_strlen(const char* s) {
    ::size_t n = 0;
    if (s != nullptr) {
        while (s[n] != '\0') {
            ++n;
        }
    }
    return n;
}

inline bool pv_text_equal(const char* a, ::size_t an, const char* b, ::size_t bn) {
    if (an != bn) {
        return false;
    }
    for (::size_t i = 0; i < an; ++i) {
        if (a[i] != b[i]) {
            return false;
        }
    }
    return true;
}

} // namespace detail

/// A parameter's text, held inline: a name (`ParameterName`) or a string value
/// (`ParameterString`). See the file comment for what it offers.
template <::size_t Cap, int Kind> class ParameterText {
  public:
    using value_type = char;
    using const_iterator = const char*;
    using iterator = const char*;
    using size_type = ::size_t;

    /// The empty text.
    ParameterText() : hdr_{::rclcpp::param_type::STRING, 0} { buf_[0] = '\0'; }

    /// The characters, NUL-terminated; `""` when this is not a live text.
    const char* c_str() const { return live() ? buf_ : ""; }
    /// `c_str()`.
    const char* data() const { return c_str(); }
    /// The number of characters, not counting the terminator.
    ::size_t size() const { return live() ? hdr_.len : 0; }
    /// `size()`.
    ::size_t length() const { return size(); }
    bool empty() const { return size() == 0; }
    const char* begin() const { return c_str(); }
    const char* end() const { return c_str() + size(); }
    /// The longest text this view can hold, as the store resolved it.
    static constexpr ::size_t capacity() { return Cap; }

    /// Converts to anything constructible from `(const char*, size_t)`, which
    /// is how `std::string s = p.get_name();` compiles without this header
    /// naming `std::string`.
    template <typename S, typename = decltype(S(static_cast<const char*>(nullptr), ::size_t{}))>
    operator S() const {
        return S(c_str(), size());
    }

  private:
    friend class ParameterValue;
    friend class Parameter;
    friend struct detail::ParameterAccess;

    bool live() const { return hdr_.type == ::rclcpp::param_type::STRING; }
    /// Store `n` characters; `false`, with nothing changed, when they do not fit.
    bool assign(const char* s, ::size_t n) {
        if (n > Cap || (n > 0 && s == nullptr)) {
            return false;
        }
        for (::size_t i = 0; i < n; ++i) {
            buf_[i] = s[i];
        }
        buf_[n] = '\0';
        hdr_.type = ::rclcpp::param_type::STRING;
        hdr_.len = static_cast<uint32_t>(n);
        return true;
    }

    detail::ParameterPayloadHeader hdr_;
    char buf_[Cap + 1];
};

/// A parameter's name, as the store bounds it.
using ParameterName = ParameterText<NROS_CPP_PARAMS_MAX_NAME_BYTES, 0>;
/// A string parameter's value, as the store bounds it.
using ParameterString = ParameterText<NROS_CPP_PARAMS_MAX_STRING_VALUE_BYTES, 1>;

namespace detail {
template <typename T> struct pv_is_text : ::rclcpp::tr::false_type {};
template <::size_t C, int K> struct pv_is_text<ParameterText<C, K>> : ::rclcpp::tr::true_type {};

/// Which array type an element holds, and how many the store allows.
template <typename T> struct pv_array_slot;
template <> struct pv_array_slot<bool> {
    static constexpr int code = ::rclcpp::param_type::BOOL_ARRAY;
    static constexpr ::size_t capacity = NROS_CPP_PARAMS_MAX_ARRAY_LEN;
};
template <> struct pv_array_slot<int64_t> {
    static constexpr int code = ::rclcpp::param_type::INTEGER_ARRAY;
    static constexpr ::size_t capacity = NROS_CPP_PARAMS_MAX_ARRAY_LEN;
};
template <> struct pv_array_slot<double> {
    static constexpr int code = ::rclcpp::param_type::DOUBLE_ARRAY;
    static constexpr ::size_t capacity = NROS_CPP_PARAMS_MAX_ARRAY_LEN;
};
template <> struct pv_array_slot<uint8_t> {
    static constexpr int code = ::rclcpp::param_type::BYTE_ARRAY;
    static constexpr ::size_t capacity = NROS_CPP_PARAMS_MAX_BYTE_ARRAY_BYTES;
};
template <> struct pv_array_slot<ParameterString> {
    static constexpr int code = ::rclcpp::param_type::STRING_ARRAY;
    static constexpr ::size_t capacity = NROS_CPP_PARAMS_MAX_STRING_ARRAY_LEN;
};
} // namespace detail

/// An array parameter's elements, held inline. See the file comment for what
/// it offers.
template <typename T> class ParameterArray {
  public:
    using value_type = T;
    using const_iterator = const T*;
    using iterator = const T*;
    using size_type = ::size_t;

    /// The empty array.
    ParameterArray() : hdr_{detail::pv_array_slot<T>::code, 0} {}

    ::size_t size() const { return live() ? hdr_.len : 0; }
    bool empty() const { return size() == 0; }
    const T* data() const { return buf_; }
    const T* begin() const { return buf_; }
    const T* end() const { return buf_ + size(); }
    /// Element `i`; `i` must be below `size()`, as with upstream's vector.
    const T& operator[](::size_t i) const { return buf_[i]; }
    const T& front() const { return buf_[0]; }
    const T& back() const { return buf_[size() - 1]; }
    /// The most elements this view can hold, as the store resolved it.
    static constexpr ::size_t capacity() { return detail::pv_array_slot<T>::capacity; }

    /// Converts to anything constructible from an iterator pair, which is how
    /// `std::vector<double> v = p.as_double_array();` compiles without this
    /// header naming `std::vector`.
    template <typename C, typename = decltype(C(static_cast<const T*>(nullptr),
                                                static_cast<const T*>(nullptr)))>
    operator C() const {
        return C(begin(), end());
    }

  private:
    friend class ParameterValue;
    friend struct detail::ParameterAccess;

    bool live() const { return hdr_.type == detail::pv_array_slot<T>::code; }

    detail::ParameterPayloadHeader hdr_;
    T buf_[detail::pv_array_slot<T>::capacity];
};

namespace detail {
template <typename T> struct pv_is_array_view : ::rclcpp::tr::false_type {};
template <typename T> struct pv_is_array_view<ParameterArray<T>> : ::rclcpp::tr::true_type {};

template <typename A, typename R> inline bool pv_range_equal(const A& a, const R& r) {
    ::size_t i = 0;
    for (auto it = r.begin(); it != r.end(); ++it, ++i) {
        if (i >= a.size() || !pv_equal(a[i], *it)) {
            return false;
        }
    }
    return i == a.size();
}

template <typename T, int Category> struct param_value_get_by;
template <typename T> struct param_value_get;
} // namespace detail

// --- comparisons and the deduced string operators -----------------------------

template <::size_t C, int K> inline bool operator==(const ParameterText<C, K>& a, const char* b) {
    return detail::pv_text_equal(a.c_str(), a.size(), b != nullptr ? b : "", detail::pv_strlen(b));
}
template <::size_t C, int K> inline bool operator==(const char* b, const ParameterText<C, K>& a) {
    return a == b;
}
template <::size_t C, int K> inline bool operator!=(const ParameterText<C, K>& a, const char* b) {
    return !(a == b);
}
template <::size_t C, int K> inline bool operator!=(const char* b, const ParameterText<C, K>& a) {
    return !(a == b);
}
/// Against anything with `c_str()` and `size()`: `std::string`, another view.
template <::size_t C, int K, typename S,
          typename = typename ::rclcpp::tr::enable_if<detail::pv_has_c_str<S>::value>::type>
inline bool operator==(const ParameterText<C, K>& a, const S& b) {
    return detail::pv_text_equal(a.c_str(), a.size(), b.c_str(), b.size());
}
template <typename S, ::size_t C, int K,
          typename = typename ::rclcpp::tr::enable_if<detail::pv_has_c_str<S>::value &&
                                                      !detail::pv_is_text<S>::value>::type>
inline bool operator==(const S& b, const ParameterText<C, K>& a) {
    return a == b;
}
template <::size_t C, int K, typename S,
          typename = typename ::rclcpp::tr::enable_if<detail::pv_has_c_str<S>::value>::type>
inline bool operator!=(const ParameterText<C, K>& a, const S& b) {
    return !(a == b);
}
template <typename S, ::size_t C, int K,
          typename = typename ::rclcpp::tr::enable_if<detail::pv_has_c_str<S>::value &&
                                                      !detail::pv_is_text<S>::value>::type>
inline bool operator!=(const S& b, const ParameterText<C, K>& a) {
    return !(a == b);
}

/// Against any range: `std::vector`, another view.
template <typename T, typename R,
          typename = typename ::rclcpp::tr::enable_if<detail::pv_is_range<R>::value>::type>
inline bool operator==(const ParameterArray<T>& a, const R& r) {
    return detail::pv_range_equal(a, r);
}
template <typename R, typename T,
          typename = typename ::rclcpp::tr::enable_if<detail::pv_is_range<R>::value &&
                                                      !detail::pv_is_array_view<R>::value>::type>
inline bool operator==(const R& r, const ParameterArray<T>& a) {
    return a == r;
}
template <typename T, typename R,
          typename = typename ::rclcpp::tr::enable_if<detail::pv_is_range<R>::value>::type>
inline bool operator!=(const ParameterArray<T>& a, const R& r) {
    return !(a == r);
}
template <typename R, typename T,
          typename = typename ::rclcpp::tr::enable_if<detail::pv_is_range<R>::value &&
                                                      !detail::pv_is_array_view<R>::value>::type>
inline bool operator!=(const R& r, const ParameterArray<T>& a) {
    return !(a == r);
}

/// `s + view` and `view + s` for a string type that already concatenates with
/// a `const char*` (`std::string` does).
template <typename S, ::size_t C, int K,
          typename = typename ::rclcpp::tr::enable_if<detail::pv_has_c_str<S>::value &&
                                                      !detail::pv_is_text<S>::value>::type>
inline auto operator+(const S& s, const ParameterText<C, K>& t) -> decltype(s + t.c_str()) {
    return s + t.c_str();
}
template <::size_t C, int K, typename S,
          typename = typename ::rclcpp::tr::enable_if<detail::pv_has_c_str<S>::value &&
                                                      !detail::pv_is_text<S>::value>::type>
inline auto operator+(const ParameterText<C, K>& t, const S& s)
    -> decltype(S(t.c_str(), t.size()) + s) {
    return S(t.c_str(), t.size()) + s;
}

/// `rclcpp::ParameterValue` — a value of any parameter type.
class ParameterValue {
  public:
    /// A value of type `PARAMETER_NOT_SET`.
    ParameterValue() : bool_(false), integer_(0), double_(0.0), u_() {}
    explicit ParameterValue(bool v) : ParameterValue() {
        set_type(PARAMETER_BOOL);
        bool_ = v;
    }
    explicit ParameterValue(int v) : ParameterValue(static_cast<long long>(v)) {}
    explicit ParameterValue(long v) : ParameterValue(static_cast<long long>(v)) {}
    explicit ParameterValue(long long v) : ParameterValue() {
        set_type(PARAMETER_INTEGER);
        integer_ = static_cast<int64_t>(v);
    }
    explicit ParameterValue(float v) : ParameterValue(static_cast<double>(v)) {}
    explicit ParameterValue(double v) : ParameterValue() {
        set_type(PARAMETER_DOUBLE);
        double_ = v;
    }
    /// A string value. Without this a string literal would pick the `bool`
    /// constructor through the pointer conversion. A null pointer is `""`.
    explicit ParameterValue(const char* v) : ParameterValue() {
        set_string(v, detail::pv_strlen(v));
    }
    /// A string value from anything with `c_str()` and `size()`.
    template <typename S,
              typename ::rclcpp::tr::enable_if<detail::pv_has_c_str<S>::value, int>::type = 0>
    explicit ParameterValue(const S& v) : ParameterValue() {
        set_string(v.c_str(), v.size());
    }
    /// An array value from any range of elements a parameter array holds:
    /// `std::vector<double>` is a double array, `std::vector<uint8_t>` a byte
    /// array, a range of strings a string array.
    template <typename R, typename ::rclcpp::tr::enable_if<
                              detail::pv_is_range<R>::value && !detail::pv_has_c_str<R>::value &&
                                  detail::pv_array_code<typename R::value_type>::value != 0,
                              long>::type = 0>
    explicit ParameterValue(const R& r) : ParameterValue() {
        if (!put(r, detail::pv_code<detail::pv_array_code<typename R::value_type>::value>())) {
            set_not_set();
        }
    }

    /// The value's type.
    ParameterType get_type() const { return static_cast<ParameterType>(u_.hdr.type); }

    /// The bool value; `false` for any other type.
    bool as_bool() const { return get_type() == PARAMETER_BOOL ? bool_ : false; }
    /// The integer value; `0` for any other type.
    int64_t as_int() const { return get_type() == PARAMETER_INTEGER ? integer_ : 0; }
    /// The double value; `0.0` for any other type.
    double as_double() const { return get_type() == PARAMETER_DOUBLE ? double_ : 0.0; }
    /// The string value; empty for any other type.
    const ParameterString& as_string() const { return u_.str; }
    /// The byte array; empty for any other type.
    const ParameterArray<uint8_t>& as_byte_array() const { return u_.bytes; }
    /// The bool array; empty for any other type.
    const ParameterArray<bool>& as_bool_array() const { return u_.bools; }
    /// The integer array; empty for any other type.
    const ParameterArray<int64_t>& as_integer_array() const { return u_.ints; }
    /// The double array; empty for any other type.
    const ParameterArray<double>& as_double_array() const { return u_.doubles; }
    /// The string array; empty for any other type.
    const ParameterArray<ParameterString>& as_string_array() const { return u_.strings; }

    /// `get<T>()` — the value as `T`: `bool`, any integer, any floating-point
    /// type, anything built from `(const char*, size_t)` for a string, and any
    /// container with `value_type` and `push_back` for an array.
    template <typename T> T get() const { return detail::param_value_get<T>::get(*this); }

    bool operator==(const ParameterValue& o) const {
        if (u_.hdr.type != o.u_.hdr.type) {
            return false;
        }
        switch (get_type()) {
        case PARAMETER_BOOL:
            return bool_ == o.bool_;
        case PARAMETER_INTEGER:
            return integer_ == o.integer_;
        case PARAMETER_DOUBLE:
            return detail::pv_equal(double_, o.double_);
        case PARAMETER_STRING:
            return as_string() == o.as_string();
        case PARAMETER_BYTE_ARRAY:
            return as_byte_array() == o.as_byte_array();
        case PARAMETER_BOOL_ARRAY:
            return as_bool_array() == o.as_bool_array();
        case PARAMETER_INTEGER_ARRAY:
            return as_integer_array() == o.as_integer_array();
        case PARAMETER_DOUBLE_ARRAY:
            return as_double_array() == o.as_double_array();
        case PARAMETER_STRING_ARRAY:
            return as_string_array() == o.as_string_array();
        default:
            return true;
        }
    }
    bool operator!=(const ParameterValue& o) const { return !(*this == o); }

  private:
    friend class Parameter;
    friend struct detail::ParameterAccess;

    /// Every payload, overlaid. Each begins with a `ParameterPayloadHeader`,
    /// so `hdr.type` reads the same tag through any of them, and a view of the
    /// wrong type sees a tag that is not its own and answers empty.
    union Payload {
        Payload() : hdr{PARAMETER_NOT_SET, 0} {}
        detail::ParameterPayloadHeader hdr;
        ParameterString str;
        ParameterArray<uint8_t> bytes;
        ParameterArray<bool> bools;
        ParameterArray<int64_t> ints;
        ParameterArray<double> doubles;
        ParameterArray<ParameterString> strings;
    };

    void set_type(int32_t t) {
        u_.hdr.type = t;
        u_.hdr.len = 0;
    }
    void set_not_set() { set_type(PARAMETER_NOT_SET); }
    void set_string(const char* s, ::size_t n) {
        if (!u_.str.assign(s, n)) {
            set_not_set();
        }
    }
    /// Copy `[first, last)` into `a`; `false` when it holds more than `a` can.
    template <typename T, typename I> static bool fill(ParameterArray<T>& a, I first, I last) {
        ::size_t n = 0;
        for (I it = first; it != last; ++it, ++n) {
            if (n >= ParameterArray<T>::capacity()) {
                return false;
            }
            a.buf_[n] = static_cast<T>(*it);
        }
        a.hdr_.type = detail::pv_array_slot<T>::code;
        a.hdr_.len = static_cast<uint32_t>(n);
        return true;
    }
    template <typename R> bool put(const R& r, detail::pv_code<::rclcpp::param_type::BYTE_ARRAY>) {
        return fill(u_.bytes, r.begin(), r.end());
    }
    template <typename R> bool put(const R& r, detail::pv_code<::rclcpp::param_type::BOOL_ARRAY>) {
        return fill(u_.bools, r.begin(), r.end());
    }
    template <typename R>
    bool put(const R& r, detail::pv_code<::rclcpp::param_type::INTEGER_ARRAY>) {
        return fill(u_.ints, r.begin(), r.end());
    }
    template <typename R>
    bool put(const R& r, detail::pv_code<::rclcpp::param_type::DOUBLE_ARRAY>) {
        return fill(u_.doubles, r.begin(), r.end());
    }
    template <typename R>
    bool put(const R& r, detail::pv_code<::rclcpp::param_type::STRING_ARRAY>) {
        ::size_t n = 0;
        for (auto it = r.begin(); it != r.end(); ++it, ++n) {
            if (n >= ParameterArray<ParameterString>::capacity() ||
                !u_.strings.buf_[n].assign((*it).c_str(), (*it).size())) {
                return false;
            }
        }
        u_.strings.hdr_.type = PARAMETER_STRING_ARRAY;
        u_.strings.hdr_.len = static_cast<uint32_t>(n);
        return true;
    }

    bool bool_;
    int64_t integer_;
    double double_;
    Payload u_;
};

/// `rclcpp::Parameter` — a name plus a `ParameterValue`.
class Parameter {
  public:
    /// An unnamed `PARAMETER_NOT_SET` parameter.
    Parameter() : name_(), value_() {}
    /// A named `PARAMETER_NOT_SET` parameter.
    explicit Parameter(const char* name) : Parameter() { set_name(name, detail::pv_strlen(name)); }
    /// `Parameter(name, value)` for a `ParameterValue` or anything one is
    /// constructible from. The value is written into this parameter in place,
    /// never built as a temporary first (see `detail::ParameterAccess`).
    template <typename T> Parameter(const char* name, const T& value);
    /// The same two, with a name that has `c_str()` and `size()` (`std::string`).
    template <typename S,
              typename = typename ::rclcpp::tr::enable_if<detail::pv_has_c_str<S>::value>::type>
    explicit Parameter(const S& name) : Parameter() {
        set_name(name.c_str(), name.size());
    }
    template <typename S, typename T,
              typename = typename ::rclcpp::tr::enable_if<detail::pv_has_c_str<S>::value>::type>
    Parameter(const S& name, const T& value);

    /// The proposed write an on-set callback sees, as a `Parameter`. Nothing
    /// allocates. A string array's write carries no elements (see
    /// `nros_cpp_param_write_t`), so that callback sees the name and the type.
    static Parameter from_write(const ParameterWrite& w);

    const ParameterName& get_name() const { return name_; }
    ParameterType get_type() const { return value_.get_type(); }
    const char* get_type_name() const {
        switch (get_type()) {
        case PARAMETER_BOOL:
            return "bool";
        case PARAMETER_INTEGER:
            return "integer";
        case PARAMETER_DOUBLE:
            return "double";
        case PARAMETER_STRING:
            return "string";
        case PARAMETER_BYTE_ARRAY:
            return "byte_array";
        case PARAMETER_BOOL_ARRAY:
            return "bool_array";
        case PARAMETER_INTEGER_ARRAY:
            return "integer_array";
        case PARAMETER_DOUBLE_ARRAY:
            return "double_array";
        case PARAMETER_STRING_ARRAY:
            return "string_array";
        default:
            return "not set";
        }
    }
    const ParameterValue& get_parameter_value() const { return value_; }
    bool as_bool() const { return value_.as_bool(); }
    int64_t as_int() const { return value_.as_int(); }
    double as_double() const { return value_.as_double(); }
    const ParameterString& as_string() const { return value_.as_string(); }
    const ParameterArray<uint8_t>& as_byte_array() const { return value_.as_byte_array(); }
    const ParameterArray<bool>& as_bool_array() const { return value_.as_bool_array(); }
    const ParameterArray<int64_t>& as_integer_array() const { return value_.as_integer_array(); }
    const ParameterArray<double>& as_double_array() const { return value_.as_double_array(); }
    const ParameterArray<ParameterString>& as_string_array() const {
        return value_.as_string_array();
    }
    /// `get_value<T>()` — `ParameterValue::get<T>()` on this parameter's value.
    template <typename T> T get_value() const { return value_.template get<T>(); }

    bool operator==(const Parameter& o) const {
        return get_name() == o.get_name() && value_ == o.value_;
    }
    bool operator!=(const Parameter& o) const { return !(*this == o); }

  private:
    friend struct detail::ParameterAccess;

    /// Name the parameter; an over-long name leaves it unnamed and not set.
    bool set_name(const char* s, ::size_t n) {
        if (name_.assign(s != nullptr ? s : "", n)) {
            return true;
        }
        (void)name_.assign("", 0);
        value_.set_not_set();
        return false;
    }
    ParameterName name_;
    ParameterValue value_;
};

namespace detail {

/// How nano-ros's own node code fills a caller's `Parameter` or
/// `ParameterValue` IN PLACE. A value is as large as the store's largest slot
/// (about 8.5 KiB at the defaults), so building one as a local and copying it
/// out puts that much on the calling task's stack, once per temporary; on
/// Cortex-M that is a real frame. Every fill below writes straight into the
/// object the caller already holds.
struct ParameterAccess {
    /// Name `p` and clear its value. An over-long name leaves it unnamed and
    /// not set, and answers `false`.
    static bool name(Parameter& p, const char* s, ::size_t n) {
        p.value_.set_not_set();
        return p.set_name(s, n);
    }
    template <typename S, typename ::rclcpp::tr::enable_if<pv_has_c_str<S>::value, int>::type = 0>
    static bool name(Parameter& p, const S& s) {
        return name(p, s.c_str(), s.size());
    }
    static bool name(Parameter& p, const char* s) { return name(p, s, pv_strlen(s)); }
    /// The value `p` holds, to fill in place.
    static ParameterValue& value(Parameter& p) { return p.value_; }

    /// Write `x` into `v`: a `ParameterValue` (copied), a bool, any integer,
    /// any floating-point number, a `const char*` or anything with `c_str()`,
    /// or a range a parameter array holds. What `ParameterValue`'s
    /// constructors accept, without building one.
    template <typename X> static void set(ParameterValue& v, const X& x) {
        put(v, x, pv_code<category<X>::value>());
    }
    static void set_not_set(ParameterValue& v) { v.set_not_set(); }

    /// Name `p` and give it `x`; `false` when the name does not fit.
    template <typename N, typename X> static bool assign(Parameter& p, const N& n, const X& x) {
        if (!name(p, n)) {
            return false;
        }
        set(p.value_, x);
        return true;
    }

    /// The store's proposed write, as a value.
    static void value_from_write(const ParameterWrite& w, ParameterValue& v) {
        const ::size_t n = w.array_len;
        switch (w.param_type) {
        case PARAMETER_BOOL:
            set(v, w.bool_value);
            break;
        case PARAMETER_INTEGER:
            set(v, w.integer_value);
            break;
        case PARAMETER_DOUBLE:
            set(v, w.double_value);
            break;
        case PARAMETER_STRING:
            set(v, w.string_value);
            break;
        case PARAMETER_BYTE_ARRAY:
            array(v, v.u_.bytes, w.byte_array, n);
            break;
        case PARAMETER_BOOL_ARRAY:
            array(v, v.u_.bools, w.bool_array, n);
            break;
        case PARAMETER_INTEGER_ARRAY:
            array(v, v.u_.ints, w.integer_array, n);
            break;
        case PARAMETER_DOUBLE_ARRAY:
            array(v, v.u_.doubles, w.double_array, n);
            break;
        case PARAMETER_STRING_ARRAY:
            // The write carries no elements (see `nros_cpp_param_write_t`).
            v.set_type(PARAMETER_STRING_ARRAY);
            break;
        default:
            v.set_not_set();
            break;
        }
    }
    /// The store's proposed write, as a named parameter.
    static void from_write(const ParameterWrite& w, Parameter& p) {
        if (name(p, w.name)) {
            value_from_write(w, p.value_);
        }
    }

    // The value-object parameter surface, freestanding. The
    // store is read straight into a value's own storage and written from it:
    // no `std` type, and no second copy of a payload on the stack.

    /// Read parameter `name`, whose store type is `type`, into `v`. `false`,
    /// with `v` not set, when the store refuses the read or the type has no
    /// store form (a byte array).
    static bool read(const nros_cpp_node_t* h, const char* name, int32_t type, ParameterValue& v) {
        v.set_not_set();
        switch (type) {
        case PARAMETER_BOOL: {
            bool x = false;
            if (nros_cpp_node_get_param_bool(h, name, &x) != NROS_CPP_RET_OK) {
                return false;
            }
            set(v, x);
            return true;
        }
        case PARAMETER_INTEGER: {
            int64_t x = 0;
            if (nros_cpp_node_get_param_integer(h, name, &x) != NROS_CPP_RET_OK) {
                return false;
            }
            set(v, x);
            return true;
        }
        case PARAMETER_DOUBLE: {
            double x = 0.0;
            if (nros_cpp_node_get_param_double(h, name, &x) != NROS_CPP_RET_OK) {
                return false;
            }
            set(v, x);
            return true;
        }
        case PARAMETER_STRING: {
            ParameterString& t = v.u_.str;
            if (nros_cpp_node_get_param_string(h, name, t.buf_, sizeof t.buf_) != NROS_CPP_RET_OK) {
                return false;
            }
            t.hdr_.type = PARAMETER_STRING;
            t.hdr_.len = static_cast<uint32_t>(pv_strlen(t.buf_));
            return true;
        }
        case PARAMETER_BOOL_ARRAY:
            return read_array(h, name, v.u_.bools, &nros_cpp_node_get_param_bool_array);
        case PARAMETER_INTEGER_ARRAY:
            return read_array(h, name, v.u_.ints, &nros_cpp_node_get_param_integer_array);
        case PARAMETER_DOUBLE_ARRAY:
            return read_array(h, name, v.u_.doubles, &nros_cpp_node_get_param_double_array);
        case PARAMETER_STRING_ARRAY:
            return read_strings(h, name, v.u_.strings);
        default:
            return false;
        }
    }

    /// Declare parameter `name` with `v` as its default. The store's answer;
    /// `NROS_CPP_RET_INVALID_ARGUMENT` for a value with no store form (not
    /// set, or a byte array).
    static nros_cpp_ret_t declare(const nros_cpp_node_t* h, const char* name,
                                  const ParameterValue& v) {
        switch (v.get_type()) {
        case PARAMETER_BOOL:
            return nros_cpp_node_declare_param_bool(h, name, v.as_bool());
        case PARAMETER_INTEGER:
            return nros_cpp_node_declare_param_integer(h, name, v.as_int());
        case PARAMETER_DOUBLE:
            return nros_cpp_node_declare_param_double(h, name, v.as_double());
        case PARAMETER_STRING:
            return nros_cpp_node_declare_param_string(h, name, v.as_string().c_str());
        case PARAMETER_BOOL_ARRAY:
            return nros_cpp_node_declare_param_bool_array(h, name, v.u_.bools.buf_,
                                                          v.u_.bools.size());
        case PARAMETER_INTEGER_ARRAY:
            return nros_cpp_node_declare_param_integer_array(h, name, v.u_.ints.buf_,
                                                             v.u_.ints.size());
        case PARAMETER_DOUBLE_ARRAY:
            return nros_cpp_node_declare_param_double_array(h, name, v.u_.doubles.buf_,
                                                            v.u_.doubles.size());
        case PARAMETER_STRING_ARRAY: {
            const ParameterArray<ParameterString>& a = v.u_.strings;
            const char* ptrs[ParameterArray<ParameterString>::capacity()];
            for (::size_t i = 0; i < a.size(); ++i) {
                ptrs[i] = a.buf_[i].c_str();
            }
            return nros_cpp_node_declare_param_string_array(h, name, ptrs, a.size());
        }
        default:
            return NROS_CPP_RET_INVALID_ARGUMENT;
        }
    }

  private:
    template <typename T>
    using get_array_fn = nros_cpp_ret_t (*)(const nros_cpp_node_t*, const char*, T*, ::size_t,
                                            ::size_t*);

    /// An array read straight into `a`'s elements.
    template <typename T>
    static bool read_array(const nros_cpp_node_t* h, const char* name, ParameterArray<T>& a,
                           get_array_fn<T> fn) {
        ::size_t len = 0;
        if (fn(h, name, a.buf_, ParameterArray<T>::capacity(), &len) != NROS_CPP_RET_OK ||
            len > ParameterArray<T>::capacity()) {
            return false;
        }
        a.hdr_.type = pv_array_slot<T>::code;
        a.hdr_.len = static_cast<uint32_t>(len);
        return true;
    }

    /// A string array, read into `a`'s own bytes and unpacked there.
    ///
    /// The store answers with ONE packed text, each element followed by its
    /// NUL. That text is read over `a`'s element storage, which is larger than
    /// any text the elements can hold, and each element is then moved into its
    /// slot from the LAST down. Element `i`'s slot starts at or after where its
    /// packed text starts (each packed element is at most a slot's character
    /// room), and every earlier text ends before that, so moving downward never
    /// overwrites a text not yet moved -- and no scratch copy of the whole
    /// array (`capacity * (max string + 1)` bytes) sits on the stack.
    static bool read_strings(const nros_cpp_node_t* h, const char* name,
                             ParameterArray<ParameterString>& a) {
        constexpr ::size_t cap = ParameterArray<ParameterString>::capacity();
        char* raw = reinterpret_cast<char*>(a.buf_);
        ::size_t count = 0;
        ::size_t bytes = 0;
        if (nros_cpp_node_get_param_string_array(h, name, raw, sizeof a.buf_, &count, &bytes) !=
                NROS_CPP_RET_OK ||
            count > cap || bytes > sizeof a.buf_) {
            return false;
        }
        ::size_t start[cap > 0 ? cap : 1];
        ::size_t len[cap > 0 ? cap : 1];
        ::size_t at = 0;
        for (::size_t i = 0; i < count; ++i) {
            start[i] = at;
            len[i] = 0;
            while (at + len[i] < bytes && raw[at + len[i]] != '\0') {
                ++len[i];
            }
            if (len[i] > ParameterString::capacity()) {
                return false;
            }
            at += len[i] + 1;
        }
        for (::size_t k = count; k > 0; --k) {
            const ::size_t i = k - 1;
            ParameterString& e = a.buf_[i];
            // Backwards, because the slot may overlap its own packed text.
            for (::size_t j = len[i]; j > 0; --j) {
                e.buf_[j - 1] = raw[start[i] + j - 1];
            }
            e.buf_[len[i]] = '\0';
            e.hdr_.type = PARAMETER_STRING;
            e.hdr_.len = static_cast<uint32_t>(len[i]);
        }
        a.hdr_.type = PARAMETER_STRING_ARRAY;
        a.hdr_.len = static_cast<uint32_t>(count);
        return true;
    }

    /// Tags for `put`: the parameter-type codes for scalars and text, a code
    /// no type uses for a whole `ParameterValue`, and an array's code plus 100.
    static constexpr int copy_code = 99;
    template <typename U, bool IsRange> struct range_code {
        static constexpr int value = 0;
    };
    template <typename U> struct range_code<U, true> {
        static constexpr int value = pv_array_code<typename U::value_type>::value == 0
                                         ? 0
                                         : pv_array_code<typename U::value_type>::value + 100;
    };
    template <typename X> struct category {
        using U = typename ::rclcpp::tr::decay<X>::type;
        static constexpr int scalar = node_param_type<U>::value;
        static constexpr int value =
            ::rclcpp::tr::is_same<U, ParameterValue>::value ? copy_code
            : (scalar == ::rclcpp::param_type::BOOL || scalar == ::rclcpp::param_type::INTEGER ||
               scalar == ::rclcpp::param_type::DOUBLE)
                ? scalar
            : (::rclcpp::tr::is_same<U, const char*>::value ||
               ::rclcpp::tr::is_same<U, char*>::value || pv_has_c_str<U>::value)
                ? ::rclcpp::param_type::STRING
                : range_code<U, pv_is_range<U>::value>::value;
    };
    template <typename X> static void put(ParameterValue& v, const X& x, pv_code<copy_code>) {
        v = x;
    }
    template <typename X>
    static void put(ParameterValue& v, const X& x, pv_code<::rclcpp::param_type::BOOL>) {
        v.set_type(PARAMETER_BOOL);
        v.bool_ = static_cast<bool>(x);
    }
    template <typename X>
    static void put(ParameterValue& v, const X& x, pv_code<::rclcpp::param_type::INTEGER>) {
        v.set_type(PARAMETER_INTEGER);
        v.integer_ = static_cast<int64_t>(x);
    }
    template <typename X>
    static void put(ParameterValue& v, const X& x, pv_code<::rclcpp::param_type::DOUBLE>) {
        v.set_type(PARAMETER_DOUBLE);
        v.double_ = static_cast<double>(x);
    }
    template <typename X>
    static void put(ParameterValue& v, const X& x, pv_code<::rclcpp::param_type::STRING>) {
        text(v, x);
    }
    static void text(ParameterValue& v, const char* x) { v.set_string(x, pv_strlen(x)); }
    template <typename S, typename ::rclcpp::tr::enable_if<pv_has_c_str<S>::value, int>::type = 0>
    static void text(ParameterValue& v, const S& x) {
        v.set_string(x.c_str(), x.size());
    }
    template <typename X, int C, typename ::rclcpp::tr::enable_if<(C > 100), int>::type = 0>
    static void put(ParameterValue& v, const X& x, pv_code<C>) {
        if (!v.put(x, pv_code<C - 100>())) {
            v.set_not_set();
        }
    }

    template <typename T>
    static void array(ParameterValue& v, ParameterArray<T>& a, const T* src, ::size_t n) {
        if (src == nullptr) {
            n = 0;
        }
        if (!ParameterValue::fill(a, src, src + n)) {
            v.set_not_set();
        }
    }
};

} // namespace detail

inline Parameter Parameter::from_write(const ParameterWrite& w) {
    Parameter p;
    detail::ParameterAccess::from_write(w, p);
    return p;
}

template <typename T> inline Parameter::Parameter(const char* name, const T& value) : Parameter() {
    (void)detail::ParameterAccess::assign(*this, name, value);
}
template <typename S, typename T, typename>
inline Parameter::Parameter(const S& name, const T& value) : Parameter() {
    (void)detail::ParameterAccess::assign(*this, name, value);
}

namespace detail {

/// What `get<T>()` reads `T` as: a scalar by the parameter-type table, a
/// string for anything built from `(const char*, size_t)`, an array for any
/// other range, and nothing (`0`, a compile error) for the rest.
constexpr int pv_get_array = 100;
template <typename T> struct pv_get_category {
    static constexpr int scalar = node_param_type<T>::value;
    static constexpr int value =
        (scalar == ::rclcpp::param_type::BOOL || scalar == ::rclcpp::param_type::INTEGER ||
         scalar == ::rclcpp::param_type::DOUBLE)
            ? scalar
        : pv_from_text<T>::value ? ::rclcpp::param_type::STRING
        : pv_is_range<T>::value  ? pv_get_array
                                 : 0;
};

template <typename T> struct param_value_get_by<T, ::rclcpp::param_type::BOOL> {
    static T get(const ParameterValue& v) { return v.as_bool(); }
};
template <typename T> struct param_value_get_by<T, ::rclcpp::param_type::INTEGER> {
    static T get(const ParameterValue& v) { return static_cast<T>(v.as_int()); }
};
template <typename T> struct param_value_get_by<T, ::rclcpp::param_type::DOUBLE> {
    static T get(const ParameterValue& v) { return static_cast<T>(v.as_double()); }
};
template <typename T> struct param_value_get_by<T, ::rclcpp::param_type::STRING> {
    static T get(const ParameterValue& v) {
        const ParameterString& s = v.as_string();
        return T(s.c_str(), s.size());
    }
};

template <typename T, typename E, typename A> inline void pv_append(T& out, const A& a) {
    for (::size_t i = 0; i < a.size(); ++i) {
        out.push_back(static_cast<E>(a[i]));
    }
}
template <typename T, typename E> struct pv_get_array_of {
    /// Numbers: element by element from the array `E` maps to
    /// (`std::vector<int>` from the integer array, `std::vector<uint8_t>` from
    /// the byte array).
    static T get(const ParameterValue& v, ::rclcpp::tr::false_type) {
        T out;
        switch (pv_array_code<E>::value) {
        case ::rclcpp::param_type::BYTE_ARRAY:
            pv_append<T, E>(out, v.as_byte_array());
            break;
        case ::rclcpp::param_type::BOOL_ARRAY:
            pv_append<T, E>(out, v.as_bool_array());
            break;
        case ::rclcpp::param_type::DOUBLE_ARRAY:
            pv_append<T, E>(out, v.as_double_array());
            break;
        default:
            pv_append<T, E>(out, v.as_integer_array());
            break;
        }
        return out;
    }
    /// Strings: each element built from `(const char*, size_t)`.
    static T get(const ParameterValue& v, ::rclcpp::tr::true_type) {
        T out;
        const ParameterArray<ParameterString>& a = v.as_string_array();
        for (::size_t i = 0; i < a.size(); ++i) {
            out.push_back(E(a[i].c_str(), a[i].size()));
        }
        return out;
    }
};
template <typename T> struct param_value_get_by<T, pv_get_array> {
    static T get(const ParameterValue& v) {
        using E = typename T::value_type;
        return pv_get_array_of<T, E>::get(
            v, ::rclcpp::tr::integral_constant<bool, pv_from_text<E>::value>());
    }
};

/// Anything else is a compile error here: there is no `get` for category 0.
template <typename T> struct param_value_get : param_value_get_by<T, pv_get_category<T>::value> {};
template <> struct param_value_get<ParameterValue> {
    static ParameterValue get(const ParameterValue& v) { return v; }
};

} // namespace detail

#ifdef NROS_CPP_STD // hosted-family: parameter-interop
/// `"prefix" + p.get_name()`: only a `std::string` can be that expression's
/// result, so it exists only on the porting surface.
template <::size_t C, int K>
inline ::std::string operator+(const char* s, const ParameterText<C, K>& t) {
    return ::std::string(s != nullptr ? s : "") + t.c_str();
}
template <::size_t C, int K>
inline ::std::string operator+(const ParameterText<C, K>& t, const char* s) {
    return ::std::string(t.c_str(), t.size()) + (s != nullptr ? s : "");
}
#endif

} // namespace rclcpp

#endif // NROS_RCLCPP_PARAMETER_VALUE_HPP

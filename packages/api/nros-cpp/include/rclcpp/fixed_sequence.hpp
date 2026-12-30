// nros-cpp: FixedSequence — fixed-capacity sequence container
// Freestanding C++14 — no exceptions, no STL required; converts to and from
// `std::vector` (and any range) without naming it
//
// Memory layout is repr(C) compatible: identical to { uint32_t size; T data[N]; }.
// Used by codegen-generated message structs for sequence fields.

/**
 * @file fixed_sequence.hpp
 * @ingroup grp_support
 * @brief `rclcpp::FixedSequence<T,N>` — fixed-capacity sequence container.
 */

#ifndef NROS_RCLCPP_FIXED_SEQUENCE_HPP
#define NROS_RCLCPP_FIXED_SEQUENCE_HPP

#include <cstddef>
#include <cstdint>

#include "rclcpp/detail/capacity_report.hpp"
#include "rclcpp/detail/traits.hpp"

namespace rclcpp {

template <typename T, size_t N> struct FixedSequence;

namespace detail {
template <typename T> T&& fs_declval() noexcept;
template <typename T> struct is_fixed_sequence : ::rclcpp::tr::false_type {};
template <typename T, size_t N>
struct is_fixed_sequence<FixedSequence<T, N>> : ::rclcpp::tr::true_type {};
/// `R` is a range whose elements convert to `T`: `std::vector<T>`, another
/// sequence, anything with `begin()` / `end()`.
template <typename R, typename T>
using fs_range_t = decltype(static_cast<T>(*fs_declval<const R&>().begin()),
                            fs_declval<const R&>().begin() != fs_declval<const R&>().end());
/// `It` is an iterator whose elements convert to `T`.
template <typename It, typename T>
using fs_iterator_t = decltype(static_cast<T>(*fs_declval<It&>()), ++fs_declval<It&>(),
                               fs_declval<It&>() != fs_declval<It&>());
} // namespace detail

/// Fixed-capacity sequence container.
///
/// Wraps a `uint32_t size` + `T data[N]` pair with push/access methods.
/// Memory layout is identical to `struct { uint32_t size; T data[N]; }`,
/// so the type is C-ABI compatible with the runtime.
///
/// Usage:
/// ```cpp
/// rclcpp::FixedSequence<int32_t, 64> values;
/// values.push_back(42);
/// values.push_back(7);
/// for (uint32_t i = 0; i < values.length(); ++i) {
///     printf("values[%u] = %d\n", i, values[i]);
/// }
/// ```
template <typename T, size_t N> struct FixedSequence {
    uint32_t size_;
    T data[N];

    /// `std::vector`'s member types, which ported code names
    /// (`decltype(msg.points)::value_type`).
    using value_type = T;
    using size_type = size_t;
    using difference_type = ptrdiff_t;
    using reference = T&;
    using const_reference = const T&;
    using pointer = T*;
    using const_pointer = const T*;
    using iterator = T*;
    using const_iterator = const T*;

    /// Default constructor — empty sequence.
    FixedSequence() : size_(0), data{} {}

    // ---- stock ROS interop --------------------------------------------------
    //
    // In stock ROS this field is a `std::vector<T>`, so ported code copies it
    // into and out of vectors (`lane_ids.push_back(point.lane_ids)`,
    // `point.lane_ids = ids;`). Every way in keeps the first `N` elements and
    // REPORTS the rest (`detail::report_capacity_overflow`), never drops them
    // silently; the ones that can answer also return `false`.

    /// From any range whose elements convert to `T` (`std::vector<T>`, a
    /// sequence of another capacity).
    template <typename R, typename = detail::fs_range_t<R, T>,
              typename = typename ::rclcpp::tr::enable_if<
                  !::rclcpp::tr::is_same<R, FixedSequence>::value>::type>
    FixedSequence(const R& r) : size_(0), data{} {
        (void)assign(r.begin(), r.end());
    }
    /// From an iterator range.
    template <typename It, typename = detail::fs_iterator_t<It, T>>
    FixedSequence(It first, It last) : size_(0), data{} {
        (void)assign(first, last);
    }
    /// Assign from any range (`seq = std::vector<T>{...}`).
    template <typename R, typename = detail::fs_range_t<R, T>,
              typename = typename ::rclcpp::tr::enable_if<
                  !::rclcpp::tr::is_same<R, FixedSequence>::value>::type>
    FixedSequence& operator=(const R& r) {
        (void)assign(r.begin(), r.end());
        return *this;
    }
    /// `std::vector::assign(first, last)`; `false` when the range holds more
    /// than `N` (the first `N` are kept, and the overflow is reported).
    template <typename It, typename = detail::fs_iterator_t<It, T>> bool assign(It first, It last) {
        size_t n = 0;
        size_t wanted = 0;
        for (It it = first; it != last; ++it, ++wanted) {
            if (n < N) {
                data[n++] = static_cast<T>(*it);
            }
        }
        size_ = static_cast<uint32_t>(n);
        if (wanted > N) {
            detail::report_capacity_overflow<FixedSequence>("FixedSequence::assign", wanted, N);
            return false;
        }
        return true;
    }
    /// Converts to any container built from an iterator pair, which is how
    /// `std::vector<T> v = msg.items;` and `vectors.push_back(msg.items)`
    /// compile without this header naming `std::vector`. Not to another
    /// `FixedSequence`, which its range constructor builds.
    template <
        typename C,
        typename = decltype(C(detail::fs_declval<const T*>(), detail::fs_declval<const T*>())),
        typename = typename ::rclcpp::tr::enable_if<!detail::is_fixed_sequence<C>::value>::type>
    operator C() const {
        return C(begin(), end());
    }
    /// `std::vector::insert(pos, first, last)`: the elements go in before
    /// `pos`, as many as fit; the rest are reported. Returns the position of
    /// the first inserted element.
    template <typename It, typename = detail::fs_iterator_t<It, T>>
    T* insert(const T* pos, It first, It last) {
        size_t at = static_cast<size_t>(pos - data);
        if (at > size_) at = size_;
        size_t wanted = 0;
        for (It it = first; it != last; ++it)
            ++wanted;
        const size_t room = N - size_;
        const size_t k = wanted < room ? wanted : room;
        for (size_t i = size_; i > at; --i)
            data[i - 1 + k] = data[i - 1];
        size_t j = 0;
        for (It it = first; j < k; ++it, ++j)
            data[at + j] = static_cast<T>(*it);
        size_ = static_cast<uint32_t>(size_ + k);
        if (k < wanted) {
            detail::report_capacity_overflow<FixedSequence>("FixedSequence::insert",
                                                            size_ - k + wanted, N);
        }
        return data + at;
    }
    /// `std::vector::insert(pos, value)`; past the capacity nothing is
    /// inserted, the overflow is reported, and `pos` is returned.
    T* insert(const T* pos, const T& value) {
        const T copy = value; // `value` may be an element the insert moves
        return insert(pos, &copy, &copy + 1);
    }

    /// Append an element. Past the capacity it is not appended, the overflow
    /// is reported, and the answer is `false` (stock ROS's vector grows, so
    /// ported code never checks).
    bool push_back(const T& val) {
        if (size_ >= N) {
            detail::report_capacity_overflow<FixedSequence>("FixedSequence::push_back", size_ + 1,
                                                            N);
            return false;
        }
        data[size_++] = val;
        return true;
    }
    /// Append by move (`push_back(T&&)`); refused and reported past the
    /// capacity as above.
    bool push_back(T&& val) {
        if (size_ >= N) {
            detail::report_capacity_overflow<FixedSequence>("FixedSequence::push_back", size_ + 1,
                                                            N);
            return false;
        }
        data[size_++] = static_cast<T&&>(val);
        return true;
    }

    /// Access element by index (no bounds check).
    T& operator[](size_t i) { return data[i]; }
    const T& operator[](size_t i) const { return data[i]; }

    /// Current number of elements.
    uint32_t length() const { return size_; }

    /// `std::vector::size()`, the spelling ported code reads
    /// (`if (msg.items.size() == 0)`). The element count is the `size_` member,
    /// whose position in the struct is the C layout the runtime shares.
    size_t size() const { return static_cast<size_t>(size_); }
    /// `std::vector::empty()`.
    bool empty() const { return size_ == 0; }
    /// `std::vector::at(i)`: bounds-checked. Upstream throws
    /// `std::out_of_range`; with no exceptions here an out-of-range index
    /// stops the program at the call (a trap), never reads past the end.
    T& at(size_t i) {
        if (i >= size_) __builtin_trap();
        return data[i];
    }
    const T& at(size_t i) const {
        if (i >= size_) __builtin_trap();
        return data[i];
    }
    /// `std::vector::front()` / `back()`, checked as `at()` is: on an empty
    /// sequence they trap rather than read an element that is not there.
    T& front() { return at(0); }
    const T& front() const { return at(0); }
    T& back() { return at(size_ - 1); }
    const T& back() const { return at(size_ - 1); }
    /// `std::vector::clear()`: no elements; the storage is inline, so nothing is freed and
    /// `max_size()` is unchanged.
    void clear() { size_ = 0; }

    /// Upstream's bounded-sequence `resize(n)` (Nav2 writes
    /// `descriptor.floating_point_range.resize(1)`). New elements are
    /// value-initialized. A length past the capacity is refused and reported:
    /// the sequence is unchanged and the answer is `false`, where rosidl's
    /// `BoundedVector` throws `std::length_error`.
    bool resize(size_t n) {
        if (n > N) {
            detail::report_capacity_overflow<FixedSequence>("FixedSequence::resize", n, N);
            return false;
        }
        for (size_t i = size_; i < n; ++i)
            data[i] = T();
        size_ = static_cast<uint32_t>(n);
        return true;
    }

    /// `std::vector::emplace_back(args...)`: constructs the new
    /// last element from `args` and returns a reference to it, as upstream
    /// does from C++17. Past the capacity there is no element to return:
    /// upstream's bounded vector throws `std::length_error`, and with no
    /// exceptions here the call traps, as `at()` does. A caller that must not
    /// stop checks `size() < max_size()` first, or uses `push_back`, which
    /// answers `false` instead.
    template <typename... Args> T& emplace_back(Args&&... args) {
        if (size_ >= N) __builtin_trap();
        data[size_] = T(static_cast<Args&&>(args)...);
        return data[size_++];
    }

    /// `std::vector::reserve(n)`. The storage is inline and
    /// already holds `N` elements, so nothing is allocated: up to `N` this
    /// does nothing and answers `true`. Past `N` it is refused, the sequence is
    /// unchanged and the answer is `false`, as for `resize` (rosidl's bounded
    /// vector throws `std::length_error`).
    bool reserve(size_t n) const { return n <= N; }

    /// `std::vector::capacity()`: the inline capacity, `N`.
    static constexpr size_t capacity() { return N; }

    /// Maximum capacity.
    static constexpr size_t max_size() { return N; }

    /// Iterator support.
    T* begin() { return data; }
    T* end() { return data + size_; }
    const T* begin() const { return data; }
    const T* end() const { return data + size_; }
};

} // namespace rclcpp

#endif // NROS_RCLCPP_FIXED_SEQUENCE_HPP

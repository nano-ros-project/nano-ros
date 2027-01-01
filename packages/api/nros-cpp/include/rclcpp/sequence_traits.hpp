// nros-cpp: sequence traits — let a ported template accept a message sequence
// Freestanding C++14 — names no std type

/**
 * @file sequence_traits.hpp
 * @ingroup grp_support
 * @brief `rclcpp::is_sequence`, `rclcpp::sequence_value_t`, `rclcpp::if_sequence`.
 *
 * In stock ROS a message's sequence field is a `std::vector<T>`, so upstream
 * templates written as `template <class T> f(const std::vector<T> & points)`
 * deduce `T` from it. In nano-ros the field is `rclcpp::FixedSequence<T, N>`
 * (or `rclcpp::HeapSequence<T>`), and C++ never deduces a template parameter
 * through a conversion: only a `std::vector<T>`, or a class derived from one,
 * matches. The field cannot be either. It is laid out as
 * `{ uint32_t size; T data[N]; }` for the runtime, and it must build on a
 * target with no heap.
 *
 * So such a template takes one edit in the port, beside the template, and every
 * call site then compiles unchanged: an overload for a nano-ros sequence,
 * constrained by `if_sequence`. When the body only reads the points
 * (`size()`, `empty()`, `[]`, `at()`, `front()`, `back()`, range-for), the
 * overload repeats it, with no copy and no allocation:
 *
 * ```cpp
 * template <class S, rclcpp::if_sequence<S> = 0>
 * explicit SplineInterpolationPoints2d(const S & points) { ...same body... }
 * ```
 *
 * When the body needs a real `std::vector` (it stores or mutates it, or hands
 * it to another `std::vector` API), the overload forwards a copy, which
 * allocates on each call:
 *
 * ```cpp
 * template <class S, rclcpp::if_sequence<S> = 0>
 * void f(const S & points)
 * { f(std::vector<rclcpp::sequence_value_t<S>>(points.begin(), points.end())); }
 * ```
 *
 * A call passing a `std::vector` still resolves to the upstream template: the
 * overload matches only a nano-ros sequence.
 */

#ifndef NROS_RCLCPP_SEQUENCE_TRAITS_HPP
#define NROS_RCLCPP_SEQUENCE_TRAITS_HPP

#include <cstddef>

#include "rclcpp/detail/traits.hpp"

namespace rclcpp {

template <typename T, size_t N> struct FixedSequence;
template <typename T> struct HeapSequence;

/// `S` is a message sequence field: `FixedSequence<T, N>` or `HeapSequence<T>`.
template <typename S> struct is_sequence : ::rclcpp::tr::false_type {};
template <typename T, size_t N>
struct is_sequence<FixedSequence<T, N>> : ::rclcpp::tr::true_type {};
template <typename T> struct is_sequence<HeapSequence<T>> : ::rclcpp::tr::true_type {};

/// The element type of a message sequence, as `std::vector<T>::value_type`.
template <typename S> using sequence_value_t = typename S::value_type;

/// Constrains an overload to a message sequence:
/// `template <class S, rclcpp::if_sequence<S> = 0>`.
template <typename S>
using if_sequence = typename ::rclcpp::tr::enable_if<is_sequence<S>::value, int>::type;

} // namespace rclcpp

#endif // NROS_RCLCPP_SEQUENCE_TRAITS_HPP

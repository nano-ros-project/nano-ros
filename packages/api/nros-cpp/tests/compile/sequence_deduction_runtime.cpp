// GitHub #8266 -- an upstream template that deduces `T` from
// `const std::vector<T> &` accepts a message sequence field
// (`rclcpp::FixedSequence<T, N>`, `rclcpp::HeapSequence<T>`) through one
// overload beside it, constrained by `rclcpp::if_sequence`. Every call site,
// `SplineInterpolationPoints2d(path.points)` included, compiles unchanged.
//
// The five templates are autoware_interpolation's
// (autowarefoundation/autoware_core, common/autoware_interpolation;
// Apache-2.0, Copyright 2021-2024 Tier IV, Inc.), as the reporting project
// listed them:
// - spline_interpolation_points_2d.hpp:50, the `SplineInterpolationPoints2d`
//   constructor, and :28, `splineYawFromPoints` (defined in the .cpp);
// - zero_order_hold.hpp:47 and :63, both `zero_order_hold`s;
// - interpolation_utils.hpp:94, `validateKeysAndValues`.
// Each upstream body only reads its points, so each overload is form (A): it
// repeats the body, with no copy and no allocation. Two edits a freestanding
// build needs anyway stay visible: each `throw` is a `fail()`, as the porting
// guide says, and the spline's own coefficients are a stand-in that records
// the points it was given.
//
// A form (B) overload, which copies into a `std::vector` for a body that needs
// one, is checked on `keep_points`, a stand-in that stores its argument.
//
// Covered, each by a check below:
// - every overload accepts a FixedSequence and a HeapSequence, and gives what
//   the upstream template gives for the same points in a `std::vector`;
// - a `std::vector` argument still resolves to the upstream template (the
//   overloads are not viable for it: `is_sequence` is false);
// - the (B) form copies, and the copy is the points.
//
// Run on the host (`just check cpp-runtime`), with and without NROS_CPP_STD.

#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <vector>

#include "rclcpp/fixed_sequence.hpp"
#include "rclcpp/heap_sequence.hpp"
#include "rclcpp/sequence_traits.hpp"

extern "C" void nros_app_register_backends(void);
extern "C" void nros_app_register_backends(void) {}

static int g_failures = 0;

static void check(bool ok, const char* what) {
    if (!ok) {
        ++g_failures;
        std::printf("FAIL: %s\n", what);
    } else {
        std::printf("ok: %s\n", what);
    }
}

// Which overload ran: the upstream template, or the one for a sequence.
static int g_upstream = 0;
static int g_sequence = 0;

// A freestanding `throw`: the porting guide's edit.
[[noreturn]] static void fail(const char* why) {
    std::printf("fail(): %s\n", why);
    std::abort();
}

namespace geometry_msgs {
namespace msg {
struct Point {
    double x{0.0};
    double y{0.0};
    double z{0.0};
};
inline bool operator==(const Point& a, const Point& b) {
    return a.x == b.x && a.y == b.y && a.z == b.z;
}
} // namespace msg
} // namespace geometry_msgs

namespace autoware_internal_planning_msgs {
namespace msg {
struct PathPointWithLaneId {
    geometry_msgs::msg::Point position;
    rclcpp::FixedSequence<int64_t, 8> lane_ids;
};
struct PathWithLaneId {
    rclcpp::FixedSequence<PathPointWithLaneId, 16> points;
};
struct PathWithLaneIdHeap {
    rclcpp::HeapSequence<PathPointWithLaneId> points;
};
} // namespace msg
} // namespace autoware_internal_planning_msgs

namespace autoware_utils_geometry {
inline geometry_msgs::msg::Point get_point(const geometry_msgs::msg::Point& p) {
    return p;
}
inline geometry_msgs::msg::Point
get_point(const autoware_internal_planning_msgs::msg::PathPointWithLaneId& p) {
    return p.position;
}
} // namespace autoware_utils_geometry

// clang-format off: Autoware's text, as written, with each overload beside it.
namespace autoware::interpolation
{

// ---- interpolation_utils.hpp:94 ---------------------------------------------

template <class T>
void validateKeysAndValues(
  const std::vector<double> & base_keys, const std::vector<T> & base_values)
{
  ++g_upstream;
  // when vectors are empty
  if (base_keys.empty() || base_values.empty()) {
    fail("Points is empty.");
  }

  // when size of vectors are less than 2
  if (base_keys.size() < 2 || base_values.size() < 2) {
    fail("The size of points is less than 2.");
  }

  // when sizes of indices and values are not same
  if (base_keys.size() != base_values.size()) {
    fail("The size of base_keys and base_values are not the same.");
  }
}

// nano-ros: a message sequence, form (A).
template <class S, rclcpp::if_sequence<S> = 0>
void validateKeysAndValues(
  const std::vector<double> & base_keys, const S & base_values)
{
  ++g_sequence;
  if (base_keys.empty() || base_values.empty()) {
    fail("Points is empty.");
  }
  if (base_keys.size() < 2 || base_values.size() < 2) {
    fail("The size of points is less than 2.");
  }
  if (base_keys.size() != base_values.size()) {
    fail("The size of base_keys and base_values are not the same.");
  }
}

// ---- zero_order_hold.hpp:47 and :63 -----------------------------------------

inline std::vector<size_t> calc_closest_segment_indices(
  const std::vector<double> & base_keys, const std::vector<double> & query_keys,
  const double overlap_threshold = 1e-3)
{
  std::vector<size_t> closest_segment_indices;
  closest_segment_indices.reserve(query_keys.size());
  size_t base_idx = 0;
  for (auto query_val : query_keys) {
    // Search for the base segment such that segment.first <= query < segment.second
    while (base_idx + 1 < base_keys.size() &&
           base_keys[base_idx + 1] - overlap_threshold < query_val) {
      ++base_idx;
    }
    closest_segment_indices.push_back(base_idx);
  }
  return closest_segment_indices;
}

template <class T>
std::vector<T> zero_order_hold(
  const std::vector<double> & base_keys, const std::vector<T> & base_values,
  const std::vector<size_t> & closest_segment_indices)
{
  // throw exception for invalid arguments
  validateKeysAndValues(base_keys, base_values);

  std::vector<T> query_values(closest_segment_indices.size());
  for (size_t i = 0; i < closest_segment_indices.size(); ++i) {
    query_values.at(i) = base_values.at(closest_segment_indices.at(i));
  }

  return query_values;
}

// nano-ros: a message sequence, form (A).
template <class S, rclcpp::if_sequence<S> = 0>
std::vector<rclcpp::sequence_value_t<S>> zero_order_hold(
  const std::vector<double> & base_keys, const S & base_values,
  const std::vector<size_t> & closest_segment_indices)
{
  validateKeysAndValues(base_keys, base_values);

  std::vector<rclcpp::sequence_value_t<S>> query_values(closest_segment_indices.size());
  for (size_t i = 0; i < closest_segment_indices.size(); ++i) {
    query_values.at(i) = base_values.at(closest_segment_indices.at(i));
  }

  return query_values;
}

template <class T>
std::vector<T> zero_order_hold(
  const std::vector<double> & base_keys, const std::vector<T> & base_values,
  const std::vector<double> & query_keys, const double overlap_threshold = 1e-3)
{
  return zero_order_hold(
    base_keys, base_values, calc_closest_segment_indices(base_keys, query_keys, overlap_threshold));
}

// nano-ros: a message sequence, form (A).
template <class S, rclcpp::if_sequence<S> = 0>
std::vector<rclcpp::sequence_value_t<S>> zero_order_hold(
  const std::vector<double> & base_keys, const S & base_values,
  const std::vector<double> & query_keys, const double overlap_threshold = 1e-3)
{
  return zero_order_hold(
    base_keys, base_values, calc_closest_segment_indices(base_keys, query_keys, overlap_threshold));
}

// ---- spline_interpolation_points_2d.hpp:28 and :50 --------------------------

template <typename T>
std::vector<double> splineYawFromPoints(const std::vector<T> & points);

class SplineInterpolationPoints2d
{
public:
  SplineInterpolationPoints2d() = default;
  template <typename T>
  explicit SplineInterpolationPoints2d(const std::vector<T> & points)
  {
    ++g_upstream;
    std::vector<geometry_msgs::msg::Point> points_inner;
    for (const auto & p : points) {
      points_inner.push_back(autoware_utils_geometry::get_point(p));
    }
    calcSplineCoefficientsInner(points_inner);
  }

  // nano-ros: a message sequence, form (A).
  template <typename S, rclcpp::if_sequence<S> = 0>
  explicit SplineInterpolationPoints2d(const S & points)
  {
    ++g_sequence;
    std::vector<geometry_msgs::msg::Point> points_inner;
    for (const auto & p : points) {
      points_inner.push_back(autoware_utils_geometry::get_point(p));
    }
    calcSplineCoefficientsInner(points_inner);
  }

  // Stand-in for the spline: the yaw of segment idx.
  double getSplineInterpolatedYaw(const size_t idx, const double /*s*/) const
  {
    const size_t i = idx + 1 < points_.size() ? idx : idx - 1;
    return std::atan2(points_[i + 1].y - points_[i].y, points_[i + 1].x - points_[i].x);
  }

  size_t getSize() const { return points_.size(); }
  const std::vector<geometry_msgs::msg::Point> & inner() const { return points_; }

private:
  // Stand-in for the spline's coefficients: the points it was given.
  void calcSplineCoefficientsInner(const std::vector<geometry_msgs::msg::Point> & points)
  {
    points_ = points;
  }
  std::vector<geometry_msgs::msg::Point> points_;
};

// spline_interpolation_points_2d.cpp, with its explicit instantiation.
template <typename T>
std::vector<double> splineYawFromPoints(const std::vector<T> & points)
{
  // calculate spline coefficients
  SplineInterpolationPoints2d interpolator(points);

  // interpolate base_keys at query_keys
  std::vector<double> yaw_vec;
  for (size_t i = 0; i < points.size(); ++i) {
    const double yaw = interpolator.getSplineInterpolatedYaw(i, 0.0);
    yaw_vec.push_back(yaw);
  }
  return yaw_vec;
}
template std::vector<double> splineYawFromPoints(
  const std::vector<geometry_msgs::msg::Point> & points);

// nano-ros: a message sequence, form (A). In the header, since the upstream
// definition lives in the .cpp with explicit instantiations.
template <typename S, rclcpp::if_sequence<S> = 0>
std::vector<double> splineYawFromPoints(const S & points)
{
  SplineInterpolationPoints2d interpolator(points);

  std::vector<double> yaw_vec;
  for (size_t i = 0; i < points.size(); ++i) {
    const double yaw = interpolator.getSplineInterpolatedYaw(i, 0.0);
    yaw_vec.push_back(yaw);
  }
  return yaw_vec;
}

// ---- form (B): a body that keeps a std::vector ------------------------------

template <typename T>
std::vector<T> keep_points(const std::vector<T> & points)
{
  ++g_upstream;
  return points;
}

// nano-ros: a message sequence, form (B): a copy, allocated on each call.
template <typename S, rclcpp::if_sequence<S> = 0>
std::vector<rclcpp::sequence_value_t<S>> keep_points(const S & points)
{
  ++g_sequence;
  return keep_points(std::vector<rclcpp::sequence_value_t<S>>(points.begin(), points.end()));
}

}  // namespace autoware::interpolation
// clang-format on

// The overloads are not viable for a std::vector, so it keeps the upstream one.
static_assert(!rclcpp::is_sequence<std::vector<geometry_msgs::msg::Point>>::value,
              "a std::vector is not a nano-ros sequence");
static_assert(rclcpp::is_sequence<rclcpp::FixedSequence<double, 4>>::value,
              "a FixedSequence is a sequence");
static_assert(rclcpp::is_sequence<rclcpp::HeapSequence<double>>::value,
              "a HeapSequence is a sequence");
static_assert(!rclcpp::is_sequence<const rclcpp::FixedSequence<double, 4>&>::value,
              "is_sequence takes the decayed type, as a deduced `const S&` gives it");

template <typename Path> static void fill(Path& path) {
    const double xs[] = {0.0, 1.0, 2.0, 3.0};
    const double ys[] = {0.0, 1.0, 1.0, 3.0};
    for (int i = 0; i < 4; ++i) {
        autoware_internal_planning_msgs::msg::PathPointWithLaneId p;
        p.position.x = xs[i];
        p.position.y = ys[i];
        path.points.push_back(p);
    }
}

static std::vector<geometry_msgs::msg::Point> positions(const std::vector<double>& xs,
                                                        const std::vector<double>& ys) {
    std::vector<geometry_msgs::msg::Point> v;
    for (size_t i = 0; i < xs.size(); ++i) {
        geometry_msgs::msg::Point p;
        p.x = xs[i];
        p.y = ys[i];
        v.push_back(p);
    }
    return v;
}

template <typename Path> static void run(const char* kind) {
    namespace ai = autoware::interpolation;
    std::printf("-- %s\n", kind);
    Path path;
    fill(path);
    const auto expected = positions({0.0, 1.0, 2.0, 3.0}, {0.0, 1.0, 1.0, 3.0});

    // path_with_lane_id.cpp:110, unchanged.
    g_upstream = g_sequence = 0;
    const ai::SplineInterpolationPoints2d spline(path.points);
    check(g_sequence == 1 && g_upstream == 0, "SplineInterpolationPoints2d(path.points) compiles "
                                              "and takes the sequence overload");
    check(spline.inner() == expected, "the spline sees the path's points");

    // splineYawFromPoints: the same yaws as from a std::vector of the points.
    const auto yaw_seq = ai::splineYawFromPoints(path.points);
    const auto yaw_vec = ai::splineYawFromPoints(expected);
    check(yaw_seq == yaw_vec && yaw_seq.size() == 4,
          "splineYawFromPoints(sequence) == splineYawFromPoints(vector)");

    // zero_order_hold over the lane points, both forms.
    const std::vector<double> keys{0.0, 1.0, 2.0, 3.0};
    const std::vector<double> query{0.0, 0.5, 2.5, 3.0};
    const auto held = ai::zero_order_hold(keys, path.points, query);
    check(held.size() == 4 && held[1].position.x == 0.0 && held[2].position.x == 2.0 &&
              held[3].position.x == 3.0,
          "zero_order_hold(keys, sequence, query_keys) holds each segment's start");
    const auto held_idx = ai::zero_order_hold(keys, path.points, std::vector<size_t>{3, 0});
    check(held_idx.size() == 2 && held_idx[0].position.x == 3.0 && held_idx[1].position.x == 0.0,
          "zero_order_hold(keys, sequence, indices)");

    // validateKeysAndValues: accepted, by the sequence overload.
    g_upstream = g_sequence = 0;
    ai::validateKeysAndValues(keys, path.points);
    check(g_sequence == 1 && g_upstream == 0, "validateKeysAndValues(keys, sequence)");

    // Form (B): a copy.
    g_upstream = g_sequence = 0;
    const auto kept = ai::keep_points(path.points);
    check(g_sequence == 1 && g_upstream == 1 && kept.size() == 4 && kept[3].position.y == 3.0,
          "form (B) forwards a std::vector copy to the upstream template");
}

int main() {
    namespace ai = autoware::interpolation;
    run<autoware_internal_planning_msgs::msg::PathWithLaneId>("FixedSequence");
    run<autoware_internal_planning_msgs::msg::PathWithLaneIdHeap>("HeapSequence");

    // A std::vector keeps the upstream templates.
    std::printf("-- std::vector\n");
    const auto pts = positions({0.0, 1.0, 2.0}, {0.0, 0.0, 1.0});
    g_upstream = g_sequence = 0;
    const ai::SplineInterpolationPoints2d spline(pts);
    ai::validateKeysAndValues(std::vector<double>{0.0, 1.0, 2.0}, pts);
    (void)ai::keep_points(pts);
    check(g_upstream == 3 && g_sequence == 0,
          "a std::vector argument resolves to the upstream templates");
    check(spline.getSize() == 3, "and gives the same spline");

    if (g_failures != 0) {
        std::printf("%d failure(s)\n", g_failures);
        return 1;
    }
    std::printf("all sequence-deduction checks passed\n");
    return 0;
}

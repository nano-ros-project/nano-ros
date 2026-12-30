// GitHub #8189 -- a message sequence field (`rclcpp::FixedSequence<T, N>`)
// interoperates with `std::vector<T>` as stock ROS's field does, and a field
// handed more than it holds keeps its first N and REPORTS the rest.
//
// The statements in `resample_lane_ids`, `convertToTrajectory` and
// `convertToTrajectoryPointArray` are Autoware's, unchanged
// (autowarefoundation/autoware_core, common/autoware_motion_utils:
// src/resample/resample.cpp, resamplePath's lane_ids handling, and
// src/trajectory/conversion.cpp; Apache-2.0, Copyright 2022 Tier IV, Inc.).
// The message types around them are stand-ins with the field shapes nano-ros
// generates (`FixedSequence` for a bounded or config-capped sequence); the
// interpolation the resampler does around these lines is not reproduced.
//
// Covered, each by a check below:
// - a sequence into a vector (`lane_ids.push_back(point.lane_ids)`, :265/:277)
//   and `std::copy` out of a sequence (conversion.cpp:50);
// - a vector into a sequence (`point.lane_ids = ids;`, resample.cpp:358), by
//   assignment, by construction and from an iterator range;
// - a vector's `insert(end, seq.begin(), seq.end())` and `std::find` over a
//   sequence (resample.cpp:316-333);
// - past the capacity: `push_back` (conversion.cpp:38, which upstream says
//   "clips"), assignment, `insert` and `resize` keep what fits and REPORT,
//   counted through the log sink, which this test replaces.
//
// The class beyond FixedSequence: a `FixedString` past its capacity reports
// too, and is a range; a `HeapSequence` (no fixed capacity) converts both
// ways and inserts a range.
//
// Run on the host (`just check cpp-runtime`), with and without NROS_CPP_STD.

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <vector>

static int g_reports = 0;
#define NROS_LOG_SINK(level, file, line, ...)                                                      \
    ((void)(level), (void)(file), (void)(line), ++g_reports)

#include "rclcpp/fixed_sequence.hpp"
#include "rclcpp/fixed_string.hpp"
#include "rclcpp/heap_sequence.hpp"

extern "C" void nros_app_register_backends(void);
extern "C" void nros_app_register_backends(void) {}

namespace std_msgs {
namespace msg {
struct Header {
    int32_t stamp_sec{0};
};
} // namespace msg
} // namespace std_msgs

namespace autoware_planning_msgs {
namespace msg {
struct PathPoint {
    double x{0.0};
};
struct TrajectoryPoint {
    double time_from_start{0.0};
};
struct Trajectory {
    std_msgs::msg::Header header;
    rclcpp::FixedSequence<TrajectoryPoint, 4> points;
};
} // namespace msg
} // namespace autoware_planning_msgs

namespace autoware_internal_planning_msgs {
namespace msg {
struct PathPointWithLaneId {
    autoware_planning_msgs::msg::PathPoint point;
    rclcpp::FixedSequence<int64_t, 8> lane_ids;
};
struct PathWithLaneId {
    rclcpp::FixedSequence<PathPointWithLaneId, 16> points;
};
} // namespace msg
} // namespace autoware_internal_planning_msgs

// clang-format off: Autoware's text, as written.
namespace autoware::motion_utils {

// ---- Autoware, unchanged: resample.cpp's lane_ids handling --------------

std::vector<std::vector<int64_t>> collect_lane_ids(
  const autoware_internal_planning_msgs::msg::PathWithLaneId & input_path)
{
  std::vector<std::vector<int64_t>> lane_ids;
  lane_ids.reserve(input_path.points.size());
  lane_ids.push_back(input_path.points.front().lane_ids);
  for (size_t i = 1; i < input_path.points.size(); ++i) {
    lane_ids.push_back(input_path.points.at(i).lane_ids);
  }
  return lane_ids;
}

std::vector<std::vector<int64_t>> resample_lane_ids(
  const autoware_internal_planning_msgs::msg::PathWithLaneId & input_path,
  const std::vector<double> & input_arclength, const std::vector<double> & resampling_arclength,
  const std::vector<size_t> & closest_segment_indices)
{
  // interpolate lane_ids
  std::vector<std::vector<int64_t>> interpolated_lane_ids;
  interpolated_lane_ids.resize(resampling_arclength.size());
  constexpr double epsilon = 1e-6;
  for (size_t i = 0; i < resampling_arclength.size(); ++i) {
    const size_t seg_idx = std::min(closest_segment_indices.at(i), input_path.points.size() - 2);
    const auto & prev_lane_ids = input_path.points.at(seg_idx).lane_ids;
    const auto & next_lane_ids = input_path.points.at(seg_idx + 1).lane_ids;

    if (std::abs(input_arclength.at(seg_idx) - resampling_arclength.at(i)) <= epsilon) {
      interpolated_lane_ids.at(i).insert(
        interpolated_lane_ids.at(i).end(), prev_lane_ids.begin(), prev_lane_ids.end());
    } else if (std::abs(input_arclength.at(seg_idx + 1) - resampling_arclength.at(i)) <= epsilon) {
      interpolated_lane_ids.at(i).insert(
        interpolated_lane_ids.at(i).end(), next_lane_ids.begin(), next_lane_ids.end());
    } else {
      // extract lane_ids those prev_lane_ids and next_lane_ids have in common
      for (const auto target_lane_id : prev_lane_ids) {
        if (
          std::find(next_lane_ids.begin(), next_lane_ids.end(), target_lane_id) !=
          next_lane_ids.end()) {
          interpolated_lane_ids.at(i).push_back(target_lane_id);
        }
      }
      // If there are no common lane_ids, the prev_lane_ids is assigned.
      if (interpolated_lane_ids.at(i).empty()) {
        interpolated_lane_ids.at(i).insert(
          interpolated_lane_ids.at(i).end(), prev_lane_ids.begin(), prev_lane_ids.end());
      }
    }
  }
  return interpolated_lane_ids;
}

autoware_internal_planning_msgs::msg::PathWithLaneId write_back(
  const std::vector<std::vector<int64_t>> & interpolated_lane_ids)
{
  autoware_internal_planning_msgs::msg::PathWithLaneId resampled_path;
  resampled_path.points.resize(interpolated_lane_ids.size());
  for (size_t i = 0; i < resampled_path.points.size(); ++i) {
    resampled_path.points.at(i).lane_ids = interpolated_lane_ids.at(i);
  }
  return resampled_path;
}

// ---- Autoware, unchanged: conversion.cpp ----------------------------------

autoware_planning_msgs::msg::Trajectory convertToTrajectory(
  const std::vector<autoware_planning_msgs::msg::TrajectoryPoint> & trajectory,
  const std_msgs::msg::Header & header)
{
  autoware_planning_msgs::msg::Trajectory output{};
  output.header = header;
  for (const auto & pt : trajectory) output.points.push_back(pt);
  return output;
}

std::vector<autoware_planning_msgs::msg::TrajectoryPoint> convertToTrajectoryPointArray(
  const autoware_planning_msgs::msg::Trajectory & trajectory)
{
  std::vector<autoware_planning_msgs::msg::TrajectoryPoint> output(trajectory.points.size());
  std::copy(trajectory.points.begin(), trajectory.points.end(), output.begin());
  return output;
}

}  // namespace autoware::motion_utils
// clang-format on

// ---- the checks -------------------------------------------------------------

namespace {

int g_failures = 0;
void check(bool ok, const char* what) {
    if (!ok) {
        ++g_failures;
        std::printf("FAIL: %s\n", what);
    }
}

template <typename S> std::vector<int64_t> to_vec(const S& s) {
    return std::vector<int64_t>(s.begin(), s.end());
}

} // namespace

int main() {
    using autoware_internal_planning_msgs::msg::PathWithLaneId;
    namespace mu = autoware::motion_utils;

    // Three points: lanes {1,2}, {2,3}, {4}.
    PathWithLaneId path;
    path.points.resize(3);
    path.points.at(0).lane_ids = std::vector<int64_t>{1, 2};
    path.points.at(1).lane_ids = std::vector<int64_t>{2, 3};
    path.points.at(2).lane_ids = std::vector<int64_t>{4};
    check(to_vec(path.points.at(0).lane_ids) == std::vector<int64_t>({1, 2}),
          "a sequence assigned from a vector holds its elements");

    // Sequence -> vector.
    const auto lane_ids = mu::collect_lane_ids(path);
    check(lane_ids.size() == 3 && lane_ids[0] == std::vector<int64_t>({1, 2}) &&
              lane_ids[1] == std::vector<int64_t>({2, 3}) &&
              lane_ids[2] == std::vector<int64_t>({4}),
          "lane_ids.push_back(point.lane_ids) copies each sequence into a vector");

    // insert(range of a sequence) and std::find over one: at a point, between
    // points with a common lane, and between points with none.
    const std::vector<double> input_arclength{0.0, 1.0, 2.0};
    const std::vector<double> resampling{0.0, 0.5, 1.5};
    const std::vector<size_t> closest{0, 0, 1};
    const auto interpolated = mu::resample_lane_ids(path, input_arclength, resampling, closest);
    check(interpolated.size() == 3, "one lane set per resampled point");
    check(interpolated[0] == std::vector<int64_t>({1, 2}), "at a point: its lanes, by insert");
    check(interpolated[1] == std::vector<int64_t>({2}), "between: the common lane, by std::find");
    check(interpolated[2] == std::vector<int64_t>({2, 3}),
          "no common lane: the previous point's lanes, by insert");

    // Vector -> sequence, writing back.
    const int reports_before_write = g_reports;
    const auto written = mu::write_back(interpolated);
    check(to_vec(written.points.at(1).lane_ids) == std::vector<int64_t>({2}) &&
              to_vec(written.points.at(2).lane_ids) == std::vector<int64_t>({2, 3}),
          "resampled lane_ids written back into the sequences");
    check(g_reports == reports_before_write, "nothing within the capacity is reported");

    // Construction, from a vector and from an iterator range.
    const std::vector<int64_t> five{5, 6, 7, 8, 9};
    rclcpp::FixedSequence<int64_t, 8> constructed = five;
    rclcpp::FixedSequence<int64_t, 8> ranged(five.begin() + 1, five.end());
    check(to_vec(constructed) == five, "constructed from a vector");
    check(to_vec(ranged) == std::vector<int64_t>({6, 7, 8, 9}),
          "constructed from an iterator range");
    std::vector<int64_t> back = constructed;
    check(back == five, "a sequence initializes a vector");

    // Past the capacity: kept up to N, and reported.
    const std::vector<int64_t> ten{0, 1, 2, 3, 4, 5, 6, 7, 8, 9};
    int r0 = g_reports;
    rclcpp::FixedSequence<int64_t, 8> small;
    small = ten;
    check(small.size() == 8 && small.back() == 7, "assignment keeps the first N");
    check(g_reports == r0 + 1, "assignment past the capacity is reported");
    check(!small.assign(ten.begin(), ten.end()), "assign() past the capacity answers false");
    check(!small.push_back(10), "push_back on a full sequence answers false");
    check(!small.resize(9), "resize past the capacity answers false");
    rclcpp::FixedSequence<int64_t, 8> four = std::vector<int64_t>{1, 2, 3, 4};
    const int64_t extra[] = {10, 11, 12, 13, 14, 15};
    four.insert(four.begin() + 1, extra, extra + 6);
    check(to_vec(four) == std::vector<int64_t>({1, 10, 11, 12, 13, 2, 3, 4}),
          "insert puts what fits before pos and keeps the tail");

    // conversion.cpp: a push_back loop past the capacity ("clips").
    std::vector<autoware_planning_msgs::msg::TrajectoryPoint> six(6);
    for (size_t i = 0; i < six.size(); ++i)
        six[i].time_from_start = static_cast<double>(i);
    const int r1 = g_reports;
    const auto trajectory = mu::convertToTrajectory(six, std_msgs::msg::Header{});
    check(trajectory.points.size() == 4 && trajectory.points.back().time_from_start == 3.0,
          "the push_back loop keeps the first 4 of 6");
    check(g_reports > r1, "the push_back loop's overflow is reported");
    const auto array = mu::convertToTrajectoryPointArray(trajectory);
    check(array.size() == 4 && array[3].time_from_start == 3.0, "std::copy out of a sequence");

    // FixedString: reported past its capacity, and a range.
    rclcpp::FixedString<8> name;
    const int r2 = g_reports;
    name = "abc";
    check(g_reports == r2, "a string within the capacity is not reported");
    name = "abcdefghijkl";
    check(name.size() == 7 && name == "abcdefg", "a long string keeps the first N - 1 characters");
    check(g_reports == r2 + 1, "a string past the capacity is reported");
    check(std::find(name.begin(), name.end(), 'd') == name.begin() + 3,
          "a string field is a range (begin/end)");

    // HeapSequence: both directions, and insert.
    rclcpp::HeapSequence<int64_t> heap = five;
    check(to_vec(heap) == five, "a heap sequence constructed from a vector");
    std::vector<int64_t> heap_back = heap;
    check(heap_back == five, "a heap sequence initializes a vector");
    heap = std::vector<int64_t>{1, 2};
    heap.insert(heap.begin() + 1, five.begin(), five.begin() + 2);
    check(to_vec(heap) == std::vector<int64_t>({1, 5, 6, 2}), "a heap sequence inserts a range");

    if (g_failures != 0) {
        std::printf("sequence_vector_interop_runtime: %d failure(s)\n", g_failures);
        return 1;
    }
    std::printf("sequence_vector_interop_runtime: OK (%d overflow report(s))\n", g_reports);
    return 0;
}

/*
 * Copyright (c) 2008, Willow Garage, Inc.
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

// nano-ros: AUTHORED, standing for upstream's `tf2_ros/buffer_interface.hpp`
// (geometry2 0.25.24). It carries only the stamp conversions between
// `builtin_interfaces` messages and the `tf2/time.hpp` types: `toMsg` and
// `fromMsg` for a time and a duration, and `timeToSec`, each with upstream's
// arithmetic. Upstream's `tf2_geometry_msgs.hpp` includes this header, which
// is how a ported `tf2_ros::fromMsg(msg.header.stamp)` reaches it, so it ships
// with nano-ros's `tf2_geometry_msgs` port until a `tf2_ros` port takes it
// over.
//
// Left out: the buffer interface itself (its transform lookups, and the
// `std::future` its wait returns), and the conversions to and from
// `rclcpp::Time` (`fromRclcpp`, `toRclcpp`). There is no transform buffer on nano-ros yet.

#ifndef TF2_ROS__BUFFER_INTERFACE_HPP_
#define TF2_ROS__BUFFER_INTERFACE_HPP_

#include <stdint.h>

// The standard headers upstream's file includes (all but `<future>`, which a
// hosted target without thread support cannot provide), and the ones upstream
// reaches through `rclcpp/rclcpp.hpp`, which it includes and this header does
// not: ported code uses them without including them itself. Autoware's
// geometry utilities name `std::optional` with nothing but this chain to bring
// it in. Only on the porting surface, whose C++ is hosted (`NROS_CPP_STD`), so
// a freestanding build includes nothing new.
//
// The same chain gives ported code `rclcpp::Duration` and `rclcpp::Time`:
// Autoware's motion_utils interpolation.cpp calls
// `rclcpp::Duration(point.time_from_start).seconds()` and
// `rclcpp::Duration::from_seconds(...)` with only `rclcpp/logging.hpp` and
// this chain included. Upstream's `logging.hpp` does not reach them either;
// `tf2_geometry_msgs.hpp` -> this header -> `rclcpp/rclcpp.hpp` does. So
// nano-ros's own two headers come in here, on the porting surface, where
// rclcpp is always on the include path.
#if defined(NROS_CPP_STD) // hosted-family: upstream-transitive
#include <cassert>
#include <chrono>
#include <cmath>
#include <functional>
#include <optional>
#include <string>

#include "rclcpp/duration.hpp"
#include "rclcpp/time.hpp"
#endif

#include "builtin_interfaces/msg/duration.hpp"
#include "builtin_interfaces/msg/time.hpp"
#include "tf2/time.hpp"

namespace tf2_ros
{

inline builtin_interfaces::msg::Time toMsg(const tf2::TimePoint & t)
{
  const int64_t ns = t.time_since_epoch().count();
  builtin_interfaces::msg::Time time_msg;
  time_msg.sec = static_cast<int32_t>(ns / 1000000000ll);
  time_msg.nanosec = static_cast<uint32_t>(ns % 1000000000ull);
  return time_msg;
}

inline tf2::TimePoint fromMsg(const builtin_interfaces::msg::Time & time_msg)
{
  int64_t d = time_msg.sec * 1000000000ull + time_msg.nanosec;
  return tf2::TimePoint(tf2::Duration(d));
}

inline builtin_interfaces::msg::Duration toMsg(const tf2::Duration & t)
{
  const int64_t ns = t.count();
  builtin_interfaces::msg::Duration duration_msg;
  duration_msg.sec = static_cast<int32_t>(ns / 1000000000ll);
  duration_msg.nanosec = static_cast<uint32_t>(ns % 1000000000ull);
  return duration_msg;
}

inline tf2::Duration fromMsg(const builtin_interfaces::msg::Duration & duration_msg)
{
  int64_t d = duration_msg.sec * 1000000000ull + duration_msg.nanosec;
  return tf2::Duration(d);
}

inline double timeToSec(const builtin_interfaces::msg::Time & time_msg)
{
  return static_cast<double>(time_msg.sec) + 1e-9 * static_cast<double>(time_msg.nanosec);
}

}  // namespace tf2_ros

#endif  // TF2_ROS__BUFFER_INTERFACE_HPP_

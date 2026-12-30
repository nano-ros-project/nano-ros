// Copyright 2015-2016, Open Source Robotics Foundation, Inc. All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//    * Redistributions of source code must retain the above copyright
//      notice, this list of conditions and the following disclaimer.
//
//    * Redistributions in binary form must reproduce the above copyright
//      notice, this list of conditions and the following disclaimer in the
//      documentation and/or other materials provided with the distribution.
//
//    * Neither the name of the Open Source Robotics Foundation nor the names of its
//      contributors may be used to endorse or promote products derived from
//      this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.

// nano-ros: AUTHORED, standing for upstream's `tf2/time.hpp` (geometry2
// 0.25.24, see UPSTREAM.toml). Upstream makes `tf2::Duration` and
// `tf2::TimePoint` aliases of `std::chrono::nanoseconds` and a
// `std::chrono::system_clock` time point, and `<chrono>` exists on no
// freestanding target nano-ros builds for. So both are small classes here,
// holding signed nanoseconds since the epoch, with the members a ported call
// site uses on the `std::chrono` types: `count()`, `zero()`,
// `time_since_epoch()`, comparison, and `+` / `-` between them.
// `TimePointZero`, `durationFromSec`, `timeFromSec`, `durationToSec` and
// `timeToSec` are upstream's, with upstream's arithmetic (`src/time.cpp`),
// inline.
//
// Left out: `get_now()` (upstream reads `std::chrono::system_clock`, and a
// freestanding target has no wall clock to read; a node takes its stamps from
// its messages or from `rclcpp::Clock`), `displayTimePoint()` (it returns a
// `std::string`), `IDuration`, and any conversion to or from a
// `std::chrono` type. Code that `duration_cast`s a stamp needs
// `durationToSec`/`count()` instead.

#ifndef TF2__TIME_HPP_
#define TF2__TIME_HPP_

#include <math.h>
#include <stdint.h>

// The standard headers upstream's file includes, which ported code then uses
// without including them itself. Only on the porting surface, whose C++ is
// hosted (`NROS_CPP_STD`), so a freestanding build includes nothing new.
#if defined(NROS_CPP_STD) // hosted-family: upstream-transitive
#include <chrono>
#include <cmath>
#include <string>
#endif

namespace tf2
{

/// A signed span of nanoseconds; upstream's `std::chrono::nanoseconds`.
class Duration
{
public:
  constexpr Duration()
  : ns_(0) {}
  constexpr explicit Duration(int64_t nanoseconds)
  : ns_(nanoseconds) {}

  /// Nanoseconds, as `std::chrono::nanoseconds::count()` returns them.
  constexpr int64_t count() const {return ns_;}
  /// States that `count()` is nanoseconds, so `rclcpp::Duration` converts from
  /// it implicitly, as upstream's does from `std::chrono::nanoseconds`.
  static constexpr bool nros_counts_nanoseconds = true;
  static constexpr Duration zero() {return Duration();}

  constexpr Duration operator+(const Duration & o) const {return Duration(ns_ + o.ns_);}
  constexpr Duration operator-(const Duration & o) const {return Duration(ns_ - o.ns_);}
  constexpr Duration operator-() const {return Duration(-ns_);}
  Duration & operator+=(const Duration & o) {ns_ += o.ns_; return *this;}
  Duration & operator-=(const Duration & o) {ns_ -= o.ns_; return *this;}

  constexpr bool operator==(const Duration & o) const {return ns_ == o.ns_;}
  constexpr bool operator!=(const Duration & o) const {return ns_ != o.ns_;}
  constexpr bool operator<(const Duration & o) const {return ns_ < o.ns_;}
  constexpr bool operator<=(const Duration & o) const {return ns_ <= o.ns_;}
  constexpr bool operator>(const Duration & o) const {return ns_ > o.ns_;}
  constexpr bool operator>=(const Duration & o) const {return ns_ >= o.ns_;}

private:
  int64_t ns_;
};

/// A point in time, as a `Duration` since the epoch; upstream's
/// `std::chrono::time_point<std::chrono::system_clock, Duration>`.
class TimePoint
{
public:
  constexpr TimePoint()
  : since_epoch_() {}
  constexpr explicit TimePoint(const Duration & since_epoch)
  : since_epoch_(since_epoch) {}

  constexpr Duration time_since_epoch() const {return since_epoch_;}

  constexpr TimePoint operator+(const Duration & d) const {return TimePoint(since_epoch_ + d);}
  constexpr TimePoint operator-(const Duration & d) const {return TimePoint(since_epoch_ - d);}
  constexpr Duration operator-(const TimePoint & o) const {return since_epoch_ - o.since_epoch_;}
  TimePoint & operator+=(const Duration & d) {since_epoch_ += d; return *this;}
  TimePoint & operator-=(const Duration & d) {since_epoch_ -= d; return *this;}

  constexpr bool operator==(const TimePoint & o) const {return since_epoch_ == o.since_epoch_;}
  constexpr bool operator!=(const TimePoint & o) const {return since_epoch_ != o.since_epoch_;}
  constexpr bool operator<(const TimePoint & o) const {return since_epoch_ < o.since_epoch_;}
  constexpr bool operator<=(const TimePoint & o) const {return since_epoch_ <= o.since_epoch_;}
  constexpr bool operator>(const TimePoint & o) const {return since_epoch_ > o.since_epoch_;}
  constexpr bool operator>=(const TimePoint & o) const {return since_epoch_ >= o.since_epoch_;}

private:
  Duration since_epoch_;
};

// This is the zero time in ROS
static const TimePoint TimePointZero = TimePoint(Duration::zero());

inline Duration durationFromSec(double t_sec)
{
  int32_t sec, nsec;
  sec = static_cast<int32_t>(floor(t_sec));
  nsec = static_cast<int32_t>(round((t_sec - sec) * 1e9));
  // avoid rounding errors
  sec += (nsec / 1000000000l);
  nsec %= 1000000000l;
  return Duration(static_cast<int64_t>(sec) * 1000000000ll + nsec);
}

inline TimePoint timeFromSec(double t_sec)
{
  return TimePoint(durationFromSec(t_sec));
}

inline double durationToSec(const tf2::Duration & input)
{
  int64_t count = input.count();
  int32_t sec, nsec;
  nsec = static_cast<int32_t>(count % 1000000000l);
  sec = static_cast<int32_t>((count - nsec) / 1000000000l);

  double sec_double, nsec_double;
  nsec_double = 1e-9 * static_cast<double>(nsec);
  sec_double = static_cast<double>(sec);
  return sec_double + nsec_double;
}

inline double timeToSec(const TimePoint & timepoint)
{
  return durationToSec(timepoint.time_since_epoch());
}

}  // namespace tf2

#endif  // TF2__TIME_HPP_

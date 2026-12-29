// Copyright 2008, Willow Garage, Inc. All rights reserved.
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
//    * Neither the name of the Willow Garage nor the names of its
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

// nano-ros: AUTHORED, standing for upstream's `tf2/transform_datatypes.hpp`
// (geometry2 0.25.24, see UPSTREAM.toml). `Stamped<T>` is upstream's: a `T`
// with `stamp_` and `frame_id_` members, the same constructors, `setData`,
// assignment and `operator==`, so a ported call site such as
//
//     out.stamp_ = tf2_ros::fromMsg(msg.header.stamp);
//     out.frame_id_ = msg.header.frame_id;
//     out.setData(tmp);
//
// compiles and means the same. Two member types differ, because upstream's
// exist on no freestanding target: `stamp_` is the `tf2::TimePoint` of
// `tf2/time.hpp` (see there), and `frame_id_` is `tf2::FrameId`, a
// fixed-capacity string held inline where upstream has a `std::string`. It
// assigns from a C string or from anything with `c_str()` (a message's
// `rclcpp::FixedString<N>` frame id, or a `std::string` where one exists),
// converts to `const char *` (so `msg.header.frame_id = out.frame_id_;`
// works), and keeps `kFrameIdCapacity` characters, the code generator's
// default for an unbounded string, so a message's frame id copies whole. A
// longer one is cut, as a message's own string field cuts it.
//
// Left out: `WithCovarianceStamped`, whose covariance is a
// `std::array<std::array<double, 6>, 6>`; a later port that needs it adds it
// here.

#ifndef TF2__TRANSFORM_DATATYPES_HPP_
#define TF2__TRANSFORM_DATATYPES_HPP_

#include <stddef.h>
#include <string.h>

// The standard headers upstream's file includes, which ported code then uses
// without including them itself. Only on the porting surface, whose C++ is
// hosted (`NROS_CPP_STD`), so a freestanding build includes nothing new.
#if defined(NROS_CPP_STD) // hosted-family: upstream-transitive
#include <array>
#include <chrono>
#include <string>
#endif

#include "tf2/time.hpp"

namespace tf2
{

/// Characters a `FrameId` keeps: the code generator's default capacity for an
/// unbounded string, which is what `std_msgs/Header.frame_id` is.
constexpr size_t kFrameIdCapacity = 256;

/// A frame id held inline, standing for upstream's `std::string frame_id_`.
class FrameId
{
public:
  FrameId() {data_[0] = '\0';}
  // NOLINTNEXTLINE(google-explicit-constructor)
  FrameId(const char * s) {assign(s);}
  /// From anything with `c_str()`: a message's `rclcpp::FixedString<N>`, or a
  /// `std::string` where the target has one.
  template<typename S, typename = decltype(static_cast<const char *>(
      static_cast<const S *>(nullptr)->c_str()))>
  // NOLINTNEXTLINE(google-explicit-constructor)
  FrameId(const S & s) {assign(s.c_str());}

  FrameId & operator=(const char * s) {assign(s); return *this;}
  template<typename S, typename = decltype(static_cast<const char *>(
      static_cast<const S *>(nullptr)->c_str()))>
  FrameId & operator=(const S & s) {assign(s.c_str()); return *this;}

  const char * c_str() const {return data_;}
  // NOLINTNEXTLINE(google-explicit-constructor)
  operator const char *() const {return data_;}
  size_t size() const {return strlen(data_);}
  size_t length() const {return size();}
  bool empty() const {return data_[0] == '\0';}
  static constexpr size_t capacity() {return kFrameIdCapacity;}

  bool operator==(const FrameId & o) const {return strcmp(data_, o.data_) == 0;}
  bool operator!=(const FrameId & o) const {return !(*this == o);}
  bool operator==(const char * s) const {return s != nullptr && strcmp(data_, s) == 0;}
  bool operator!=(const char * s) const {return !(*this == s);}

private:
  void assign(const char * s)
  {
    size_t i = 0;
    if (s != nullptr) {
      for (; i < kFrameIdCapacity && s[i] != '\0'; ++i) {
        data_[i] = s[i];
      }
    }
    data_[i] = '\0';
  }

  char data_[kFrameIdCapacity + 1];
};

/** \brief The data type which will be cross compatible with geometry_msgs
 * This is the tf2 datatype equivalent of a MessageStamped */
template<typename T>
class Stamped : public T
{
public:
  TimePoint stamp_;   ///< The timestamp associated with this data
  FrameId frame_id_;   ///< The frame_id associated this data

  /** Default constructor */
  Stamped()
  : frame_id_("NO_ID_STAMPED_DEFAULT_CONSTRUCTION")
  {
  }

  /** Full constructor */
  Stamped(const T & input, const TimePoint & timestamp, const FrameId & frame_id)
  : T(input), stamp_(timestamp), frame_id_(frame_id)
  {
  }

  /** Copy Constructor */
  Stamped(const Stamped<T> & s)
  : T(s),
    stamp_(s.stamp_),
    frame_id_(s.frame_id_)
  {
  }

  /** Set the data element */
  void setData(const T & input) {*static_cast<T *>(this) = input;}

  Stamped & operator=(const Stamped<T> & s)
  {
    T::operator=(s);
    this->stamp_ = s.stamp_;
    this->frame_id_ = s.frame_id_;
    return *this;
  }
};

/** \brief Comparison Operator for Stamped datatypes */
template<typename T>
bool operator==(const Stamped<T> & a, const Stamped<T> & b)
{
  return a.frame_id_ == b.frame_id_ && a.stamp_ == b.stamp_ &&
         static_cast<const T &>(a) == static_cast<const T &>(b);
}

}  // namespace tf2

#endif  // TF2__TRANSFORM_DATATYPES_HPP_

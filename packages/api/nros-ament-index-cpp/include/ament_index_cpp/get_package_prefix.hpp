// Copyright 2017 Open Source Robotics Foundation, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
// nano-ros stand-in for upstream ament_index_cpp 1.4.1's
// `ament_index_cpp/get_package_prefix.hpp`. Same names; the argument is any
// string (a `const char*` or anything with `c_str()`) and the
// result a SharePath, because upstream's std::string does not exist on a
// freestanding target. The prefix is the image's one install prefix, decided
// at run time.
//
// PackageNotFoundError is always declared, so an upstream `catch` compiles
// everywhere. It derives from std::out_of_range where <stdexcept> exists, with
// upstream's message, and it is thrown only when exceptions are enabled;
// otherwise a miss takes the image's fatal path, naming the package.
// `package_name` is a data member as upstream's is, holding a copy of the name
// (truncated past 255 bytes, since it only reaches a diagnostic).

#ifndef AMENT_INDEX_CPP__GET_PACKAGE_PREFIX_HPP_
#define AMENT_INDEX_CPP__GET_PACKAGE_PREFIX_HPP_

#include "ament_index_cpp/nros_detail.hpp"
#include "ament_index_cpp/visibility_control.h"

namespace ament_index_cpp
{

class PackageNotFoundError
#if NROS_AMENT_INDEX_HAS_STDEXCEPT
  : public std::out_of_range
#endif
{
public:
  template<class S>
  explicit PackageNotFoundError(const S & package_name_in)
#if NROS_AMENT_INDEX_HAS_STDEXCEPT
  : std::out_of_range(message(nros_detail::cstr(package_name_in)).c_str()),
    package_name(nros_detail::cstr(package_name_in))
#else
  : package_name(nros_detail::cstr(package_name_in))
#endif
  {}

  /// package name used in the exception message
  const nros_detail::Name package_name;

#if NROS_AMENT_INDEX_HAS_STDEXCEPT

private:
  // Upstream's: "package '<name>' not found, searching: [<paths>]".
  static nros_detail::FixedString<512> message(const char * name)
  {
    nros_detail::FixedString<512> m;
    const char * parts[] = {"package '", name, "' not found, searching: [",
      nros_ament_index_prefix(), "]"};
    for (const char * p : parts) {
      if (!m.try_append(p, strlen(p))) {
        break;
      }
    }
    return m;
  }
#endif
};

namespace nros_detail
{

// The package's prefix, or the upstream miss: PackageNotFoundError where
// exceptions exist, the fatal path otherwise.
inline const char * require_package(const char * name)
{
  if (!has_package(name)) {
#if defined(__cpp_exceptions)
    throw PackageNotFoundError(name);
#else
    nros_ament_index_fatal(
      "ament_index_cpp: package not found in this image's index; declare it in "
      "package.xml", name);
#endif
  }
  return prefix();
}

}  // namespace nros_detail

/**
 * \param[in] package_name the name of the package to locate.
 * \return installation prefix path in which the package was found.
 * \throws PackageNotFoundError when the given package is not found.
 */
template<class S>
SharePath
get_package_prefix(const S & package_name)
{
  SharePath out;
  out.append(nros_detail::require_package(nros_detail::cstr(package_name)));
  return out;
}

}  // namespace ament_index_cpp

#endif  // AMENT_INDEX_CPP__GET_PACKAGE_PREFIX_HPP_

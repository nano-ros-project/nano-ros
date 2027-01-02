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
// `ament_index_cpp/get_package_share_directory.hpp`:
// `<prefix>/share/<package>` as a SharePath. `std::string dir =
// get_package_share_directory("p");` and
// `get_package_share_directory("p") + "/config/x.yaml"` compile unchanged.

#ifndef AMENT_INDEX_CPP__GET_PACKAGE_SHARE_DIRECTORY_HPP_
#define AMENT_INDEX_CPP__GET_PACKAGE_SHARE_DIRECTORY_HPP_

#include "ament_index_cpp/get_package_prefix.hpp"
#include "ament_index_cpp/visibility_control.h"

namespace ament_index_cpp
{

/**
 * \param[in] package_name the name of the package to locate.
 * \return share path of the package.
 * \throws PackageNotFoundError when the given package is not found.
 */
template<class S>
SharePath
get_package_share_directory(const S & package_name)
{
  const char * name = nros_detail::cstr(package_name);
  SharePath out;
  out.append(nros_detail::require_package(name));
  out.append("/share/");
  out.append(name);
  return out;
}

}  // namespace ament_index_cpp

#endif  // AMENT_INDEX_CPP__GET_PACKAGE_SHARE_DIRECTORY_HPP_

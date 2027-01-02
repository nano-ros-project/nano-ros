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
// `ament_index_cpp/get_resource.hpp`. The content and prefix
// are assigned through any string type constructible from (const char*,
// size_t), std::string among them. Resources are the markers the image's
// closure packages install; the `packages` type is answered from the index,
// with upstream's empty content.

#ifndef AMENT_INDEX_CPP__GET_RESOURCE_HPP_
#define AMENT_INDEX_CPP__GET_RESOURCE_HPP_

#include "ament_index_cpp/nros_detail.hpp"
#include "ament_index_cpp/visibility_control.h"

namespace ament_index_cpp
{

/**
 * \param[in] resource_type type of the resource
 * \param[in] resource_name name of the resource
 * \param[out] content content of the resource
 * \param[out] prefix_path the installation prefix of the given resource if found.
 * \return `true` is the resource exists, `false` otherwise.
 * \throws std::runtime_error if resource_type or resource_name are empty.
 */
template<class T, class N, class S>
bool
get_resource(
  const T & resource_type,
  const N & resource_name,
  S & content,
  S * prefix_path = nullptr)
{
  const char * type = nros_detail::cstr(resource_type);
  const char * name = nros_detail::cstr(resource_name);
  nros_detail::require_nonempty(type, 
    "ament_index_cpp::get_resource() resource type must not be empty");
  nros_detail::require_nonempty(name, 
    "ament_index_cpp::get_resource() resource name must not be empty");
  if (nros_detail::is_packages_type(type)) {
    if (!nros_detail::has_package(name)) {
      return false;
    }
    content = S("", 0);
  } else {
    const nros_ament_index_resource_t * r = nros_detail::find_resource(type, name);
    if (r == nullptr) {
      return false;
    }
    content = S(r->content, r->content_len);
  }
  const char * p = nros_detail::prefix();
  nros_detail::assign(prefix_path, p, strlen(p));
  return true;
}

}  // namespace ament_index_cpp

#endif  // AMENT_INDEX_CPP__GET_RESOURCE_HPP_

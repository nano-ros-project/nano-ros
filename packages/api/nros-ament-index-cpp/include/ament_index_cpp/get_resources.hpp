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
// `ament_index_cpp/get_resources.hpp`: the resources of one
// type among the image's closure packages, as a ResourceList that converts to
// upstream's std::map<std::string, std::string>.

#ifndef AMENT_INDEX_CPP__GET_RESOURCES_HPP_
#define AMENT_INDEX_CPP__GET_RESOURCES_HPP_

#include "ament_index_cpp/nros_detail.hpp"
#include "ament_index_cpp/visibility_control.h"

namespace ament_index_cpp
{

/**
 * \param resource_type type of the resource.
 * \return a map of resources names to their installation prefix.
 * \throws std::runtime_error if resource_type is empty.
 */
template<class T>
ResourceList
get_resources(const T & resource_type)
{
  const char * type = nros_detail::cstr(resource_type);
  nros_detail::require_nonempty(type, 
    "ament_index_cpp::get_resources() resource type must not be empty");
  return ResourceList(type);
}

}  // namespace ament_index_cpp

#endif  // AMENT_INDEX_CPP__GET_RESOURCES_HPP_

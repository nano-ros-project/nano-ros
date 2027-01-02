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
// `ament_index_cpp/get_search_paths.hpp`. An image has one
// install prefix, so the list has one entry; it converts to upstream's
// std::list<std::string>. AMENT_PREFIX_PATH is not read.

#ifndef AMENT_INDEX_CPP__GET_SEARCH_PATHS_HPP_
#define AMENT_INDEX_CPP__GET_SEARCH_PATHS_HPP_

#include "ament_index_cpp/nros_detail.hpp"
#include "ament_index_cpp/visibility_control.h"

namespace ament_index_cpp
{

/**
 * \return a list with the searcheable paths
 */
inline
PathList
get_search_paths()
{
  return PathList();
}

}  // namespace ament_index_cpp

#endif  // AMENT_INDEX_CPP__GET_SEARCH_PATHS_HPP_

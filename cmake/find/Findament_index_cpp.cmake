# Find module for ament_index_cpp — RFC-0163 (ament_index_cpp as bundled
# assets), GitHub #8284; part of nano-ros's CMake package.
#
# nano-ros's port at `packages/api/nros-ament-index-cpp/`: upstream 1.4.1's
# seven entry points with upstream's names, freestanding, answering from the
# image's generated index and the install prefix its platform decides at run
# time. This module used to set ament_index_cpp_FOUND and nothing else, so
# find_package succeeded and the first `#include <ament_index_cpp/...>` failed.
# Module mode is searched before config mode, so a host with ROS installed
# still gets this port.
include("${CMAKE_CURRENT_LIST_DIR}/_NrosPortedLibrary.cmake")
_nros_ported_library(nros-ament-index-cpp nros-ament-index-cpp)

if(TARGET ament_index_cpp::ament_index_cpp)
    set(ament_index_cpp_FOUND TRUE)
else()
    set(ament_index_cpp_FOUND FALSE)
endif()

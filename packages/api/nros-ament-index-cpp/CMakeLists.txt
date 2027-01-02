# nros-ament-index-cpp — RFC-0163 (ament_index_cpp as bundled assets), GitHub #8284.
#
# Header-only `ament_index_cpp`: upstream 1.4.1's seven entry points with
# upstream's names, answering from the image's generated index and the install
# prefix its platform decides at run time (UPSTREAM.toml lists the authored
# stand-ins). `cmake/find/Findament_index_cpp.cmake` adds this directory.

cmake_minimum_required(VERSION 3.20)
project(nros-ament-index-cpp LANGUAGES CXX)

add_library(nros-ament-index-cpp INTERFACE)
target_include_directories(nros-ament-index-cpp INTERFACE
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)
target_compile_features(nros-ament-index-cpp INTERFACE cxx_std_17)

if(NOT TARGET ament_index_cpp::ament_index_cpp)
    add_library(ament_index_cpp::ament_index_cpp ALIAS nros-ament-index-cpp)
endif()

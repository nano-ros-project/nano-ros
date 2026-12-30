# nros-generate-parameter-library — RFC-0156 D8 (ported ROS libraries), GitHub #7076.
#
# The runtime half of nano-ros's `generate_parameter_library`: the support
# header a generated `<target>.hpp` includes (validators, conversions, the
# startup refusal). The generator itself is the CLI (`nros dev codegen
# param-library`); `cmake/find/Findgenerate_parameter_library.cmake` defines
# the CMake function that runs it and adds this directory.

cmake_minimum_required(VERSION 3.20)
project(nros-generate-parameter-library LANGUAGES CXX)

add_library(nros-generate-parameter-library INTERFACE)
target_include_directories(nros-generate-parameter-library INTERFACE
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)
target_compile_features(nros-generate-parameter-library INTERFACE cxx_std_17)

if(NOT TARGET generate_parameter_library::generate_parameter_library)
    add_library(generate_parameter_library::generate_parameter_library
        ALIAS nros-generate-parameter-library)
endif()

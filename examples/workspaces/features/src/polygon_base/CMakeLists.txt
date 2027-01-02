cmake_minimum_required(VERSION 3.22)
project(polygon_base VERSION 0.1.0 LANGUAGES CXX)

# The base class plugins implement: a header, nothing to compile.
add_library(polygon_base INTERFACE)
target_include_directories(polygon_base INTERFACE
    "$<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>")
target_compile_features(polygon_base INTERFACE cxx_std_17)
if(NOT TARGET polygon_base::polygon_base)
    add_library(polygon_base::polygon_base ALIAS polygon_base)
endif()

# nros-class-loader -- RFC-0164 (the build-time plugin table), GitHub #8297.
#
# Header-only `class_loader`: upstream 2.2.0's ClassLoader,
# MultiLibraryClassLoader, exceptions and registration macros, answered from
# the plugin table the image's entry generates instead of `dlopen`
# (UPSTREAM.toml lists the authored stand-ins). `cmake/find/Findclass_loader.cmake`
# adds this directory.

cmake_minimum_required(VERSION 3.20)
project(nros-class-loader LANGUAGES CXX)

add_library(nros-class-loader INTERFACE)
target_include_directories(nros-class-loader INTERFACE
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)
target_compile_features(nros-class-loader INTERFACE cxx_std_17)

if(NOT TARGET class_loader::class_loader)
    add_library(class_loader::class_loader ALIAS nros-class-loader)
endif()

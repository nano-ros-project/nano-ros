# nros-pluginlib -- RFC-0164 (the build-time plugin table), GitHub #8297.
#
# Header-only `pluginlib`: upstream 5.1.5's ClassLoader<T>, exceptions and
# PLUGINLIB_EXPORT_CLASS, over nano-ros's class_loader and the plugin table the
# image's entry generates (UPSTREAM.toml lists the authored stand-ins).
# `cmake/find/Findpluginlib.cmake` adds this directory after class_loader's.

cmake_minimum_required(VERSION 3.20)
project(nros-pluginlib LANGUAGES CXX)

add_library(nros-pluginlib INTERFACE)
target_include_directories(nros-pluginlib INTERFACE
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)
target_compile_features(nros-pluginlib INTERFACE cxx_std_17)
target_link_libraries(nros-pluginlib INTERFACE nros-class-loader)

if(NOT TARGET pluginlib::pluginlib)
    add_library(pluginlib::pluginlib ALIAS nros-pluginlib)
endif()

cmake_minimum_required(VERSION 3.22)
project(cpp_polygon_plugins_pkg VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(nano_ros REQUIRED)
find_package(pluginlib REQUIRED)

# pluginlib's tutorial, unchanged: a library of plugins and the description
# file naming it. The image links the library because its entry names each
# plugin; no static constructor registers anything.
add_library(polygon_plugins STATIC src/polygon_plugins.cpp)
target_link_libraries(polygon_plugins PUBLIC pluginlib::pluginlib polygon_base::polygon_base)

pluginlib_export_plugin_description_file(polygon_base plugins.xml)

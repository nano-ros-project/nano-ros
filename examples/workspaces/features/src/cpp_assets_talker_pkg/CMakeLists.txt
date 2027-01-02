cmake_minimum_required(VERSION 3.22)
project(cpp_assets_talker_pkg VERSION 0.1.0 LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(nano_ros REQUIRED)
find_package(ament_index_cpp REQUIRED)

# A node that reads a file its package installs to share/, the ROS convention
# for configuration: the image bundles what the package installs there, and
# ament_index_cpp's share directory opens with fopen (see src/AssetsTalker.cpp).
nano_ros_auto_add_library(cpp_assets_talker_lib STATIC src/AssetsTalker.cpp)
target_link_libraries(cpp_assets_talker_lib PUBLIC ament_index_cpp::ament_index_cpp)

nros_components_register_node(cpp_assets_talker_lib
    PLUGIN cpp_assets_talker_pkg::AssetsTalker
    EXECUTABLE cpp_assets_talker
    SHAPE configure)

# What the image bundles: the config directory, and one resource marker.
install(DIRECTORY config DESTINATION share/${PROJECT_NAME})
ament_index_register_resource(nros_assets_demo CONTENT "bundled")

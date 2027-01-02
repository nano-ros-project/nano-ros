cmake_minimum_required(VERSION 3.22)
project(cpp_plugin_talker_pkg VERSION 0.1.0 LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(nano_ros REQUIRED)
find_package(pluginlib REQUIRED)

# A node that creates the plugin a parameter names (see src/PluginTalker.cpp).
# It links no plugin library: the image's entry does, from its plugin table.
nano_ros_auto_add_library(cpp_plugin_talker_lib STATIC src/PluginTalker.cpp)
target_link_libraries(cpp_plugin_talker_lib PUBLIC pluginlib::pluginlib polygon_base::polygon_base)

nros_components_register_node(cpp_plugin_talker_lib
    PLUGIN cpp_plugin_talker_pkg::PluginTalker
    EXECUTABLE cpp_plugin_talker
    SHAPE configure)

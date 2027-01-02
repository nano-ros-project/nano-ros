cmake_minimum_required(VERSION 3.22)
project(dg_cpp_pkg VERSION 0.1.0 LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(nano_ros REQUIRED)

nano_ros_auto_add_library(dg_cpp_lib STATIC src/Sender.cpp)
nros_components_register_node(dg_cpp_lib
    HEADER dg_cpp_pkg/Sender.hpp
    PLUGIN dg_cpp_pkg::Sender
    EXECUTABLE dg_cpp
    SHAPE rclcpp)

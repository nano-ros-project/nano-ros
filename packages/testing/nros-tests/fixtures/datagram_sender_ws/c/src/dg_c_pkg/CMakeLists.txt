cmake_minimum_required(VERSION 3.22)
project(dg_c_pkg VERSION 0.1.0 LANGUAGES C)

set(CMAKE_C_STANDARD 11)
set(CMAKE_C_STANDARD_REQUIRED ON)

find_package(nano_ros REQUIRED)

nano_ros_auto_add_library(dg_c_lib STATIC src/Sender.c)
nros_components_register_node(dg_c_lib
    PLUGIN dg_c_pkg::Sender
    EXECUTABLE dg_c
    SHAPE configure
    TYPED)

cmake_minimum_required(VERSION 3.22)
project(cpp_parameter_client LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

# The `parameter_client` capability is the bringup's `[system] features`
# (`../cpp_parameter_client_bringup/system.toml`): a workspace image imports
# the runtime with those axes before this file runs.

find_package(nano_ros REQUIRED)

# One program for every image: on a board the build renames its `main` and
# calls it from the board's startup.
nano_ros_add_executable(cpp_parameter_client src/main.cpp)

install(TARGETS cpp_parameter_client DESTINATION lib/${PROJECT_NAME})
ament_package()

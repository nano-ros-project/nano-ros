# Find module for ament_cmake_gen_version_h -- part of nano-ros's CMake package
# (GitHub #8176). It provides one verb, `ament_generate_version_header`, which
# nano-ros defines in NanoRosAmentSurface.cmake. Without this module the call
# fell through to the installed ROS package in CONFIG mode, whose function
# needs the ament internal `ament_package_xml`; with no ROS on the CMake path
# the find failed outright. Either way a stock `tf2_ros` stopped here.
set(ament_cmake_gen_version_h_FOUND TRUE)

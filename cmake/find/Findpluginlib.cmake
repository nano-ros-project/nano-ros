# Find module for pluginlib -- RFC-0164 (the build-time plugin table),
# GitHub #8297; part of nano-ros's CMake package.
#
# nano-ros's port at `packages/api/nros-pluginlib/`: upstream 5.1.5's
# ClassLoader<T> and PLUGINLIB_EXPORT_CLASS with upstream's names,
# freestanding, over nano-ros's class_loader. Every plugin is linked at build
# time and chosen from the generated table; no plugin description file is read
# at run time. Module mode is searched before config mode, so a host with ROS
# installed still gets this port.
include("${CMAKE_CURRENT_LIST_DIR}/_NrosPortedLibrary.cmake")
_nros_ported_library(nros-class-loader nros-class-loader)
_nros_ported_library(nros-pluginlib nros-pluginlib)

if(TARGET pluginlib::pluginlib)
    set(pluginlib_FOUND TRUE)
else()
    set(pluginlib_FOUND FALSE)
endif()

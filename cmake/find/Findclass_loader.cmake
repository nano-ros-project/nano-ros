# Find module for class_loader -- RFC-0164 (the build-time plugin table),
# GitHub #8297; part of nano-ros's CMake package.
#
# nano-ros's port at `packages/api/nros-class-loader/`: upstream 2.2.0's
# loaders and registration macros with upstream's names, freestanding,
# answering from the plugin table the image's entry generates. Nothing is
# loaded at run time. Module mode is searched before config mode, so a host
# with ROS installed still gets this port.
include("${CMAKE_CURRENT_LIST_DIR}/_NrosPortedLibrary.cmake")
_nros_ported_library(nros-class-loader nros-class-loader)

if(TARGET class_loader::class_loader)
    set(class_loader_FOUND TRUE)
else()
    set(class_loader_FOUND FALSE)
endif()

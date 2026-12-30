# Find module for generate_parameter_library — part of nano-ros's CMake package.
#
# RFC-0156 D8/D8a, GitHub #7076. Upstream's package runs a Python generator
# that writes rclcpp parameter code from a parameter YAML. nano-ros carries the
# INPUT, not the output: `generate_parameter_library(<target> <yaml>)` here has
# upstream's name and arguments, and runs `nros dev codegen param-library` at
# build time, which reads the same YAML and writes a header with upstream's
# `Params` / `ParamListener` surface over nano-ros's rclcpp.
#
# The generated header includes `rcl_interfaces` (its `update()` returns a
# `SetParametersResult`), so the support target carries that message package,
# as upstream's target carries its dependencies.
include("${CMAKE_CURRENT_LIST_DIR}/_NrosPortedLibrary.cmake")
_nros_ported_library(nros-generate-parameter-library nros-generate-parameter-library
    MSGS rcl_interfaces)
if(NOT COMMAND nros_resolve_cli)
    include("${CMAKE_CURRENT_LIST_DIR}/../NanoRosCli.cmake")
endif()

# generate_parameter_library(<target> <yaml> [<validation_header>])
#
# Upstream's signature. Writes
# `${CMAKE_CURRENT_BINARY_DIR}/include/${PROJECT_NAME}/<target>.hpp`, included
# as `<${PROJECT_NAME}/<target>.hpp>`, and defines the INTERFACE target
# `<target>` carrying that include directory. The YAML and the CLI are both
# DEPENDS of the generating command, so an edit to either regenerates.
#
# A function where upstream's is a macro: upstream's leaks its validation
# header variable into the caller, and a later call without one reuses it.
function(generate_parameter_library LIB_NAME YAML_FILE)
    if(ARGC GREATER 2)
        # RFC-0156 D8a: a custom validator is C++ written against rsl.
        message(FATAL_ERROR
            "generate_parameter_library(${LIB_NAME} ...): the custom validation header "
            "(third argument, `${ARGV2}`) is not supported by nano-ros yet. A custom "
            "validator is C++ written against rsl, which nano-ros does not carry. Use the "
            "built-in validators in the YAML, or drop the third argument.")
    endif()
    get_filename_component(_gpl_yaml "${YAML_FILE}" ABSOLUTE BASE_DIR "${CMAKE_CURRENT_SOURCE_DIR}")
    if(NOT EXISTS "${_gpl_yaml}")
        message(FATAL_ERROR
            "generate_parameter_library(${LIB_NAME} ...): no parameter YAML at `${_gpl_yaml}`")
    endif()
    nros_resolve_cli(_gpl_tool)
    if(NOT _gpl_tool)
        message(FATAL_ERROR
            "generate_parameter_library(${LIB_NAME} ...): no `nros` CLI to generate with. "
            "Build it with ./scripts/bootstrap.sh (contributors: just setup-cli), or set NROS_CLI.")
    endif()
    set(_gpl_dir "${CMAKE_CURRENT_BINARY_DIR}/include")
    set(_gpl_out "${_gpl_dir}/${PROJECT_NAME}/${LIB_NAME}.hpp")
    add_custom_command(
        OUTPUT "${_gpl_out}"
        COMMAND "${_gpl_tool}" dev codegen param-library --yaml "${_gpl_yaml}" --output "${_gpl_out}"
        DEPENDS "${_gpl_yaml}" "${_gpl_tool}"
        COMMENT "generate_parameter_library: ${PROJECT_NAME}/${LIB_NAME}.hpp"
        VERBATIM)
    add_custom_target(${LIB_NAME}__nros_generate DEPENDS "${_gpl_out}")
    add_library(${LIB_NAME} INTERFACE)
    add_dependencies(${LIB_NAME} ${LIB_NAME}__nros_generate)
    target_include_directories(${LIB_NAME} INTERFACE "$<BUILD_INTERFACE:${_gpl_dir}>")
    target_link_libraries(${LIB_NAME} INTERFACE nros-generate-parameter-library)
endfunction()

if(TARGET nros-generate-parameter-library)
    set(generate_parameter_library_FOUND TRUE)
else()
    set(generate_parameter_library_FOUND FALSE)
endif()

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
if(NOT COMMAND nros_resolve_cli)
    include("${CMAKE_CURRENT_LIST_DIR}/../NanoRosCli.cmake")
endif()
if(NOT COMMAND nros_cli_rows)
    include("${CMAKE_CURRENT_LIST_DIR}/../NanoRosCliRows.cmake")
endif()

# pluginlib_export_plugin_description_file(<base_pkg> <relative_filename>)
#
# RFC-0164 D1, GitHub #8297. Upstream's name and arguments, and upstream's
# effect on the install: the file goes to `share/${PROJECT_NAME}/<dir>`, and
# the marker `share/ament_index/resource_index/<base_pkg>__pluginlib__plugin/
# ${PROJECT_NAME}` lists one `share/...` path per file the package exports
# under that base package (upstream writes it at ament_package(); here each
# call rewrites it with every file so far).
#
# Beyond upstream, at configure time, it reads the file through
# `nros dev codegen plugin-record`, which writes the record the image's
# plugin table is generated from and refuses what the table cannot hold:
#   * a file upstream's loader would reject, and a class whose `type` or
#     `base_class_type` cannot be forward-declared (the CLI, naming the file
#     and the class);
#   * a lookup name another exported file already declares under the same
#     base package (here, naming both files);
#   * a `library path` that names no CMake target once the whole tree is
#     configured (checked at the end of the top-level directory): upstream
#     `dlopen`s a file of that name, and here the image links that target.
function(pluginlib_export_plugin_description_file plugin_category relative_filename)
    set(_pl_abs "${CMAKE_CURRENT_SOURCE_DIR}/${relative_filename}")
    if(NOT EXISTS "${_pl_abs}")
        message(FATAL_ERROR "Given plugin description file '${_pl_abs}' does not exist")
    endif()
    get_filename_component(_pl_dir "${relative_filename}" DIRECTORY)
    install(FILES "${relative_filename}" DESTINATION "share/${PROJECT_NAME}/${_pl_dir}")
    set(_pl_share "share/${PROJECT_NAME}/${relative_filename}")

    # The marker: every file this package exports under the category.
    set(_pl_key "NROS_PLUGINLIB_MARKER__${PROJECT_NAME}__${plugin_category}")
    get_property(_pl_had GLOBAL PROPERTY "${_pl_key}" SET)
    get_property(_pl_content GLOBAL PROPERTY "${_pl_key}")
    string(APPEND _pl_content "${_pl_share}\n")
    set_property(GLOBAL PROPERTY "${_pl_key}" "${_pl_content}")
    if(NOT COMMAND ament_index_register_resource)
        message(FATAL_ERROR
            "pluginlib_export_plugin_description_file(${plugin_category} ${relative_filename}): "
            "ament_index_register_resource is not defined; include nano-ros's "
            "NanoRosAmentSurface.cmake before find_package(pluginlib)")
    endif()
    if(_pl_had)
        ament_index_register_resource("${plugin_category}__pluginlib__plugin"
            CONTENT "${_pl_content}" SKIP_INSTALL)
    else()
        ament_index_register_resource("${plugin_category}__pluginlib__plugin"
            CONTENT "${_pl_content}")
    endif()

    # The record, read now, so the table needs no build step.
    nros_resolve_cli(_pl_tool OPTIONAL CONTEXT "pluginlib_export_plugin_description_file")
    if(NOT _pl_tool OR NOT EXISTS "${_pl_tool}")
        message(FATAL_ERROR
            "pluginlib_export_plugin_description_file(${plugin_category} ${relative_filename}): "
            "no `nros` CLI to read the file with. Build it with ./scripts/bootstrap.sh "
            "(contributors: just setup-cli), or set NROS_CLI.")
    endif()
    string(MAKE_C_IDENTIFIER "${PROJECT_NAME}__${plugin_category}__${relative_filename}" _pl_id)
    set(_pl_record "${CMAKE_BINARY_DIR}/nros/plugins/records/${_pl_id}.json")
    execute_process(
        COMMAND "${_pl_tool}" dev codegen plugin-record
            --base-pkg "${plugin_category}" --package "${PROJECT_NAME}"
            --file "${_pl_abs}" --share-path "${_pl_share}" --output "${_pl_record}"
        OUTPUT_VARIABLE _pl_out
        ERROR_VARIABLE _pl_err
        RESULT_VARIABLE _pl_rc)
    # The record is configure-time output: a new CLI, or an edit to the file,
    # re-runs the configure that wrote it.
    nros_codegen_tool_reconfigure("${_pl_tool}")
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${_pl_abs}")
    if(NOT _pl_rc EQUAL 0)
        nros_cli_failure(_pl_why "${_pl_rc}" "${_pl_err}")
        message(FATAL_ERROR
            "pluginlib_export_plugin_description_file(${plugin_category} ${relative_filename}) "
            "in ${PROJECT_NAME}: ${_pl_why}")
    endif()
    set_property(GLOBAL APPEND PROPERTY NROS_PLUGINLIB_RECORDS "${_pl_record}")

    nros_cli_rows(_pl_row "${_pl_out}" REQUIRE "^[^\t]+\t[^\t]+$"
        CONTEXT "`nros dev codegen plugin-record`")
    foreach(_i IN LISTS _pl_row_INDICES)
        string(FIND "${_pl_row_${_i}}" "\t" _pl_tab)
        string(SUBSTRING "${_pl_row_${_i}}" 0 ${_pl_tab} _pl_name)
        math(EXPR _pl_tab "${_pl_tab} + 1")
        string(SUBSTRING "${_pl_row_${_i}}" ${_pl_tab} -1 _pl_lib)
        # One lookup name per base package, as upstream's map keeps one (the
        # winner there depends on the order the files are read).
        string(MAKE_C_IDENTIFIER "${plugin_category}" _pl_cat)
        string(SHA1 _pl_nk "${_pl_name}")
        get_property(_pl_first GLOBAL PROPERTY "NROS_PLUGINLIB_NAME__${_pl_cat}__${_pl_nk}")
        if(_pl_first AND NOT _pl_first STREQUAL "${_pl_abs}")
            message(FATAL_ERROR
                "pluginlib: the lookup name `${_pl_name}` (base package ${plugin_category}) is "
                "declared by two plugin description files:\n  ${_pl_first}\n  ${_pl_abs}\n"
                "Upstream keeps whichever file it reads last. Rename one of them.")
        endif()
        set_property(GLOBAL PROPERTY "NROS_PLUGINLIB_NAME__${_pl_cat}__${_pl_nk}" "${_pl_abs}")
        set_property(GLOBAL APPEND PROPERTY NROS_PLUGINLIB_LIBRARIES "${_pl_lib}")
        set_property(GLOBAL APPEND PROPERTY NROS_PLUGINLIB_LIBRARY_FILES "${_pl_abs}")
    endforeach()

    get_property(_pl_deferred GLOBAL PROPERTY NROS_PLUGINLIB_CHECK_DEFERRED)
    if(NOT _pl_deferred)
        set_property(GLOBAL PROPERTY NROS_PLUGINLIB_CHECK_DEFERRED TRUE)
        cmake_language(DEFER DIRECTORY "${CMAKE_SOURCE_DIR}"
            CALL _nros_pluginlib_check_libraries)
    endif()
endfunction()

# At the end of the top-level directory, every target exists: each `library
# path` must name one.
function(_nros_pluginlib_check_libraries)
    get_property(_libs GLOBAL PROPERTY NROS_PLUGINLIB_LIBRARIES)
    get_property(_files GLOBAL PROPERTY NROS_PLUGINLIB_LIBRARY_FILES)
    list(LENGTH _libs _n)
    if(_n EQUAL 0)
        return()
    endif()
    math(EXPR _last "${_n} - 1")
    foreach(_i RANGE ${_last})
        list(GET _libs ${_i} _lib)
        list(GET _files ${_i} _file)
        if(NOT TARGET "${_lib}")
            message(FATAL_ERROR
                "pluginlib: ${_file} names the library `${_lib}` (its `library path`), and no "
                "CMake target of that name is defined in this build. Upstream loads a library "
                "file of that name at run time; nano-ros links the target into the image, so "
                "`library path` must be the plugin library's target name.")
        endif()
    endforeach()
endfunction()

if(TARGET pluginlib::pluginlib)
    set(pluginlib_FOUND TRUE)
else()
    set(pluginlib_FOUND FALSE)
endif()

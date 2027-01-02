# NanoRosAssets.cmake — an image's bundled assets (RFC-0163 D3, GitHub #8284).
#
# An image whose entry defines an `ament_index_cpp` index bundles what each
# package of its `package.xml` closure installs to `share/`, the same files
# colcon would put there. CMake writes each package's `cmake_install.cmake` at
# GENERATE time, after every configure script has run, so the staging is a
# BUILD step: one `NanoRosAssetStage.cmake` replay per closure package built
# in this tree, then `NanoRosAssetReport.cmake`, which prints the bundled
# bytes per package and in total, writes them to `report.json`, and refuses a
# bundle over the board's stated flash budget, naming both sizes.
#
# The step depends on each package's targets, so a file a package generates at
# build time exists before it is staged, and the image depends on the step. It
# runs on every build: an `install()` rule names files CMake has no edge to
# (a static config file edited in place), and staging is a copy of a few
# files. What reads the stage compares before it rewrites anything, so an
# unchanged stage re-links nothing.
include_guard(GLOBAL)

set(_NROS_ASSETS_DIR "${CMAKE_CURRENT_LIST_DIR}" CACHE INTERNAL "NanoRosAssets module dir")

# nros_assets_stage(TARGET <exe> NAME <entry> CLOSURE <closure.json> CLI <nros>
#                   PLATFORM <platform>)
#
# Then the staged tree becomes the image's asset store (RFC-0163 D4):
# `nros dev codegen asset-store` writes `<build>/nros/assets/<entry>/store.cpp`
# (only when it changes, so an unchanged stage re-links nothing), and the
# target compiles it. It defines the image's index and install prefix.
function(nros_assets_stage)
    cmake_parse_arguments(_NAS "" "TARGET;NAME;CLOSURE;CLI;PLATFORM" "" ${ARGN})
    if(NOT EXISTS "${_NAS_CLOSURE}")
        message(FATAL_ERROR
            "nros_assets_stage(${_NAS_NAME}): ${_NAS_CLOSURE} does not exist; the entry's "
            "codegen writes it (--closure-out) before this runs")
    endif()
    file(READ "${_NAS_CLOSURE}" _nas_json)
    string(JSON _nas_n LENGTH "${_nas_json}" packages)
    set(_nas_dir "${CMAKE_BINARY_DIR}/nros/assets/${_NAS_NAME}")
    set(_nas_stage "${_nas_dir}/stage")
    set(_nas_cmds COMMAND "${CMAKE_COMMAND}" -E rm -rf "${_nas_stage}")
    set(_nas_deps "")
    set(_nas_staged "")
    if(_nas_n GREATER 0)
        math(EXPR _nas_last "${_nas_n} - 1")
        foreach(_i RANGE ${_nas_last})
            string(JSON _nas_pkg GET "${_nas_json}" packages ${_i})
            get_property(_nas_bin GLOBAL PROPERTY NROS_PKG_BINARY_DIR_${_nas_pkg})
            get_property(_nas_src GLOBAL PROPERTY NROS_PKG_SOURCE_DIR_${_nas_pkg})
            # A package built in this tree. One resolved from the ament prefix
            # is indexed by name and bundles nothing unless a subset names it.
            if(NOT _nas_bin)
                continue()
            endif()
            list(APPEND _nas_cmds COMMAND "${CMAKE_COMMAND}"
                "-DNROS_ASSET_STAGE=${_nas_stage}"
                "-DNROS_ASSET_INSTALL_SCRIPT=${_nas_bin}/cmake_install.cmake"
                "-DNROS_ASSET_PACKAGE=${_nas_pkg}"
                "-DNROS_ASSET_PACKAGE_XML=${_nas_src}/package.xml"
                -P "${_NROS_ASSETS_DIR}/NanoRosAssetStage.cmake")
            get_property(_nas_targets DIRECTORY "${_nas_src}" PROPERTY BUILDSYSTEM_TARGETS)
            list(APPEND _nas_deps ${_nas_targets})
            list(APPEND _nas_staged "${_nas_pkg}")
        endforeach()
    endif()
    string(JSON _nas_budget ERROR_VARIABLE _nas_err GET "${_nas_json}" flash_budget)
    if(_nas_err OR _nas_budget STREQUAL "null")
        set(_nas_budget "")
    endif()
    list(APPEND _nas_cmds COMMAND "${CMAKE_COMMAND}"
        "-DNROS_ASSET_STAGE=${_nas_stage}"
        "-DNROS_ASSET_ENTRY=${_NAS_NAME}"
        "-DNROS_ASSET_REPORT=${_nas_dir}/report.json"
        "-DNROS_ASSET_FLASH_BUDGET=${_nas_budget}"
        -P "${_NROS_ASSETS_DIR}/NanoRosAssetReport.cmake")
    set(_nas_store "${_nas_dir}/store.cpp")
    # The store's generator is the CLI: a rebuilt `nros` re-configures, as it
    # does for the entry codegen, so the rule below names the current tool.
    nros_codegen_tool_reconfigure("${_NAS_CLI}")
    list(APPEND _nas_cmds COMMAND "${_NAS_CLI}" dev codegen asset-store
        --stage "${_nas_stage}" --closure "${_NAS_CLOSURE}" --out "${_nas_store}"
        --platform "${_NAS_PLATFORM}")
    add_custom_target(${_NAS_NAME}_nros_assets
        ${_nas_cmds}
        BYPRODUCTS "${_nas_store}"
        COMMENT "nano-ros: staging the assets ${_NAS_NAME} bundles (${_nas_staged})"
        VERBATIM)
    # The store needs only its own two headers: <nros/assets.h> from the C
    # API's source tree, scoped to this one file, and the ament_index_cpp
    # headers the target already links.
    set_source_files_properties("${_nas_store}" PROPERTIES GENERATED TRUE
        INCLUDE_DIRECTORIES "${_NROS_ASSETS_DIR}/../packages/api/nros-c/include")
    target_sources(${_NAS_TARGET} PRIVATE "${_nas_store}")
    if(_nas_deps)
        add_dependencies(${_NAS_NAME}_nros_assets ${_nas_deps})
    endif()
    add_dependencies(${_NAS_TARGET} ${_NAS_NAME}_nros_assets)
endfunction()

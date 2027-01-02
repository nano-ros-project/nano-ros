# NanoRosAssetStage.cmake — stage what one package installs to `share/`
# (RFC-0163 D3, GitHub #8284). Run in script mode, once per package:
#
#   cmake -DNROS_ASSET_STAGE=<stage dir>
#         -DNROS_ASSET_INSTALL_SCRIPT=<package binary dir>/cmake_install.cmake
#         [-DNROS_ASSET_PACKAGE=<name> -DNROS_ASSET_PACKAGE_XML=<path>]
#         -P NanoRosAssetStage.cmake
#
# The files a package ships are what colcon would put in `share/<pkg>`: its own
# `install(FILES|DIRECTORY|PROGRAMS ... DESTINATION share/...)` rules, which
# CMake has already resolved into the package's `cmake_install.cmake` (one
# `file(INSTALL DESTINATION ... FILES ...)` call per rule). This replays that
# script with the install prefix set to the stage and `file()` overridden, so
# that:
#
#   * a `file(INSTALL ...)` whose DESTINATION lies under `<stage>/share/` runs
#     as CMake's own (`_file`);
#   * every other `file()` call is dropped: library and executable installs,
#     their RPATH edits, and anything an `install(CODE)` would write outside
#     the stage. So nothing but `share/` is touched, and no binary target has
#     to exist.
#
# The override lives in this script, never in a user's project, so no user
# `install()` or `file()` is shadowed in their own build.
#
# Then the build-system-only parts of a real ament install are removed, as the
# RFC excludes them: `share/<pkg>/{cmake,environment,hook}/`, `local_setup.*`
# and `package.{bash,sh,zsh,dsv,ps1}`. And `package.xml` is added: ament
# installs it to `share/<pkg>`, and code occasionally reads it.

if(NOT NROS_ASSET_STAGE OR NOT NROS_ASSET_INSTALL_SCRIPT)
    message(FATAL_ERROR
        "NanoRosAssetStage.cmake: NROS_ASSET_STAGE and NROS_ASSET_INSTALL_SCRIPT are required")
endif()
if(NOT EXISTS "${NROS_ASSET_INSTALL_SCRIPT}")
    message(FATAL_ERROR
        "NanoRosAssetStage.cmake: ${NROS_ASSET_INSTALL_SCRIPT} does not exist; the package's "
        "build directory has not been generated")
endif()

set(CMAKE_INSTALL_PREFIX "${NROS_ASSET_STAGE}")
# The replay reports nothing per file: the build prints one size line instead.
set(CMAKE_INSTALL_CONFIG_NAME "")

function(file)
    if(NOT ARGV0 STREQUAL "INSTALL")
        return()
    endif()
    set(_take FALSE)
    set(_dest "")
    foreach(_a IN LISTS ARGV)
        if(_take)
            set(_dest "${_a}")
            set(_take FALSE)
        elseif(_a STREQUAL "DESTINATION")
            set(_take TRUE)
        endif()
    endforeach()
    string(FIND "${_dest}/" "${NROS_ASSET_STAGE}/share/" _at)
    if(_at EQUAL 0)
        list(REMOVE_AT ARGV 0)
        _file(INSTALL MESSAGE_NEVER ${ARGV})
    endif()
endfunction()

include("${NROS_ASSET_INSTALL_SCRIPT}")

if(NROS_ASSET_PACKAGE AND NROS_ASSET_PACKAGE_XML AND EXISTS "${NROS_ASSET_PACKAGE_XML}")
    _file(COPY "${NROS_ASSET_PACKAGE_XML}"
        DESTINATION "${NROS_ASSET_STAGE}/share/${NROS_ASSET_PACKAGE}")
endif()

# The build-system-only parts of an ament install.
_file(GLOB _nros_pkgs LIST_DIRECTORIES true "${NROS_ASSET_STAGE}/share/*")
foreach(_p IN LISTS _nros_pkgs)
    if(NOT IS_DIRECTORY "${_p}")
        continue()
    endif()
    foreach(_d cmake environment hook)
        if(IS_DIRECTORY "${_p}/${_d}")
            _file(REMOVE_RECURSE "${_p}/${_d}")
        endif()
    endforeach()
    _file(GLOB _nros_drop "${_p}/local_setup.*" "${_p}/package.bash" "${_p}/package.sh"
        "${_p}/package.zsh" "${_p}/package.dsv" "${_p}/package.ps1")
    if(_nros_drop)
        _file(REMOVE ${_nros_drop})
    endif()
endforeach()

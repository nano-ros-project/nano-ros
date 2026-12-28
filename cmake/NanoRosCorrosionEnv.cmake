# Which Corrosion target carries environment to cargo — issue 0657.
#
# Its own module because BOTH `NanoRosCargoProfile.cmake` and
# `NanoRosBoardFacts.cmake` need the answer and neither includes the other.

include_guard(GLOBAL)

# nros_corrosion_env_target(<name> <out>) — issue 0657
#
# WHICH target carries env to cargo. Corrosion 0.6 creates TWO for one crate:
#
#   `<crate>`          an INTERFACE target whose properties the cargo build
#                      command reads through a generator expression
#                      (`$<TARGET_PROPERTY:<crate>,CORROSION_ENVIRONMENT_VARIABLES>`);
#   `<crate>-static`   an IMPORTED library naming the produced `.a`.
#
# `corrosion_set_env_vars` is `set_property(TARGET …)` — it succeeds on either,
# and only the first is ever read. Every caller in this repo passed the
# `-static` spelling, so `nros_cargo_profile_env`, `nros_board_facts_env` and
# the riscv64 rustflags all set a property nothing consumes. Measured on a
# configured example: `build.ninja` contains no `CARGO_PROFILE_*`, no
# `NROS_BOARD*` and no `RUSTFLAGS` — the phase-351 W5 board rung reached cargo
# on exactly zero targets under this Corrosion.
#
# Nothing failed loudly because every consumer has a default: the profile falls
# back to Corrosion's build-type mapping, the board rung to the build script's
# defaults (issue 0529's shape), and the float ABI to the toolchain's.
#
# So: normalise here, once. Strip a trailing `-static`/`-shared` when the base
# target exists, and keep the name otherwise.
function(nros_corrosion_env_target _name _out)
    foreach(_suffix "-static" "-shared")
        string(LENGTH "${_suffix}" _n)
        string(LENGTH "${_name}" _len)
        if(_len GREATER _n)
            math(EXPR _start "${_len} - ${_n}")
            string(SUBSTRING "${_name}" ${_start} -1 _tail)
            if(_tail STREQUAL _suffix)
                string(SUBSTRING "${_name}" 0 ${_start} _base)
                if(TARGET "${_base}")
                    set(${_out} "${_base}" PARENT_SCOPE)
                    return()
                endif()
            endif()
        endif()
    endforeach()
    set(${_out} "${_name}" PARENT_SCOPE)
endfunction()

# GitHub #8005 -- cargo joins make's jobserver.
#
# Corrosion runs cargo from a custom target, and Corrosion 0.6.1 does not pass
# `JOB_SERVER_AWARE`. Under a Makefile generator the recipe is then an ordinary
# one, so a pipe-style jobserver (make 4.3, or `--jobserver-style=pipe`) closes
# its descriptors before cargo starts. Cargo prints
#
#     warning: failed to connect to jobserver from environment variable
#     `MAKEFLAGS="s -j16 --jobserver-auth=3,4"`: ... Bad file descriptor
#
# and falls back to its own `-j`, on top of make's: every cargo in a parallel
# make oversubscribes the host.
#
# Make passes the jobserver to a recipe line it treats as recursive: one that
# starts with `+` (all `JOB_SERVER_AWARE` emits) or one that references
# `$(MAKE)`. A `+` cannot be added from outside Corrosion: it sets a
# WORKING_DIRECTORY, so the line is `cd <dir> && <cmd>`, and a `+` launcher lands
# after the `cd`, where the shell runs it as a command. So the launcher names
# `$(MAKE)` instead, in an environment entry cargo never reads:
# `env NROS_PARENT_MAKE=$(MAKE) <cmd>`.
#
# Measured on a Corrosion 0.6.1 import of a one-crate staticlib: under make 4.3
# `-j4`, cargo printed the warning above without this and nothing with it, and
# the archive built either way. Make 4.4's default fifo jobserver needs no
# descriptors and never warned. Ninja has no jobserver to share, so nothing is
# set there; a Ninja build of the same project is unchanged.
#
# The walk is deferred to the end of the top-level configure, so it reaches
# every `_cargo-build_*` target whichever road or user call imported the crate.
# An existing launcher is kept, after the `env` entry.
function(_nros_cargo_jobserver_aware_walk _dir)
    get_property(_targets DIRECTORY "${_dir}" PROPERTY BUILDSYSTEM_TARGETS)
    foreach(_t IN LISTS _targets)
        if(NOT _t MATCHES "^_cargo-build_")
            continue()
        endif()
        get_property(_launch TARGET "${_t}" PROPERTY RULE_LAUNCH_CUSTOM)
        if(NOT DEFINED _launch OR _launch STREQUAL "")
            get_property(_launch DIRECTORY "${_dir}" PROPERTY RULE_LAUNCH_CUSTOM)
        endif()
        if(_launch MATCHES "NROS_PARENT_MAKE=")
            continue()
        endif()
        set_property(TARGET "${_t}" PROPERTY RULE_LAUNCH_CUSTOM
            "env NROS_PARENT_MAKE=$(MAKE) ${_launch}")
    endforeach()
    get_property(_subdirs DIRECTORY "${_dir}" PROPERTY SUBDIRECTORIES)
    foreach(_sub IN LISTS _subdirs)
        _nros_cargo_jobserver_aware_walk("${_sub}")
    endforeach()
endfunction()

function(_nros_cargo_jobserver_aware_all)
    _nros_cargo_jobserver_aware_walk("${CMAKE_SOURCE_DIR}")
endfunction()

if(CMAKE_GENERATOR STREQUAL "Unix Makefiles")
    get_property(_nros_js_scheduled GLOBAL PROPERTY NROS_CARGO_JOBSERVER_SCHEDULED)
    if(NOT _nros_js_scheduled)
        set_property(GLOBAL PROPERTY NROS_CARGO_JOBSERVER_SCHEDULED TRUE)
        cmake_language(DEFER DIRECTORY "${CMAKE_SOURCE_DIR}"
            CALL _nros_cargo_jobserver_aware_all)
    endif()
    unset(_nros_js_scheduled)
endif()

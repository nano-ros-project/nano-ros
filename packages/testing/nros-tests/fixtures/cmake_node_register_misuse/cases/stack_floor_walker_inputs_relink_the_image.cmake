# Case `stack_floor_walker_inputs_relink_the_image` — see ../CMakeLists.txt.
#
# GitHub #8154: the stack-floor check runs after the link, so the image must
# relink when the walker, a module it imports (one imported inside a function
# included) or either table changes, and the walker's import list is read at
# configure, so the walker is a configure input.
set(VERDICT_PROJECT carrier_pkg)
macro(verdict_body)
    find_package(Python3 COMPONENTS Interpreter REQUIRED)
    add_custom_target(carrier_pkg__img)
    _nros_stack_floor_input_edge(carrier_pkg__img)
    get_target_property(_deps carrier_pkg__img LINK_DEPENDS)
    set(_names "")
    foreach(_f IN LISTS _deps)
        get_filename_component(_n "${_f}" NAME)
        list(APPEND _names "${_n}")
    endforeach()
    list(JOIN _names " " _names)
    message(STATUS "VERDICT: link_depends=${_names}")
    get_property(_cfg DIRECTORY "${CMAKE_SOURCE_DIR}" PROPERTY CMAKE_CONFIGURE_DEPENDS)
    set(_walker_cfg no)
    foreach(_f IN LISTS _cfg)
        if(_f MATCHES "/scripts/nros-stack-floor\\.py$")
            set(_walker_cfg yes)
        endif()
    endforeach()
    message(STATUS "VERDICT: walker_is_configure_input=${_walker_cfg}")
endmacro()

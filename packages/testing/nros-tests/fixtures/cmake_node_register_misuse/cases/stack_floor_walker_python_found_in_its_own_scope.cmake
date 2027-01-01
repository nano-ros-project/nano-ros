# Case `stack_floor_walker_python_found_in_its_own_scope` — see ../CMakeLists.txt.
#
# GitHub #8154: nothing at the top level looks for Python, as on the FreeRTOS
# entry road, and the stack-floor helpers run inside a caller's function. The
# interpreter must still be found, by the helpers themselves: FindPython's
# `Python3_EXECUTABLE` is a normal variable of the scope that ran find_package,
# so a helper that read it from a sibling function's find got "" and the
# configure died running nothing.
set(VERDICT_PROJECT carrier_pkg)
function(_case_image_in_a_function)
    add_custom_target(carrier_pkg__img)
    _nros_stack_floor_input_edge(carrier_pkg__img)
    get_target_property(_deps carrier_pkg__img LINK_DEPENDS)
    list(LENGTH _deps _n)
    message(STATUS "VERDICT: link_depends_count=${_n}")
    _nros_stack_floor_python(_py)
    if(_py)
        message(STATUS "VERDICT: python_found=yes")
    else()
        message(STATUS "VERDICT: python_found=no")
    endif()
endfunction()
macro(verdict_body)
    if(DEFINED Python3_EXECUTABLE)
        message(STATUS "VERDICT: top_level_python=set")
    else()
        message(STATUS "VERDICT: top_level_python=unset")
    endif()
    _case_image_in_a_function()
endmacro()

# NanoRosAssetReport.cmake — report an image's staged assets, and refuse a
# bundle over the board's flash budget (RFC-0163 D3, GitHub #8284). Script mode:
#
#   cmake -DNROS_ASSET_STAGE=<stage> -DNROS_ASSET_ENTRY=<entry>
#         -DNROS_ASSET_REPORT=<report.json> [-DNROS_ASSET_FLASH_BUDGET=<bytes>]
#         -P NanoRosAssetReport.cmake
#
# Prints the bundled bytes per package (the resource markers under
# `share/ament_index/` count as `ament_index`) and in total, and writes the
# same numbers to `report.json`. With a budget, a total above it is a build
# error naming the total and the budget; the link is not left to find it.

set(_total 0)
set(_rows "")
set(_json "{}")
string(JSON _json SET "${_json}" entry "\"${NROS_ASSET_ENTRY}\"")
string(JSON _json SET "${_json}" packages "{}")
file(GLOB _pkgs LIST_DIRECTORIES true "${NROS_ASSET_STAGE}/share/*")
list(SORT _pkgs)
foreach(_p IN LISTS _pkgs)
    if(NOT IS_DIRECTORY "${_p}")
        continue()
    endif()
    get_filename_component(_name "${_p}" NAME)
    file(GLOB_RECURSE _files LIST_DIRECTORIES false "${_p}/*")
    set(_bytes 0)
    set(_count 0)
    foreach(_f IN LISTS _files)
        file(SIZE "${_f}" _s)
        math(EXPR _bytes "${_bytes} + ${_s}")
        math(EXPR _count "${_count} + 1")
    endforeach()
    math(EXPR _total "${_total} + ${_bytes}")
    string(APPEND _rows "\n    ${_name}: ${_bytes} B in ${_count} file(s)")
    string(JSON _json SET "${_json}" packages "${_name}"
        "{\"bytes\": ${_bytes}, \"files\": ${_count}}")
endforeach()
string(JSON _json SET "${_json}" total_bytes "${_total}")
if(NROS_ASSET_FLASH_BUDGET)
    string(JSON _json SET "${_json}" flash_budget "${NROS_ASSET_FLASH_BUDGET}")
else()
    string(JSON _json SET "${_json}" flash_budget "null")
endif()
file(WRITE "${NROS_ASSET_REPORT}" "${_json}\n")
message(STATUS "nano-ros: ${NROS_ASSET_ENTRY} bundles ${_total} B of assets:${_rows}")
if(NROS_ASSET_FLASH_BUDGET AND _total GREATER NROS_ASSET_FLASH_BUDGET)
    message(FATAL_ERROR
        "nano-ros: ${NROS_ASSET_ENTRY} bundles ${_total} B of assets, over its board's "
        "stated flash of ${NROS_ASSET_FLASH_BUDGET} B ([board.memory] flash). Narrow what "
        "the image bundles, or remove install(... DESTINATION share/...) rules the image "
        "does not need.${_rows}")
endif()

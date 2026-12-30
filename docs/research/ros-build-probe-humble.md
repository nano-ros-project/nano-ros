# ROS 2 Humble index: build probe of the most depended-on C++ packages

GitHub #8008, step 2 of 3. Probed 2026-12-30. Step 1, the static survey, is
[ros-index-humble-survey.md](ros-index-humble-survey.md); this step takes its
ranking and builds the source.

## What was measured, and what was not

**Measured.** The 50 most depended-on C++ packages in step 1's data, each
built with its **own, unmodified `CMakeLists.txt`** against nano-ros, on two
targets:
- **posix**: the host compiler, through the posix root of
  `examples/templates/ament-workspace-port`.
- **FreeRTOS on mps2-an385**: the pinned arm-none-eabi toolchain, through that
  template's FreeRTOS root and `nros build`.

Each package gets a workspace of its own, the way the template builds a stock
ROS 2 workspace: one CMake run whose `src/` holds the package plus every
released dependency nano-ros does not provide, in dependency order. The first
error of the build is sorted into one blocker category. Every other category
that appears in the same log is listed beside it ("also"), because a first
blocker can hide a deeper one.

**How the 50 were chosen.** Packages are ranked by step 1's reverse-dependency
count, over step 1's two C/C++ categories. A package is skipped and the next
one taken when it is:
- already provided by nano-ros (`rclcpp`, `tf2`, `message_filters`, …);
- driver-shaped (the porting order puts drivers after their own design stage);
- Python (`rclpy`, `xacro`);
- a message package (codegen already generates those);
- or has no C++ source of its own (`*_vendor` wrappers, CMake-only packages).

22 packages were skipped this way; the script writes them to `skipped.tsv`
with the reason.

**Not measured.**
- **Nothing ran.** A probe stops at the build. The FreeRTOS image is not
  booted in QEMU.
- **The first blocker only bounds what follows.** A package stopped at
  configure says nothing about its source. Of the 50, 6 compile on posix and
  one more reaches the compiler there, and 0 build on FreeRTOS. So the
  source-level picture (exceptions, threads, the rclcpp API) rests on few
  packages.
- **"compiles" means the package's own translation units compiled and the
  workspace's program linked.** It does not mean the package works. 2 packages
  build but compile nothing of their own (header-only or CMake helpers); they
  are counted separately.

## The environment, and why

The probe runs the environment the book documents for porting: ROS 2 Humble
installed and sourced. nano-ros reads message definitions from that install
and resolves message packages there. Its witness for a message package also
reads that package's CMake there.

A sourced ROS also puts its prefix on CMake's search path. A `find_package`
that nano-ros does not answer can therefore load the installed upstream
package instead. nano-ros refuses that for ROS client libraries, naming the
package; that refusal is the "ROS client internals" row below. For anything
else, the probe reads every `CMakeCache.txt` of a build for a `<pkg>_DIR`
under the ROS install. A build that used one would be reported as "builds
only with installed ROS", not as compiling. None did.

On FreeRTOS the probe's root states
`NROS_MESSAGE_FILTERS_QUEUE_SIZE=10`. nano-ros's `message_filters` refuses a
board image without it, because the synchronizer queue is a block sized at
build time. Every package reaching `message_filters` would otherwise stop
there, which is a decision for the porting user, not a gap.

## Re-running it

```
python3 scripts/research/ros_build_probe.py fetch  --index-dir <step-1 dir> --dir <work>
python3 scripts/research/ros_build_probe.py probe  --dir <work> --target posix    [--jobs 4]
python3 scripts/research/ros_build_probe.py probe  --dir <work> --target freertos [--jobs 4]
python3 scripts/research/ros_build_probe.py report --dir <work>
```

- **`fetch`** needs step 1's fetch directory. It downloads each chosen
  package and its unported dependencies from the release repository, at tag
  `release/humble/<package>/<version>`. Keep `<work>` outside the checkout:
  nothing downloaded is committed.
- **`probe`** builds one package at a time at `nice 19`, `-j4` by default,
  and deletes each build directory when it is done. It resumes where it
  stopped. `--only <pkg>` re-probes one package.
- **`reclassify`** re-reads the kept logs without rebuilding, for a change to
  the categories.
- **`report`** prints the tables below.

One sweep of both targets took about 14 minutes on one workstation.

## Results

- `distribution.yaml` sha256 `459ded7a7e6984e8...` (step 1's)
- packages probed: 50 per target; skipped while choosing them: 22
- dependency packages fetched into the workspaces: all present, 0 failures

### Counts by first blocker

| first blocker | posix | FreeRTOS |
|---|---:|---:|
| compiles | 6 | 0 |
| builds, no TU of its own | 2 | 2 |
| workspace build model | 12 | 12 |
| ROS client internals (`rcpputils`, `rcl_action`) | 21 | 2 |
| ament CMake surface | 5 | 4 |
| nano-ros port gap | 3 | 3 |
| missing dependency (system library) | 1 | 17 |
| Boost | 0 | 7 |
| exceptions/RTTI | 0 | 1 |
| hosted C++ in a freestanding directory | 0 | 1 |
| other | 0 | 1 |
| missing rclcpp API | 0 | 0 |
| **probed** | **50** | **50** |

### By root cause: what one fix would unblock

The 50 packages stop at a few causes, most of them shared through a
dependency. Counts are first blockers, so fixing one cause moves its packages
on to their next blocker. It does not make them build.

| cause | where it is fixed | posix | FreeRTOS |
|---|---|---:|---:|
| `rcpputils` not provided (14 reach it through `class_loader`, 3 through `backward_ros`, 3 name it themselves) | a decision: `rcpputils` is not ported today | 20 | 2 |
| `rcl_action` (an rcl internal) via `rclpy` | — (`rclpy` is Python) | 1 | — |
| `console_bridge`, a system library, via `class_loader` | board library, or `class_loader` | — | 16 |
| Boost not on the board toolchain | board library, or the package | — | 7 |
| a plain-CMake sibling (`mrpt_common`) is not findable: it exports its config only at install | nano-ros workspace build | 6 | 6 |
| `find_package(mrt_cmake_modules)` loads the installed ROS copy instead of the workspace sibling, and nano-ros refuses it | nano-ros workspace build | 1 | 1 |
| a message package's CMake finds a CMake-only sibling (`nav2_msgs` → `nav2_common`) in nano-ros's message pre-pass, before any package is added | nano-ros workspace build | 3 | 3 |
| `ecl_build` names its modules by `${CMAKE_SOURCE_DIR}`, which in one CMake run is the workspace root, not the package | the package (a documented limit of the one-run workspace) | 2 | 2 |
| `ament_generate_version_header` needs `ament_package_xml` (`tf2_ros`) | nano-ros ament surface | 3 | 2 |
| `ament_package(CONFIG_EXTRAS x.cmake.in)` is included raw, not configured | nano-ros ament surface | 2 | 2 |
| `ament_index_cpp/get_package_share_directory.hpp`: nano-ros's `ament_index_cpp` find module succeeds but ships no headers | nano-ros port | 2 | 2 |
| `tf2/buffer_core.h`: `tf2::BufferCore` is not in nano-ros's tf2 port (the tf2_ros `Buffer` design covers it) | nano-ros port | 1 | 1 |
| `fmt::fmt` target not found (`autoware_utils_debug`) | system library | 1 | 1 |
| `pybind11` refuses a 32-bit compiler (`gazebo_ros` via `rclpy`) | — (Python) | — | 1 |
| libstdc++'s hosted headers under `-ffreestanding` (`backward_ros`) | nano-ros FreeRTOS build | — | 1 |
| `throw` under `-fno-exceptions`, after the package's own `-Werror` on a 32-bit `Eigen::Index` (`grid_map_core`) | the package | — | 1 |

### Per package

| # | package | reverse deps | posix | FreeRTOS (mps2-an385) |
|---:|---|---:|---|---|
| 1 | `pluginlib` | 243 | ROS client internals: `rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 2 | `tf2_ros` | 222 | ament CMake surface: `ament_package_xml` | ament CMake surface: `ament_package_xml` |
| 3 | `cv_bridge` | 83 | ROS client internals: `rcpputils` | Boost: `Could NOT find Boost` |
| 4 | `image_transport` | 65 | ROS client internals: `rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 5 | `hardware_interface` | 53 | ROS client internals: `rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 6 | `rviz_common` | 39 | ROS client internals: `rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 7 | `pcl_conversions` | 38 | **compiles** (1 TUs) | Boost: `Could NOT find Boost` |
| 8 | `nav2_util` | 36 | workspace build model: `in dependency nav2_msgs: nav2_common` | workspace build model: `in dependency nav2_msgs: nav2_common` |
| 9 | `urdf` | 35 | ROS client internals: `rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 10 | `backward_ros` | 33 | **compiles** (2 TUs) | hosted C++ in a freestanding directory: `This header is not available in freestanding mode` (also: other) |
| 11 | `easynav_common` | 33 | ament CMake surface: `in dependency tf2_ros: ament_package_xml` | ament CMake surface: `in dependency tf2_ros: ament_package_xml` |
| 12 | `ecl_build` | 31 | builds, no TU of its own | builds, no TU of its own |
| 13 | `moveit_core` | 31 | ROS client internals: `in dependency backward_ros: rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 14 | `mrpt_maps` | 31 | workspace build model: `in dependency mrpt_core: sibling mrpt_common not findable` | workspace build model: `in dependency mrpt_core: sibling mrpt_common not findable` |
| 15 | `realtime_tools` | 31 | ROS client internals: `rcpputils` | ROS client internals: `rcpputils` |
| 16 | `easynav_core` | 29 | ROS client internals: `rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 17 | `autoware_utils_geometry` | 28 | **compiles** (10 TUs) | Boost: `boost/geometry/core/cs.hpp` |
| 18 | `rosbag2_cpp` | 28 | ROS client internals: `rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 19 | `as2_core` | 26 | ROS client internals: `rcpputils` | Boost: `in dependency cv_bridge: Could NOT find Boost` |
| 20 | `rviz_rendering` | 26 | ament CMake surface: `in dependency rviz_ogre_vendor: rviz_ogre_vendor-extras.cmake.in` | ament CMake surface: `in dependency rviz_ogre_vendor: rviz_ogre_vendor-extras.cmake.in` |
| 21 | `nebula_core_common` | 24 | **compiles** (1 TUs) | Boost: `Could NOT find Boost` |
| 22 | `ecl_config` | 22 | workspace build model: `${CMAKE_SOURCE_DIR}/cmake/ecl_platform_detection.cmake` | workspace build model: `${CMAKE_SOURCE_DIR}/cmake/ecl_platform_detection.cmake` |
| 23 | `nav2_costmap_2d` | 22 | workspace build model: `in dependency nav2_msgs: nav2_common` | workspace build model: `in dependency nav2_msgs: nav2_common` |
| 24 | `rosbag2_storage` | 21 | ROS client internals: `rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 25 | `mola_kernel` | 20 | workspace build model: `in dependency mrpt_core: sibling mrpt_common not findable` | workspace build model: `in dependency mrpt_core: sibling mrpt_common not findable` |
| 26 | `mrpt_obs` | 20 | workspace build model: `in dependency mrpt_core: sibling mrpt_common not findable` | workspace build model: `in dependency mrpt_core: sibling mrpt_common not findable` |
| 27 | `mrpt_libros_bridge` | 19 | ROS client internals: `rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 28 | `camera_info_manager` | 18 | ROS client internals: `rcpputils` | ROS client internals: `rcpputils` |
| 29 | `mrpt_poses` | 18 | workspace build model: `in dependency mrpt_core: sibling mrpt_common not findable` | workspace build model: `in dependency mrpt_core: sibling mrpt_common not findable` |
| 30 | `nav2_core` | 18 | workspace build model: `in dependency nav2_msgs: nav2_common` | workspace build model: `in dependency nav2_msgs: nav2_common` |
| 31 | `rviz_default_plugins` | 18 | ROS client internals: `rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 32 | `easynav_sensors` | 17 | ROS client internals: `rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 33 | `class_loader` | 16 | ROS client internals: `rcpputils` | missing dependency: `console_bridge` |
| 34 | `autoware_motion_utils` | 15 | nano-ros port gap: `in dependency autoware_utils_system: ament_index_cpp/get_package_share_directory.hpp` (also: sequence field is not std::vector, missing rclcpp API, other, unbounded message) | nano-ros port gap: `in dependency autoware_utils_system: ament_index_cpp/get_package_share_directory.hpp` (also: missing dependency) |
| 35 | `moveit_ros_planning` | 15 | ROS client internals: `in dependency backward_ros: rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 36 | `autoware_lanelet2_extension` | 14 | workspace build model: `sibling mrt_cmake_modules not findable` | workspace build model: `sibling mrt_cmake_modules not findable` |
| 37 | `autoware_utils_debug` | 14 | missing dependency: `fmt::fmt` | missing dependency: `fmt::fmt` |
| 38 | `ecl_errors` | 14 | workspace build model: `in dependency ecl_config: ${CMAKE_SOURCE_DIR}/cmake/ecl_platform_detection.cmake` | workspace build model: `in dependency ecl_config: ${CMAKE_SOURCE_DIR}/cmake/ecl_platform_detection.cmake` |
| 39 | `gazebo_ros` | 14 | ROS client internals: `rcl_action` | other: `in dependency pybind11_vendor: Python config failure: Python is 64-bit, chosen compiler is 32-bit Call Stack (most recent call first): /usr/lib/cmake/pybind11/pybind11Tools.cmake:50 (find_pac` |
| 40 | `moveit_ros_planning_interface` | 14 | ROS client internals: `in dependency backward_ros: rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 41 | `pcl_ros` | 14 | ament CMake surface: `in dependency tf2_ros: ament_package_xml` | Boost: `in dependency pcl_conversions: Could NOT find Boost` |
| 42 | `autoware_utils_rclcpp` | 13 | builds, no TU of its own | builds, no TU of its own |
| 43 | `autoware_utils_system` | 13 | nano-ros port gap: `ament_index_cpp/get_package_share_directory.hpp` | nano-ros port gap: `ament_index_cpp/get_package_share_directory.hpp` (also: missing dependency) |
| 44 | `mrpt_math` | 12 | workspace build model: `in dependency mrpt_core: sibling mrpt_common not findable` | workspace build model: `in dependency mrpt_core: sibling mrpt_common not findable` |
| 45 | `mrpt_viz` | 12 | workspace build model: `in dependency mrpt_core: sibling mrpt_common not findable` | workspace build model: `in dependency mrpt_core: sibling mrpt_common not findable` |
| 46 | `phidgets_api` | 12 | ament CMake surface: `in dependency libphidget22: libphidget22-extras.cmake.in` | ament CMake surface: `in dependency libphidget22: libphidget22-extras.cmake.in` |
| 47 | `rviz2` | 12 | ROS client internals: `rcpputils` | missing dependency: `in dependency class_loader: console_bridge` |
| 48 | `autoware_vehicle_info_utils` | 11 | **compiles** (2 TUs) | Boost: `in dependency autoware_utils_geometry: boost/geometry/core/cs.hpp` |
| 49 | `grid_map_core` | 11 | **compiles** (14 TUs) | exceptions/RTTI: `exception handling disabled` (also: warning as error (-Werror)) |
| 50 | `laser_geometry` | 11 | nano-ros port gap: `tf2/buffer_core.h` | nano-ros port gap: `tf2/buffer_core.h` |

## Reading the numbers

- **The rclcpp API is never the first blocker.** Every package stops in the
  build surface before its source reaches an rclcpp call. Only one package,
  `autoware_motion_utils`, got far enough on posix to show rclcpp-surface
  errors at all. Those are listed at the end.
- **On posix, `rcpputils` alone stops 20 of the 50.** 14 of them reach it
  only through `class_loader`, which `pluginlib` and everything built on it
  needs. Step 1 already counted pluginlib as the largest ROS blocker by
  `package.xml`; this is the same wall, measured. Whether `rcpputils` stays
  unported is a decision, not a fix this probe can make.
- **On FreeRTOS the same packages stop one step earlier.** `class_loader` needs
  `console_bridge`, a host system library the board toolchain does not have
  (16 packages). Boost stops 7 more. Both are board-library questions.
- **The one-run workspace build is the largest cause after those: 12 of 50
  on both targets.** 10 are gaps in nano-ros's workspace machinery
  (`NanoRosAmentSurface`, `nros_workspace_interfaces`):
  - a plain-CMake sibling package is not findable (6, all through
    `mrpt_core` → `mrpt_common`);
  - a message package finds a sibling in the message pre-pass, before any
    package is added (3, `nav2_msgs` → `nav2_common`);
  - an installed copy wins over the workspace sibling (1,
    `mrt_cmake_modules`).

  The other 2 are `ecl_build` naming `${CMAKE_SOURCE_DIR}`, which the
  workspace's own documentation already lists as a limit.
- **nano-ros's ament surface and ports add 8 more on posix**:
  `ament_generate_version_header` (3), configured `CONFIG_EXTRAS` files (2),
  `ament_index_cpp` headers (2) and `tf2::BufferCore` (1).
- **6 packages compile on posix; none builds for the board.** Of the 6, 4
  stop on FreeRTOS at Boost, one at `-ffreestanding` and one at exceptions:
  - `grid_map_core` throws, so it needs exceptions or a port;
  - `backward_ros` is a plain C++ library (it does not find `rclcpp`), so
    its directory keeps the board's `-ffreestanding`, and libstdc++ refuses
    `<string>` there. nano-ros makes a directory hosted only when it finds
    `rclcpp` or calls `nano_ros_hosted_cxx()`, so this hits every C++
    library package that does neither.

## rclcpp-surface findings (for the rclcpp parity umbrella)

From `autoware_motion_utils` on posix, the one package whose source reached
these errors. None was a first blocker:
- **`rclcpp::Duration` is not declared.** The file includes only
  `rclcpp/logging.hpp` and message headers, and upstream's headers reach
  `rclcpp::Duration` from there transitively. nano-ros has the class
  (`rclcpp/duration.hpp`) but not that include chain. This is a missing
  include, not a missing type.
- **A sequence field is an `rclcpp::FixedSequence<T, 64>`, not a
  `std::vector`.** Upstream code pushes a message's sequence into a
  `std::vector<std::vector<T>>`, assigns a `std::vector` to one, and passes
  one to a constructor taking `std::vector<Point>`. The bounded field is
  deliberate, so these are interop points (a conversion to and from
  `std::vector`), not a type change.
- **Two message types state no size bound** (`nav_msgs/Odometry`,
  `autoware_planning_msgs/Trajectory`), so a subscription to them is refused
  at compile time until a bound or a `cap` is given. This is nano-ros's
  sizing rule working as designed; it is listed because every port that
  subscribes to them will meet it.

## Method notes

- **A cached witness answer outlives the environment that produced it.** An
  early run of this probe took ROS off `PATH`. nano-ros's message-package
  witness then failed on `ament_auto_find_build_dependencies` and cached that
  failure under `~/.cache/nros/interface-record/`. A later run with ROS
  sourced still read the cached failure. The cache key includes the CMake
  version and the ament install's content, but not `PATH`. The probe's
  numbers come from a run after those 13 records were deleted.
- **Per-target logs, a `results-<target>.tsv` per target and the kept
  `selection.tsv` / `skipped.tsv` are in `<work>`.** That is the place to look
  when one row needs checking; the log ends with `probe: exit`, the object
  count and any package taken from the installed ROS.

## Next

- **Step 3 (needs its own go-ahead):** a refreshed tracker, generated
  per-package status kept current by an on-demand job.
- **Candidate fixes this probe names**, none started:
  - the three workspace-build gaps;
  - `ament_generate_version_header`, configured `CONFIG_EXTRAS`;
  - `ament_index_cpp` headers;
  - hosted C++ for a library package that does not find `rclcpp`.

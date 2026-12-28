# ROS 2 Humble index: what could port to nano-ros (static survey)

GitHub #8008, step 1 of 3. Surveyed 2026-12-28.

This is the first count of the whole ROS 2 Humble index against nano-ros.
Earlier port work (tf2, angles, tl_expected, Eigen, OSQP, magic_enum,
message_filters, diagnostic_updater) was chosen from Autoware's needs; see
[autoware-port-survey.md](autoware-port-survey.md). This survey covers every
released package in the index instead.

## What was measured, and what was not

**Measured.** Every package Humble's `distribution.yaml` releases, read from
its own `package.xml` at its release tag. Each package gets one **category**
and a set of **static blockers**:
- A static blocker is a declared dependency that cannot be on an RTOS image as
  nano-ros builds one: Qt, Gazebo, PCL, OpenCV, Boost, pluginlib, rosbag2,
  Python, ROS 1, rcl/rmw internals, or another system library.
- Blockers are **inherited** through released dependencies, with the
  dependency named. Building a package needs its dependencies built first.

**Not measured.** Nothing was built and no source was read, so:
- **"No static blocker" is not "builds".** It means `package.xml` names
  nothing on the list. Source-level obstacles stay invisible here: a
  filesystem, threads, exceptions/RTTI, allocation after setup, `std::`
  facilities missing from a freestanding toolchain. Finding those is step 2,
  a build probe, which needs its own go-ahead.
- A `package.xml` that under-declares its dependencies makes its package look
  better than it is.

**Rules that shape the numbers.** They are all in the script, so a different
reading is a one-line change and a re-run:
- **Messages are generated.** An interface package is clear unless it also
  builds code: nano-ros codegen generates the types from the `.msg` files.
  Nothing is inherited through an interface package.
- **Host tooling is neutral.** `ament_*`, `rosidl_*` and `launch*` run on the
  build host, never on the image. Nothing is inherited through them.
- **Client internals block only their direct users.** nano-ros replaces the
  stack beneath rclcpp, so a package that names `rcl`, `rmw`, `rcutils` or
  `rcpputils` itself needs adapting. A package that only reaches one through
  a dependency does not inherit that.
- **Compiled code counts, scripts don't.** A compiled package's direct
  blockers come from its build dependencies. An exec-only Python dependency is
  a script, not code the image carries.
- **Ported packages are clear.** A package nano-ros already provides under
  its upstream name counts as clear, and nothing is inherited through it. The
  list is `PROVIDED` in the script, each entry naming the tree that provides
  it.
- **"Driver-shaped" is a flag, not a category.** It is set by a name suffix
  (`_driver`, `_hardware`, `_camera`, `_lidar`, `_sdk`) or by a hardware
  dependency (`libusb`, `udev`, `pcap`, `serial`, `ros2_control`, `asio`, …).
  Per the porting order, drivers wait for their own design stage, so they are
  counted but not proposed.
- **"metapackage / data / tooling" is clear by construction.** It covers
  packages with nothing to compile: metapackages, URDF/description, bringup
  and launch.

## Re-running it

```
python3 scripts/research/ros_index_survey.py fetch  --distro humble --dir <scratch>
python3 scripts/research/ros_index_survey.py report --distro humble --dir <scratch> --tsv <scratch>/survey.tsv
```

- **`fetch`** downloads about 2,400 small files into `<scratch>` and resumes
  where it stopped. Keep `<scratch>` outside the checkout: the downloads are
  never committed.
- **`report`** is offline. It prints the tables below. `--tsv` also writes one
  row per package, with every reason and the dependency it came through. That
  is the place to look when one package's verdict needs checking.

## Results

- `distribution.yaml` sha256 `459ded7a7e6984e8...`
- repositories in `distribution.yaml`: 909; with a release: 832
- released packages: 2438; `package.xml` read: 2425; not fetched or unparsable: 13
- provided by nano-ros under the upstream name: 13 of the 13 listed

## By category

| category | packages | no static blocker | blocked | of them drivers |
|---|---:|---:|---:|---:|
| C++ on rclcpp (node or library) | 805 | 158 | 647 | 113 |
| C/C++ library without rclcpp | 491 | 70 | 421 | 37 |
| metapackage / data / tooling | 373 | 373 | 0 | 11 |
| messages / services / actions | 301 | 298 | 3 | 0 |
| Python package | 287 | 0 | 287 | 4 |
| ROS build tooling / client internals | 99 | 68 | 31 | 0 |
| ROS 1 package (catkin) | 69 | 1 | 68 | 6 |
| **all** | **2425** | **968** | **1457** | **171** |

## Blocked packages by reason

A package can carry several reasons. *Direct* means its own `package.xml` names the dependency; *inherited* means it comes through another released package.

| reason | packages | direct | inherited only |
|---|---:|---:|---:|
| ROS 1 (catkin/roscpp) | 271 | 68 | 203 |
| GUI / rendering (Qt, wx, OpenGL, OGRE) | 229 | 118 | 111 |
| simulator (Gazebo / Ignition) | 81 | 45 | 36 |
| PCL | 84 | 55 | 29 |
| OpenCV | 190 | 122 | 68 |
| Boost | 512 | 123 | 389 |
| dynamic plugin loading (pluginlib / class_loader) | 521 | 254 | 267 |
| rosbag2 / storage | 107 | 44 | 63 |
| Python runtime | 663 | 352 | 311 |
| ROS client internals (rcl / rmw / rcutils / rcpputils) | 741 | 131 | 610 |
| other system library | 1077 | 396 | 681 |

Packages blocked by exactly one reason (what removing that reason alone would unblock):

| sole reason | packages |
|---|---:|
| Python runtime | 213 |
| other system library | 196 |
| ROS client internals (rcl / rmw / rcutils / rcpputils) | 48 |
| Boost | 31 |
| ROS 1 (catkin/roscpp) | 26 |
| PCL | 8 |
| OpenCV | 7 |
| simulator (Gazebo / Ignition) | 6 |
| GUI / rendering (Qt, wx, OpenGL, OGRE) | 5 |
| rosbag2 / storage | 1 |

## C/C++ packages with no static blocker, most depended-on first

The first 40. Reverse dependencies count build dependencies from other released packages.

| package | category | reverse deps | driver-shaped |
|---|---|---:|---|
| `tf2_ros` | C++ on rclcpp (node or library) | 222 |  |
| `ecl_build` | C/C++ library without rclcpp | 31 |  |
| `as2_msgs` | C++ on rclcpp (node or library) | 26 |  |
| `ecl_config` | C/C++ library without rclcpp | 22 |  |
| `autoware_utils_debug` | C++ on rclcpp (node or library) | 14 |  |
| `ecl_errors` | C/C++ library without rclcpp | 14 |  |
| `autoware_utils_rclcpp` | C++ on rclcpp (node or library) | 13 |  |
| `autoware_utils_system` | C++ on rclcpp (node or library) | 13 |  |
| `grid_map_core` | C/C++ library without rclcpp | 11 |  |
| `laser_geometry` | C++ on rclcpp (node or library) | 11 |  |
| `tf2_sensor_msgs` | C/C++ library without rclcpp | 11 |  |
| `autoware_utils_visualization` | C++ on rclcpp (node or library) | 10 |  |
| `ecl_exceptions` | C/C++ library without rclcpp | 10 |  |
| `ecl_type_traits` | C/C++ library without rclcpp | 9 |  |
| `swri_math_util` | C++ on rclcpp (node or library) | 9 |  |
| `grid_map_msgs` | C++ on rclcpp (node or library) | 8 |  |
| `dataspeed_dbw_common` | C++ on rclcpp (node or library) | 7 | yes |
| `ecl_mpl` | C/C++ library without rclcpp | 7 |  |
| `navmap_core` | C/C++ library without rclcpp | 7 |  |
| `plansys2_core` | C++ on rclcpp (node or library) | 7 |  |
| `plansys2_pddl_parser` | C/C++ library without rclcpp | 7 |  |
| `autoware_utils_diagnostics` | C++ on rclcpp (node or library) | 6 |  |
| `ecl_converters` | C/C++ library without rclcpp | 6 |  |
| `ecl_formatters` | C/C++ library without rclcpp | 6 |  |
| `autoware_qos_utils` | C++ on rclcpp (node or library) | 5 |  |
| `depthai_ros_msgs` | C++ on rclcpp (node or library) | 5 |  |
| `ecl_threads` | C/C++ library without rclcpp | 5 |  |
| `eigen_stl_containers` | C/C++ library without rclcpp | 5 |  |
| `plansys2_domain_expert` | C++ on rclcpp (node or library) | 5 |  |
| `plansys2_problem_expert` | C++ on rclcpp (node or library) | 5 |  |
| `dataspeed_can_msg_filters` | C++ on rclcpp (node or library) | 4 |  |
| `depthai_ros_msgs_v3` | C++ on rclcpp (node or library) | 4 |  |
| `ecl_concepts` | C/C++ library without rclcpp | 4 |  |
| `ecl_time` | C/C++ library without rclcpp | 4 |  |
| `mocap4r2_control` | C++ on rclcpp (node or library) | 4 |  |
| `off_highway_can` | C++ on rclcpp (node or library) | 4 |  |
| `ros2_medkit_fault_reporter` | C++ on rclcpp (node or library) | 4 |  |
| `ecl_containers` | C/C++ library without rclcpp | 3 |  |
| `ecl_devices` | C/C++ library without rclcpp | 3 |  |
| `ecl_math` | C/C++ library without rclcpp | 3 |  |

## Reading the numbers

- **About 40 % has no static blocker (968 of 2,425).** Most of that is
  interface packages (298, which codegen already handles) and packages with
  nothing to compile (373). The real porting pool is smaller: 158 rclcpp
  packages and 70 C/C++ libraries.
- **`tf2_ros` heads the clear list, with 222 reverse dependencies.** Its port
  is already designed (RFC-0158), so the most depended-on clear package is
  already the next port.
- **The `ecl_*` family is the next cluster** (`ecl_build`, `ecl_config`,
  `ecl_errors`, …). These are small, portable C++ libraries that many Kobuki
  and Yujin packages build on. **`laser_geometry`** and **`tf2_sensor_msgs`**
  (11 each) are sensor-processing utilities with no blocker.
- **pluginlib is the largest single *ROS* blocker** (521 packages, 254 of them
  direct). It covers all of ros2_control, image_transport, nav2 and the rviz
  plugins. Static registration in place of `dlopen` would be a design
  question of its own, not a port.
- **The sole-reason table shows what one decision would unblock:**
  - "Python runtime": 213 packages are blocked by Python alone. Most are
    Python nodes, which nano-ros does not run on an image.
  - "other system library": 196. These are each one library to vendor
    (`yaml-cpp`, `pybind11`, `asio`, `geographiclib`, …) and are worth
    ranking one by one in step 2.
  - Client internals alone: 48. Most use `rcutils` logging/macros or
    `rcpputils`.

## Next

- **Step 2 (needs a go-ahead): build probe.** For the top clear C/C++ packages
  above, try a nano-ros build on posix and one RTOS, and record the first
  source-level blocker. Also rank the "other system library" keys by how many
  packages each alone unblocks.
- **Step 3 (needs a go-ahead): a refreshed tracker.** A generated per-package
  status file updated by an on-demand job, so these counts do not go stale.

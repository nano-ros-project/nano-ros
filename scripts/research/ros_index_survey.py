#!/usr/bin/env python3
"""Static survey of one ROS 2 distribution's released packages against nano-ros.

GitHub #8008. Reads the distribution's `distribution.yaml` and each released
package's `package.xml`, and sorts every package into one category plus the
blockers its declared dependencies imply. Nothing is built: the answer is what
`package.xml` states, read the same way for every package, so it can be re-run
as the index moves.

    # 1. fetch (network; writes only under DIR)
    scripts/research/ros_index_survey.py fetch --distro humble --dir DIR
    # 2. classify (offline) and print the markdown tables
    scripts/research/ros_index_survey.py report --distro humble --dir DIR [--tsv OUT]

`fetch` downloads `distribution.yaml` from ros/rosdistro and each package's
`package.xml` from its release repository at tag
`release/<distro>/<package>/<version>`. A release repository that is not on
GitHub is listed in `fetch-failures.tsv` and not fetched. Downloads stay in DIR;
nothing here belongs in the repository.

A blocker is inherited: a package that depends on another released package
carries that package's blockers too, named with the dependency they came
through, because building it would need the dependency built first.
"""

from __future__ import annotations

import argparse
import collections
import concurrent.futures as cf
import hashlib
import pathlib
import re
import sys
import urllib.request
import xml.etree.ElementTree as ET

try:
    import yaml
except ImportError:  # pragma: no cover - reported to the user
    sys.exit("ros_index_survey: needs PyYAML (python3-yaml)")

ROSDISTRO_RAW = "https://raw.githubusercontent.com/ros/rosdistro/master/{distro}/distribution.yaml"
USER_AGENT = "rosdistro-survey"

# What nano-ros provides under the upstream package name, and where. Kept by
# hand: each line names the tree that provides it, so a reader can check it.
PROVIDED = {
    "rclcpp": "packages/api/nros-cpp (rclcpp surface)",
    "rclcpp_action": "packages/api/nros-cpp (rclcpp surface)",
    "rclcpp_components": "packages/api/nros-cpp (rclcpp surface)",
    "rclcpp_lifecycle": "packages/api/nros-cpp (rclcpp surface)",
    "tf2": "packages/api/nros-tf2",
    "tf2_geometry_msgs": "packages/api/nros-tf2-geometry-msgs",
    "tf2_eigen": "packages/api/nros-tf2-eigen",
    "angles": "packages/api/nros-angles",
    "tl_expected": "packages/api/nros-tl-expected",
    "diagnostic_updater": "packages/api/nros-diagnostic-updater",
    "message_filters": "packages/api/nros-cpp/message-filters-board",
    "osqp_vendor": "packages/api/nros-osqp",
    "generate_parameter_library": "nros CLI codegen backend",
}
# System keys nano-ros supplies itself, so they block nothing.
PROVIDED_KEYS = {"eigen", "magic_enum"}

# Build tooling and header-only or tiny system keys that every RTOS toolchain
# can meet; never a blocker.
NEUTRAL_KEYS = {
    "cmake", "pkg-config", "git", "doxygen", "python3", "python3-dev",
    "python3-setuptools", "python3-pip", "python3-catkin-pkg-modules",
    "python3-importlib-metadata", "ament_cmake", "ament_cmake_auto",
    "ament_cmake_ros", "ament_cmake_python", "ament_python",
    "rosidl_default_generators", "rosidl_default_runtime", "nlohmann-json-dev",
    "fmt", "cli11", "tl_expected",
}

# Host-side build and launch tooling. It never runs on the image, so it blocks
# nothing and nothing is inherited through it.
TOOLING = re.compile(r"^(ament_.*|rosidl_.*|launch|launch_.*|ros2launch|python_cmake_module|rpyutils|"
                     r"ros_environment|rosidl_default_runtime|rosidl_default_generators)$")
# The ROS client library's own internals. nano-ros replaces the stack beneath
# rclcpp rather than providing these, so a package that names one directly
# needs adapting; a package that only reaches one through a dependency does
# not inherit it.
CLIENT_INTERNALS = "ROS client internals (rcl / rmw / rcutils / rcpputils)"
CLIENT_INTERNAL = re.compile(r"^(rcl|rcl_.*|rmw|rmw_.*|rcutils|rcpputils|tracetools.*|libstatistics_collector)$")

# Statically detectable blockers: a dependency (system key or released
# package) mapped to the reason it cannot build on an RTOS image as nano-ros
# builds one. Order is the order reasons are reported in.
BLOCKER_RULES: list[tuple[str, re.Pattern[str]]] = [
    ("ROS 1 (catkin/roscpp)", re.compile(r"^(catkin|roscpp|rospy|message_generation|message_runtime)$")),
    ("GUI / rendering (Qt, wx, OpenGL, OGRE)", re.compile(
        r"^(qtbase5-dev|qt-base-dev|libqt.*|python3-pyqt5|python_qt_binding|wx.*|libglfw3-dev|opengl|glut|libxrandr|libxxf86vm|"
        r"rviz_ogre_vendor|rviz_common|rviz_rendering|rqt_gui|rqt_gui_cpp|qt_gui|qt_gui_cpp|libgl.*|freeglut.*|libx11-dev)$")),
    ("simulator (Gazebo / Ignition)", re.compile(r"^(gazebo.*|ignition-.*|gz-.*|gz_.*|ros_gz.*|ros_ign.*)$")),
    ("PCL", re.compile(r"^(libpcl.*|pcl_conversions|pcl_ros)$")),
    ("OpenCV", re.compile(r"^(libopencv-dev|opencv.*|python3-opencv|cv_bridge)$")),
    ("Boost", re.compile(r"^(boost|libboost.*)$")),
    ("dynamic plugin loading (pluginlib / class_loader)", re.compile(r"^(pluginlib|class_loader)$")),
    ("rosbag2 / storage", re.compile(r"^(rosbag2.*|libsqlite3-dev|sqlite3)$")),
    ("Python runtime", re.compile(r"^(rclpy|python3-.*)$")),
]
# Anything else outside the index that is not neutral: a system library a
# board would have to provide.
OTHER_SYSTEM = "other system library"

INTERFACE_GROUP = "rosidl_interface_packages"
DEP_TAGS = ("depend", "build_depend", "build_export_depend", "exec_depend", "buildtool_depend")
DRIVER_KEYS = re.compile(r"^(libusb.*|libudev-dev|libpcap.*|serial|serial_driver|io_context|hardware_interface|"
                         r"controller_interface|ros2_control|libserial-dev|socketcan.*|ros2_socketcan|libftdi.*|asio)$")
DRIVER_NAME = re.compile(r"(_driver|_drivers|_hardware|_interface_hw|_camera|_lidar|_sdk)$")


def fetch(distro: str, out: pathlib.Path) -> None:
    out.mkdir(parents=True, exist_ok=True)
    dist = out / "distribution.yaml"
    if not dist.exists():
        dist.write_bytes(_get(ROSDISTRO_RAW.format(distro=distro)))
    xml_dir = out / "package_xml"
    xml_dir.mkdir(exist_ok=True)
    jobs = []
    for repo, pkg, rel in _released(dist):
        m = re.match(r"https://github\.com/([^/]+)/([^/]+?)(\.git)?$", rel["url"])
        raw = (f"https://raw.githubusercontent.com/{m.group(1)}/{m.group(2)}/"
               f"release/{distro}/{pkg}/{rel['version']}/package.xml") if m else None
        jobs.append((repo, pkg, rel["url"], raw))

    def one(job):
        repo, pkg, url, raw = job
        dst = xml_dir / f"{pkg}.xml"
        if dst.exists():
            return None
        if raw is None:
            return (pkg, repo, "release repository not on GitHub", url)
        try:
            dst.write_bytes(_get(raw))
        except Exception as e:  # noqa: BLE001 - every failure is reported
            return (pkg, repo, str(e), raw)
        return None

    with cf.ThreadPoolExecutor(16) as ex:
        fails = [r for r in ex.map(one, jobs) if r]
    (out / "fetch-failures.tsv").write_text("".join("\t".join(r) + "\n" for r in fails))
    print(f"released packages {len(jobs)}, package.xml present "
          f"{len(list(xml_dir.glob('*.xml')))}, not fetched {len(fails)}")


def _get(url: str) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(req, timeout=30) as r:
        return r.read()


def _released(dist: pathlib.Path):
    d = yaml.safe_load(dist.read_text())
    for repo, v in d["repositories"].items():
        rel = v.get("release")
        if rel and rel.get("version"):
            for pkg in rel.get("packages", [repo]):
                yield repo, pkg, rel


class Pkg:
    def __init__(self, name: str, root: ET.Element):
        self.name = name
        bt = root.find("export/build_type")
        self.build_type = bt.text.strip() if bt is not None and bt.text else "ament_cmake"
        self.deps = {d.text.strip() for t in DEP_TAGS for d in root.findall(t) if d.text}
        self.build_deps = {d.text.strip() for t in ("depend", "build_depend", "build_export_depend")
                           for d in root.findall(t) if d.text}
        self.groups = {g.text.strip() for g in root.findall("member_of_group") if g.text}
        self.category = ""
        self.blockers: dict[str, str] = {}  # reason -> first dependency it came through
        self.driver = False


def classify(pkgs: dict[str, Pkg]) -> None:  # noqa: C901 - one pass per rule
    for p in pkgs.values():
        p.category = _category(p, pkgs)
        p.driver = bool(DRIVER_NAME.search(p.name) or any(DRIVER_KEYS.match(d) for d in p.deps))
    # Direct blockers, then inherit along released dependencies to a fixpoint.
    # A compiled package's direct blockers come from what it BUILDS against:
    # an exec-only dependency is a script or launch file, not the code an RTOS
    # image would carry.
    for p in pkgs.values():
        if p.category == "messages / services / actions":
            continue  # generated by nano-ros codegen from the .msg files
        for d in sorted(p.build_deps):
            r = _direct_reason(d, pkgs)
            if r and r not in p.blockers:
                p.blockers[r] = d
        if p.category == "Python package":
            p.blockers.setdefault("Python runtime", p.name)
        if p.category == "ROS 1 package (catkin)":
            p.blockers.setdefault("ROS 1 (catkin/roscpp)", p.name)
    changed = True
    while changed:
        changed = False
        for p in pkgs.values():
            if p.name in PROVIDED:
                continue
            for d in p.build_deps:
                q = pkgs.get(d)
                if q is None or d in PROVIDED or not _inherits_through(q):
                    continue
                for r in q.blockers:
                    if r not in p.blockers:
                        p.blockers[r] = f"via {d}"
                        changed = True
    for name in PROVIDED:
        if name in pkgs:
            pkgs[name].blockers.clear()


def _inherits_through(q: Pkg) -> bool:
    return not (TOOLING.match(q.name) or CLIENT_INTERNAL.match(q.name)
                or q.category == "messages / services / actions")


def _declares_interfaces(p: Pkg) -> bool:
    return INTERFACE_GROUP in p.groups or "rosidl_default_generators" in p.deps


def _category(p: Pkg, pkgs: dict[str, Pkg]) -> str:
    if p.build_type == "catkin" or {"catkin", "roscpp"} & p.deps:
        return "ROS 1 package (catkin)"
    if p.build_type == "ament_python" or ("rclpy" in p.deps and "rclcpp" not in p.deps):
        return "Python package"
    if _declares_interfaces(p) and all(
        TOOLING.match(d) or d in NEUTRAL_KEYS or (d in pkgs and _declares_interfaces(pkgs[d]))
        for d in p.build_deps
    ):
        return "messages / services / actions"
    if {"rclcpp", "rclcpp_components", "rclcpp_lifecycle", "rclcpp_action"} & p.deps:
        return "C++ on rclcpp (node or library)"
    if TOOLING.match(p.name) or CLIENT_INTERNAL.match(p.name):
        return "ROS build tooling / client internals"
    if not {d for d in p.build_deps if not TOOLING.match(d)} - NEUTRAL_KEYS:
        return "metapackage / data / tooling"
    return "C/C++ library without rclcpp"


def _direct_reason(dep: str, pkgs: dict[str, Pkg]) -> str | None:
    if dep in PROVIDED or dep in PROVIDED_KEYS or dep in NEUTRAL_KEYS or TOOLING.match(dep):
        return None
    q = pkgs.get(dep)
    if q is not None and q.category == "messages / services / actions":
        return None  # generated by nano-ros codegen, whatever its name
    if CLIENT_INTERNAL.match(dep):
        return CLIENT_INTERNALS
    for reason, pat in BLOCKER_RULES:
        if pat.match(dep):
            return reason
    if dep in pkgs:
        return None  # a released package: inherited, not direct
    return OTHER_SYSTEM


def report(distro: str, out: pathlib.Path, tsv: pathlib.Path | None) -> None:
    dist = out / "distribution.yaml"
    released = list(_released(dist))
    repos = yaml.safe_load(dist.read_text())["repositories"]
    pkgs: dict[str, Pkg] = {}
    unparsed = 0
    for _, name, _ in released:
        f = out / "package_xml" / f"{name}.xml"
        if not f.exists():
            continue
        try:
            pkgs[name] = Pkg(name, ET.parse(f).getroot())
        except ET.ParseError:
            unparsed += 1
    classify(pkgs)

    n_rel = len(released)
    digest = hashlib.sha256(dist.read_bytes()).hexdigest()[:16]
    print(f"# ROS 2 {distro} index, static survey\n")
    print(f"- `distribution.yaml` sha256 `{digest}...`")
    print(f"- repositories in `distribution.yaml`: {len(repos)}; with a release: "
          f"{sum(1 for v in repos.values() if v.get('release', {}).get('version'))}")
    print(f"- released packages: {n_rel}; `package.xml` read: {len(pkgs)}; "
          f"not fetched or unparsable: {n_rel - len(pkgs)}")
    print(f"- provided by nano-ros under the upstream name: "
          f"{sum(1 for n in PROVIDED if n in pkgs)} of the {len(PROVIDED)} listed\n")

    cats = collections.Counter(p.category for p in pkgs.values())
    print("## By category\n")
    print("| category | packages | no static blocker | blocked | of them drivers |")
    print("|---|---:|---:|---:|---:|")
    for c, n in cats.most_common():
        mem = [p for p in pkgs.values() if p.category == c]
        clear = sum(1 for p in mem if not p.blockers)
        print(f"| {c} | {n} | {clear} | {n - clear} | {sum(1 for p in mem if p.driver)} |")
    print(f"| **all** | **{len(pkgs)}** | **{sum(1 for p in pkgs.values() if not p.blockers)}** | "
          f"**{sum(1 for p in pkgs.values() if p.blockers)}** | **{sum(1 for p in pkgs.values() if p.driver)}** |\n")

    print("## Blocked packages by reason\n")
    print("A package can carry several reasons. *Direct* means its own `package.xml` names the "
          "dependency; *inherited* means it comes through another released package.\n")
    print("| reason | packages | direct | inherited only |")
    print("|---|---:|---:|---:|")
    reasons = [r for r, _ in BLOCKER_RULES] + [CLIENT_INTERNALS, OTHER_SYSTEM]
    for r in reasons:
        has = [p for p in pkgs.values() if r in p.blockers]
        direct = sum(1 for p in has if not p.blockers[r].startswith("via "))
        print(f"| {r} | {len(has)} | {direct} | {len(has) - direct} |")
    only = collections.Counter(next(iter(p.blockers)) for p in pkgs.values() if len(p.blockers) == 1)
    print("\nPackages blocked by exactly one reason (what removing that reason alone would unblock):\n")
    print("| sole reason | packages |")
    print("|---|---:|")
    for r, n in only.most_common():
        print(f"| {r} | {n} |")

    rdeps = collections.Counter(d for p in pkgs.values() for d in p.build_deps if d in pkgs)
    clear_cpp = sorted((p for p in pkgs.values() if not p.blockers and p.name not in PROVIDED
                        and p.category in ("C++ on rclcpp (node or library)", "C/C++ library without rclcpp")),
                       key=lambda p: (-rdeps[p.name], p.name))
    print("\n## C/C++ packages with no static blocker, most depended-on first\n")
    print("The first 40. Reverse dependencies count build dependencies from other released packages.\n")
    print("| package | category | reverse deps | driver-shaped |")
    print("|---|---|---:|---|")
    for p in clear_cpp[:40]:
        print(f"| `{p.name}` | {p.category} | {rdeps[p.name]} | {'yes' if p.driver else ''} |")

    if tsv:
        with tsv.open("w") as f:
            f.write("package\tcategory\tdriver\tprovided\treasons\n")
            for p in sorted(pkgs.values(), key=lambda p: p.name):
                rs = "; ".join(f"{r} ({d})" for r, d in p.blockers.items())
                f.write(f"{p.name}\t{p.category}\t{int(p.driver)}\t{PROVIDED.get(p.name, '')}\t{rs}\n")


def main() -> None:
    ap = argparse.ArgumentParser(description=(__doc__ or "").split("\n\n")[0])
    ap.add_argument("command", choices=["fetch", "report"])
    ap.add_argument("--distro", default="humble")
    ap.add_argument("--dir", required=True, type=pathlib.Path,
                    help="download directory (scratch; never inside the repository)")
    ap.add_argument("--tsv", type=pathlib.Path, help="also write one row per package here")
    a = ap.parse_args()
    if a.command == "fetch":
        fetch(a.distro, a.dir)
    else:
        report(a.distro, a.dir, a.tsv)


if __name__ == "__main__":
    main()

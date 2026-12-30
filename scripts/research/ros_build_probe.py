#!/usr/bin/env python3
"""Build probe of the most depended-on ROS 2 C++ packages against nano-ros.

GitHub #8008, step 2. Step 1 (`ros_index_survey.py`) read each released
package's `package.xml`; this step builds the source. Each probed package is
built with its OWN, unmodified `CMakeLists.txt`, the way the
`examples/templates/ament-workspace-port` template builds a stock ROS 2
workspace: one CMake run whose root brings nano-ros in, and whose `src/` holds
the package plus every released dependency nano-ros does not provide. Two
roots per package: posix (the host compiler) and FreeRTOS on mps2-an385 (the
pinned arm-none-eabi toolchain, `nros build`). The first error is sorted into
one blocker category.

    # 1. select + fetch (network; writes only under DIR)
    scripts/research/ros_build_probe.py fetch --index-dir STEP1_DIR --dir DIR
    # 2. build (offline, slow; resumable, one package at a time)
    scripts/research/ros_build_probe.py probe --dir DIR --target posix    [--jobs 4]
    scripts/research/ros_build_probe.py probe --dir DIR --target freertos [--jobs 4]
    # 3. tables (offline)
    scripts/research/ros_build_probe.py report --dir DIR

STEP1_DIR is the directory `ros_index_survey.py fetch` filled. `fetch` ranks
packages by step 1's reverse-dependency count and takes the first 50 that are
C++ (step 1's two C/C++ categories), not driver-shaped, not Python, not
message-only and not already provided by nano-ros, and that have C++ source.
Sources come from each package's release repository at tag
`release/<distro>/<package>/<version>`, as GitHub tarballs. Nothing downloaded
belongs in the repository.

Message packages installed under `--ament-prefix` (default
`/opt/ros/<distro>`) are left to nano-ros codegen, which reads their `.msg`
files from there; a message package that is not installed is fetched into the
workspace like any other dependency.
"""

from __future__ import annotations

import argparse
import collections
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import time
import urllib.request
import xml.etree.ElementTree as ET

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import ros_index_survey as survey  # noqa: E402

REPO = pathlib.Path(__file__).resolve().parents[2]
TEMPLATE = REPO / "examples/templates/ament-workspace-port"
CPP_CATEGORIES = ("C++ on rclcpp (node or library)", "C/C++ library without rclcpp")
CPP_SUFFIXES = {".cpp", ".cc", ".cxx", ".hpp", ".hh", ".hxx", ".h"}
TARGETS = ("posix", "freertos")

# Packages the category rules place among C/C++ but which are Python. Named by
# hand, each with its reason, so a reader can check it.
PYTHON = {
    "rclpy": "the Python client library (a CPython extension)",
    "xacro": "a Python tool",
}

# The blocker categories, in the order a log is searched. Each rule is
# (category, regex over ONE error line); the detail is the regex's first group
# when it has one.
CATEGORIES = [
    (
        "Boost",
        re.compile(
            r"fatal error: (boost/[^:]+): No such file|Could NOT find Boost|"
            r"Could not find a package configuration file provided by \"(Boost)\""
        ),
    ),
    (
        "filesystem",
        re.compile(
            r"fatal error: (filesystem): No such file|"
            r"'(filesystem)' (?:is not a member of|in namespace) 'std'|"
            r"(std::filesystem)"
        ),
    ),
    (
        "threads",
        re.compile(
            r"fatal error: (thread|future|condition_variable|shared_mutex|mutex|"
            r"pthread\.h|atomic): No such file|"
            r"'(thread|future|condition_variable|shared_mutex|mutex|recursive_mutex|"
            r"timed_mutex|lock_guard|unique_lock|async|promise|this_thread)' "
            r"(?:is not a member of|in namespace) 'std'"
        ),
    ),
    (
        "exceptions/RTTI",
        re.compile(
            r"(exception handling disabled)|(-fno-exceptions)|"
            r"(-fno-rtti)|(typeid[^\n]*not permitted)|"
            r"(dynamic_cast[^\n]*not permitted)"
        ),
    ),
    # a message type with no serialized-size bound cannot size a receive
    # buffer; nano-ros refuses it at compile time
    (
        "unbounded message",
        re.compile(r"static assertion failed: NROS_UNBOUNDED__([a-z0-9_]+?)__field"),
    ),
    # a message's sequence field is a bounded rclcpp::FixedSequence, where
    # upstream code passes or assigns a std::vector
    (
        "sequence field is not std::vector",
        re.compile(
            r"(rclcpp::FixedSequence<[^>]*>)[^\n]*std::vector|std::vector[^\n]*(rclcpp::FixedSequence<[^>]*>)|"
            r"(rclcpp::FixedSequence<[^>]*>)[^\n]*(?:no matching|no match)"
        ),
    ),
    (
        "missing rclcpp API",
        re.compile(
            r"((?:‘|')rclcpp::\w+(?:’|') has not been declared)|"
            r"fatal error: ((?:rclcpp|rclcpp_action|rclcpp_components|rclcpp_lifecycle)/[^:]+): No such file|"
            r"((?:REFUSED|refused) by nano-ros[^\n]*)|"
            r"(‘[^’]+’ is not a member of ‘(?:rclcpp|rclcpp_action|rclcpp_lifecycle|rclcpp_components)"
            r"(?:::[A-Za-z_:<>]+)?’)|"
            r"('[^']+' is not a member of '(?:rclcpp|rclcpp_action|rclcpp_lifecycle|rclcpp_components)"
            r"(?:::[A-Za-z_:<>]+)?')|"
            r"((?:‘|')(?:class |struct )?(?:rclcpp|rclcpp_action|rclcpp_lifecycle)::[^’']+(?:’|') has no member named "
            r"(?:‘|')[^’']+(?:’|'))|"
            r"(no (?:matching )?member (?:function )?(?:named |for call to )?(?:‘|')[^’']+(?:’|')[^\n]*rclcpp)|"
            r"(no matching function for call to (?:‘|')(?:rclcpp|rclcpp_action|rclcpp_lifecycle)::[^’']+(?:’|'))"
        ),
    ),
    (
        "ament CMake surface",
        re.compile(
            r"Unknown CMake command \"(ament_[^\"]+)\"|"
            r"Could not find a package configuration file provided by \"(ament_[^\"]+)\"|"
            r"provided by \"(rosidl_[^\"]+)\"|"
            # ament_package(CONFIG_EXTRAS x.cmake.in) is configured by ament, not
            # included raw
            r"Syntax error in cmake code at \S*?/([A-Za-z0-9_]+-extras\.cmake\.in)"
        ),
    ),
    # every package configures in ONE CMake run, so CMAKE_SOURCE_DIR is the
    # workspace root, not the package (the ament-workspace-port README)
    (
        "workspace build model",
        re.compile(
            r"include could not find requested file: \S*/(?:posix|mps2-an385-freertos)/(\S+)|"
            r"find_package\((\S+)\) asks for a package of this workspace"
        ),
    ),
    # a package whose CMake does not find rclcpp keeps the board toolchain's
    # -ffreestanding, and libstdc++ refuses its hosted headers there
    (
        "hosted C++ in a freestanding directory",
        re.compile(r"(This header is not available in freestanding mode)"),
    ),
    (
        "missing dependency",
        re.compile(
            # nano-ros refuses an installed upstream package's CMake by name
            r"nano-ros: find_package\((\S+)\) loaded the INSTALLED ROS 2 package|"
            r"fatal error: ([^:]+): No such file|"
            r"Could not find a package configuration file provided by \"([^\"]+)\"|"
            r"Could NOT find ([A-Za-z0-9_]+)|"
            r"nano-ros: ([a-z][a-z0-9_]+) is not available for|"
            r"links to target \"([^\"]+)\" but the target was not found|"
            r"Unknown CMake command \"([^\"]+)\""
        ),
    ),
]
# A warning the package's own -Werror promotes (often a 32-bit target's
# narrower types); checked before the others, since its text can name anything.
WERROR = ("warning as error (-Werror)", re.compile(r"\[-Werror=([\w\-+]+)\]"))
UNDEFINED = re.compile(r"undefined reference to [`'‘]([^'’]+)")
ERROR_LINE = re.compile(
    r"(?:^|\s)(?:fatal )?error:|^CMake Error|^Error: |undefined reference to"
)


# --------------------------------------------------------------------------
# fetch


def _load_index(index_dir: pathlib.Path):
    released = {}
    pkgs: dict[str, survey.Pkg] = {}
    for repo, name, rel in survey._released(index_dir / "distribution.yaml"):
        released[name] = (repo, rel)
        f = index_dir / "package_xml" / f"{name}.xml"
        if f.exists():
            try:
                root = ET.parse(f).getroot()
            except ET.ParseError:
                continue
            pkgs[name] = survey.Pkg(name, root)
            # what a workspace must configure first: build AND buildtool deps
            # (a message package finds its CMake-only helper as a buildtool)
            pkgs[name].ws_deps = pkgs[name].build_deps | {
                d.text.strip() for d in root.findall("buildtool_depend") if d.text
            }
    survey.classify(pkgs)
    return released, pkgs


def _find_modules() -> set[str]:
    return {p.stem[len("Find") :] for p in (REPO / "cmake/find").glob("Find*.cmake")}


def _tarball(rel: dict, pkg: str, distro: str) -> str | None:
    m = re.match(r"https://github\.com/([^/]+)/([^/]+?)(\.git)?$", rel["url"])
    if not m:
        return None
    return (
        f"https://codeload.github.com/{m.group(1)}/{m.group(2)}/tar.gz/refs/tags/"
        f"release/{distro}/{pkg}/{rel['version']}"
    )


def _fetch_one(pkg: str, released, distro: str, work: pathlib.Path) -> pathlib.Path:
    """The package's source tree under work/src/<pkg>, downloaded once."""
    dst = work / "src" / pkg
    if (dst / "package.xml").exists():
        return dst
    rel = released[pkg][1]
    url = _tarball(rel, pkg, distro)
    if url is None:
        raise RuntimeError(f"release repository not on GitHub: {rel['url']}")
    tgz = work / "cache" / f"{pkg}-{rel['version']}.tar.gz"
    tgz.parent.mkdir(parents=True, exist_ok=True)
    if not tgz.exists():
        req = urllib.request.Request(url, headers={"User-Agent": survey.USER_AGENT})
        with urllib.request.urlopen(req, timeout=60) as r:
            tgz.write_bytes(r.read())
    tmp = work / "src" / f".{pkg}.tmp"
    shutil.rmtree(tmp, ignore_errors=True)
    tmp.mkdir(parents=True)
    with tarfile.open(tgz) as t:
        for m in t.getmembers():
            # a release tarball has one top directory; refuse anything that
            # would land outside it
            if m.name.startswith("/") or ".." in pathlib.PurePosixPath(m.name).parts:
                raise RuntimeError(f"{tgz}: unsafe member {m.name}")
            if not (m.isfile() or m.isdir()):
                continue
            t.extract(m, tmp, filter="data")
    (top,) = list(tmp.iterdir())
    shutil.rmtree(dst, ignore_errors=True)
    top.rename(dst)
    tmp.rmdir()
    return dst


def _has_cpp(src: pathlib.Path) -> bool:
    return any(
        p.suffix in CPP_SUFFIXES
        for p in src.rglob("*")  # walk-ok: a downloaded source tree, not this checkout
        if p.is_file() and "test" not in p.relative_to(src).parts[:1]
    )


def _needs_source(dep: str, pkgs, ament: pathlib.Path, finds: set[str]) -> bool:
    """A released dependency the workspace must build from source."""
    if dep not in pkgs or dep in survey.PROVIDED or dep in finds:
        return False
    if survey.TOOLING.match(dep) or survey.CLIENT_INTERNAL.match(dep):
        return False
    if (
        pkgs[dep].category == "messages / services / actions"
        and (ament / "share" / dep / "package.xml").exists()
    ):
        return False  # codegen reads the installed .msg files
    return True


def fetch(
    index_dir: pathlib.Path,
    work: pathlib.Path,
    distro: str,
    count: int,
    ament: pathlib.Path,
) -> None:
    released, pkgs = _load_index(index_dir)
    finds = _find_modules()
    rdeps = collections.Counter(
        d for p in pkgs.values() for d in p.build_deps if d in pkgs
    )
    ranked = sorted(
        (p for p in pkgs.values() if p.category in CPP_CATEGORIES),
        key=lambda p: (-rdeps[p.name], p.name),
    )
    chosen, skipped = [], []
    for p in ranked:
        if len(chosen) == count:
            break
        why = None
        if p.name in survey.PROVIDED:
            why = f"provided by nano-ros ({survey.PROVIDED[p.name]})"
        elif p.driver:
            why = "driver-shaped (waits for the I/O design stage)"
        elif p.name in PYTHON:
            why = PYTHON[p.name]
        elif survey._declares_interfaces(p):
            why = "message package (generated by nano-ros codegen)"
        else:
            try:
                src = _fetch_one(p.name, released, distro, work)
            except Exception as e:  # noqa: BLE001 - reported
                why = f"source not fetched: {e}"
            else:
                if not _has_cpp(src):
                    why = "no C++ source of its own (CMake-only or a vendor wrapper)"
        if why:
            skipped.append((p.name, rdeps[p.name], why))
        else:
            chosen.append(p)

    # each chosen package's workspace: the released dependencies nano-ros does
    # not provide, to a fixpoint, fetched once
    closure: dict[str, list[str]] = {}
    failed: dict[str, str] = {}
    for p in chosen:
        seen, stack = set(), [p.name]
        while stack:
            n = stack.pop()
            if n in seen:
                continue
            seen.add(n)
            for d in sorted(pkgs[n].ws_deps):
                if _needs_source(d, pkgs, ament, finds) and d not in seen:
                    stack.append(d)
        deps = sorted(seen - {p.name})
        for d in deps:
            if d in failed:
                continue
            try:
                _fetch_one(d, released, distro, work)
            except Exception as e:  # noqa: BLE001 - reported
                failed[d] = str(e)
        # dependency order: a package before every package that finds it
        order = _topo(deps + [p.name], pkgs)
        closure[p.name] = order

    with (work / "selection.tsv").open("w") as f:
        f.write("rank\tpackage\treverse_deps\tcategory\tstep1_reasons\tworkspace\n")
        for i, p in enumerate(chosen, 1):
            f.write(
                f"{i}\t{p.name}\t{rdeps[p.name]}\t{p.category}\t"
                f"{'; '.join(p.blockers)}\t{' '.join(closure[p.name])}\n"
            )
    with (work / "skipped.tsv").open("w") as f:
        f.write("package\treverse_deps\treason\n")
        for row in skipped:
            f.write("\t".join(map(str, row)) + "\n")
    (work / "fetch-failures.tsv").write_text(
        "".join(f"{k}\t{v}\n" for k, v in sorted(failed.items()))
    )
    print(
        f"chosen {len(chosen)}, skipped {len(skipped)}, dependency fetch failures {len(failed)}"
    )


def _topo(names: list[str], pkgs) -> list[str]:
    names_set, out, mark = set(names), [], {}

    def visit(n: str) -> None:
        if mark.get(n) == 2:
            return
        if mark.get(n) == 1:
            return  # a cycle: keep the order reached so far
        mark[n] = 1
        for d in sorted(pkgs[n].ws_deps & names_set):
            visit(d)
        mark[n] = 2
        out.append(n)

    for n in sorted(names):
        visit(n)
    return out


# --------------------------------------------------------------------------
# probe


# A board build is an image, and its census runs the one program the
# workspace builds, so a library package alone cannot be built for a board.
# Each workspace gets this stock ament package as its program: rclcpp only,
# nothing of the probed package, so it never hides that package's errors.
IMAGE = "nros_probe_image"
IMAGE_XML = f"""<?xml version="1.0"?>
<package format="3">
  <name>{IMAGE}</name>
  <version>0.0.0</version>
  <description>The program a build-probe workspace builds (GitHub #8008)</description>
  <maintainer email="probe@example.invalid">probe</maintainer>
  <license>Apache-2.0</license>
  <buildtool_depend>ament_cmake</buildtool_depend>
  <depend>rclcpp</depend>
  <export><build_type>ament_cmake</build_type></export>
</package>
"""
IMAGE_CMAKE = f"""cmake_minimum_required(VERSION 3.8)
project({IMAGE})
find_package(ament_cmake REQUIRED)
find_package(rclcpp REQUIRED)
add_executable({IMAGE} src/main.cpp)
ament_target_dependencies({IMAGE} rclcpp)
install(TARGETS {IMAGE} DESTINATION lib/${{PROJECT_NAME}})
ament_package()
"""
IMAGE_MAIN = """#include <rclcpp/rclcpp.hpp>

int main(int argc, char** argv) {
    rclcpp::init(argc, argv);
    rclcpp::shutdown();
    return 0;
}
"""


def _read_selection(work: pathlib.Path):
    rows = []
    with (work / "selection.tsv").open() as f:
        hdr = f.readline().rstrip("\n").split("\t")
        for line in f:
            rows.append(dict(zip(hdr, line.rstrip("\n").split("\t"))))
    return rows


def _root(work: pathlib.Path, pkg: str, order: list[str], target: str) -> pathlib.Path:
    """A workspace root for one package, built from the template's root files:
    the template's `add_subdirectory` lines become this workspace's."""
    ws = work / "ws" / target / pkg
    shutil.rmtree(ws, ignore_errors=True)
    (ws / "src").mkdir(parents=True)
    for n in order:
        (ws / "src" / n).symlink_to(work / "src" / n, target_is_directory=True)
    img = ws / "src" / IMAGE
    (img / "src").mkdir(parents=True)
    (img / "package.xml").write_text(IMAGE_XML)
    (img / "CMakeLists.txt").write_text(IMAGE_CMAKE)
    (img / "src" / "main.cpp").write_text(IMAGE_MAIN)
    order = [*order, IMAGE]
    tdir = "posix" if target == "posix" else "mps2-an385-freertos"
    root = ws / tdir
    shutil.copytree(TEMPLATE / tdir, root)
    cml = (root / "CMakeLists.txt").read_text()
    lines = "".join(f"add_subdirectory(../src/{n} {n})\n" for n in order)
    cml, k = re.subn(
        r"add_subdirectory\(\.\./src/workspace_port_core[^\n]*\n"
        r"add_subdirectory\(\.\./src/workspace_port_nodes[^\n]*\n",
        lines,
        cml,
    )
    if k != 1:
        raise RuntimeError(
            f"{TEMPLATE / tdir}/CMakeLists.txt changed shape: no package lines to replace"
        )
    cml = cml.replace("project(ament_workspace_port ", f"project(probe_{pkg} ")
    if target == "freertos":
        # what a board image must state before message_filters is offered:
        # the synchronizer queue block's size (Autoware's usual)
        cml = cml.replace(
            "find_package(nano_ros REQUIRED)\n",
            "set(NROS_MESSAGE_FILTERS_QUEUE_SIZE 10)\nfind_package(nano_ros REQUIRED)\n",
        )
    (root / "CMakeLists.txt").write_text(cml)
    if target == "freertos":
        xml = (root / "package.xml").read_text()
        (root / "package.xml").write_text(
            xml.replace("ament_workspace_port_freertos", f"probe_{pkg}_freertos")
        )
        # system.toml own text: the template's file, copied and edited here
        toml = (root / "system.toml").read_text()
        toml, k = re.subn(
            r'name = "ament_workspace_port"\n',
            f'name = "probe_{pkg}"\n'
            "# the probe image registers nothing of its own; the census\n"
            "# would count nothing (its own refusal names this fix)\n"
            'entities = "defaults"\n',
            toml,
        )
        if k != 1:
            raise RuntimeError(
                f"{TEMPLATE / tdir}/system.toml changed shape: no [system] name line"
            )
        (root / "system.toml").write_text(toml)
    return root


def _run(cmd: list[str], cwd: pathlib.Path, log, env) -> int:
    log.write(f"$ {' '.join(cmd)}\n")
    log.flush()
    return subprocess.run(
        ["nice", "-n", "19", *cmd],
        cwd=cwd,
        stdout=log,
        stderr=subprocess.STDOUT,
        env=env,
        check=False,
    ).returncode


def _build(
    target: str,
    root: pathlib.Path,
    build: pathlib.Path,
    jobs: int,
    log,
    ament: pathlib.Path,
    nros: str,
) -> int:
    # The environment the book documents for a port: ROS sourced, so codegen
    # reads installed .msg files and nano-ros's witness reads a message
    # package's CMake. CMake then also derives a search prefix from ROS's
    # PATH entry, so a find_package nano-ros does not answer can resolve to
    # the installed upstream package; `_host_ros` reads every CMakeCache for
    # that and a build that leaned on one is not counted as compiling.
    env = dict(os.environ)
    env["AMENT_PREFIX_PATH"] = str(ament)
    if str(ament / "bin") not in env.get("PATH", "").split(os.pathsep):
        env["PATH"] = env.get("PATH", "") + os.pathsep + str(ament / "bin")
    env["CMAKE_BUILD_PARALLEL_LEVEL"] = str(jobs)
    env["CARGO_BUILD_JOBS"] = str(jobs)
    if target == "posix":
        rc = _run(
            [
                "cmake",
                "-S",
                str(root),
                "-B",
                str(build),
                "-G",
                "Ninja",
                f"-DNROS_REPO_DIR={REPO}",
            ],
            root,
            log,
            env,
        )
        if rc:
            return rc
        return _run(
            ["cmake", "--build", str(build), "--", "-k", "0", f"-j{jobs}"],
            root,
            log,
            env,
        )
    # FreeRTOS: the board comes from system.toml, through the CLI's own road
    env["NINJAFLAGS"] = f"-k 0 -j{jobs}"
    return _run([nros, "build"], root, log, env)


def classify_log(text: str, order: list[str]) -> tuple[str, str, str]:
    """(category, detail, where) for the first error in a build log."""
    lines = text.splitlines()
    first = next((i for i, ln in enumerate(lines) if ERROR_LINE.search(ln)), None)
    if first is None:
        return ("other", "build failed with no error line", "")
    # a CMake error's message is on the lines that follow it
    block = (
        "\n".join(lines[first : first + 12])
        if lines[first].startswith("CMake Error")
        else lines[first]
    )
    where = ""
    m = re.search(r"/src/([A-Za-z0-9_]+)/", block) or re.search(
        r"/src/([A-Za-z0-9_]+)/", "\n".join(lines[max(0, first - 3) : first + 1])
    )
    if m and m.group(1) in order:
        where = m.group(1)
    um = UNDEFINED.search(block)
    if um:
        return ("link", um.group(1)[:120], where)
    # a CMake message wraps; match it as one line
    units = (
        [re.sub(r"\s+", " ", block)]
        if lines[first].startswith("CMake Error")
        else block.splitlines()
    )
    for cat, rx in [WERROR, *CATEGORIES]:
        for ln in units:
            mm = rx.search(ln)
            if mm:
                detail = next((g for g in mm.groups() if g), mm.group(0))
                return (cat, detail.strip()[:160], where)
    msg = re.sub(r"^.*?error:\s*", "", lines[first]).strip()
    if lines[first].startswith("CMake Error"):
        msg = " ".join(ln.strip() for ln in lines[first + 1 : first + 4] if ln.strip())
    return ("other", msg[:160], where)


def _host_ros(build: pathlib.Path, root, ament: pathlib.Path) -> list[tuple[str, str]]:
    """Packages a configure resolved from the installed ROS (`<pkg>_DIR`)."""
    dirs = [build] + ([root / "build"] if root is not None else [])
    found = {}
    pre = str(ament.resolve())
    for d in dirs:
        if not d.exists():
            continue
        caches = d.rglob("CMakeCache.txt")  # walk-ok: a build dir
        for cache in caches:
            for ln in cache.read_text(errors="replace").splitlines():
                m = re.match(r"([A-Za-z0-9_]+)_DIR:PATH=(\S+)", ln)
                if m and m.group(2).startswith(pre):
                    found[m.group(1)] = m.group(2)
    return sorted(found.items())


def _count_objects(build: pathlib.Path, root, pkg: str) -> int:
    """Object files of the probed package itself in the build trees. Ninja's
    non-terminal output omits most compile lines, so the log cannot count
    them."""
    n = 0
    for d in [build] + ([root / "build"] if root is not None else []):
        if d.exists():
            objs = d.rglob("*.o")  # walk-ok: a build dir
            n += sum(1 for o in objs if f"/{pkg}/CMakeFiles/" in str(o))
    return n


def _own_tus(text: str, pkg: str) -> int:
    """Translation units of the probed package itself that were compiled."""
    m = re.search(r"^probe: own-objects (\d+)$", text, re.M)
    return int(m.group(1)) if m else 0


def _refine(cat: str, detail: str) -> tuple[str, str]:
    if cat == "missing dependency":
        top = re.split(r"[/.]", detail)[0]
        if survey.CLIENT_INTERNAL.match(top):
            return ("ROS client internals", detail)
        if top in survey.PROVIDED or top in _find_modules():
            return ("nano-ros port gap", detail)
    return (cat, detail)


def result_of(text: str, order: list[str], pkg: str) -> tuple[str, str]:
    """(result, detail) for a probe log, from the log alone."""
    m = re.search(r"^probe: exit (-?\d+)$", text, re.M)
    rc = int(m.group(1)) if m else -1
    host = [h for h in re.findall(r"^probe: host-ros (\S+) ", text, re.M)]
    if rc == 0:
        if host:
            return ("builds only with installed ROS", ", ".join(host))
        if _own_tus(text, pkg) == 0:
            return ("builds, no TU of its own", "")
        return ("compiles", "")
    cat, detail, where = classify_log(text, order)
    cat, detail = _refine(cat, detail)
    if cat == "workspace build model" and detail.startswith("cmake/"):
        detail = "${CMAKE_SOURCE_DIR}/" + detail  # the package names it so
    if cat == "missing dependency" and detail in order:
        # a package of this very workspace, configured earlier, that a
        # sibling still cannot find (a plain-CMake package exports its
        # config only at install)
        cat, detail = "workspace build model", f"sibling {detail} not findable"
    if where and where != pkg:
        detail = f"in dependency {where}: {detail}"
    return (cat, detail)


def categories_in(text: str) -> list[str]:
    """Every compile-error category in a log, in first-seen order."""
    seen: list[str] = []
    for ln in text.splitlines():
        if not re.search(r"(?:^|\s)(?:fatal )?error:", ln):
            continue
        cat = "other"
        if UNDEFINED.search(ln):
            cat = "link"
        else:
            for c, rx in [WERROR, *CATEGORIES]:
                mm = rx.search(ln)
                if mm:
                    cat = c
                    if c == "missing dependency":
                        cat = _refine(c, next((g for g in mm.groups() if g), ""))[0]
                    break
        if cat not in seen:
            seen.append(cat)
    return seen


def surface_errors(text: str) -> list[tuple[str, str]]:
    """(category, detail) for every compile error line, digits in templates
    kept so a capacity reads as written."""
    out = []
    for ln in text.splitlines():
        if not re.search(r"(?:^|\s)(?:fatal )?error:", ln):
            continue
        for c, rx in [WERROR, *CATEGORIES]:
            mm = rx.search(ln)
            if mm:
                d = next((g for g in mm.groups() if g), mm.group(0)).strip()
                out.append((c, d[:120]))
                break
    return out


def reclassify(work: pathlib.Path, target: str) -> None:
    rows = _read_selection(work)
    out = work / f"results-{target}.tsv"
    old = {ln.split("\t")[0]: ln.split("\t") for ln in out.read_text().splitlines()[1:]}
    with out.open("w") as f:
        f.write("package\tresult\tdetail\talso\terror_lines\town_tus\tseconds\n")
        for r in rows:
            pkg = r["package"]
            if pkg not in old:
                continue
            text = (work / "logs" / target / f"{pkg}.log").read_text(errors="replace")
            cat, detail = result_of(text, r["workspace"].split() + [IMAGE], pkg)
            nerr = sum(1 for ln in text.splitlines() if ERROR_LINE.search(ln))
            also = ", ".join(c for c in categories_in(text) if c != cat)
            f.write(
                f"{pkg}\t{cat}\t{detail}\t{also}\t{nerr}\t{_own_tus(text, pkg)}\t{old[pkg][-1]}\n"
            )


def probe(
    work: pathlib.Path,
    target: str,
    jobs: int,
    only: list[str],
    ament: pathlib.Path,
    nros: str,
    keep: bool,
) -> None:
    rows = _read_selection(work)
    out = work / f"results-{target}.tsv"
    done = {}
    if out.exists():
        for line in out.read_text().splitlines()[1:]:
            done[line.split("\t")[0]] = line
    for r in rows:
        pkg = r["package"]
        if only and pkg not in only:
            continue
        if pkg in done and not only:
            continue
        order = r["workspace"].split()
        logp = work / "logs" / target / f"{pkg}.log"
        logp.parent.mkdir(parents=True, exist_ok=True)
        build = work / "build" / target / pkg
        shutil.rmtree(build, ignore_errors=True)
        t0 = time.monotonic()
        root = None
        with logp.open("w") as log:
            try:
                root = _root(work, pkg, order, target)
                rc = _build(target, root, build, jobs, log, ament, nros)
            except Exception as e:  # noqa: BLE001 - recorded
                log.write(f"probe error: {e}\n")
                rc = -1
        secs = int(time.monotonic() - t0)
        with logp.open("a") as log:
            for name, path in _host_ros(build, root, ament):
                log.write(f"probe: host-ros {name} {path}\n")
            log.write(f"probe: own-objects {_count_objects(build, root, pkg)}\n")
            log.write(f"probe: exit {rc}\n")
        text = logp.read_text(errors="replace")
        cat, detail = result_of(text, [*order, IMAGE], pkg)
        nerr = sum(1 for ln in text.splitlines() if ERROR_LINE.search(ln))
        also = ", ".join(c for c in categories_in(text) if c != cat)
        done[pkg] = (
            f"{pkg}\t{cat}\t{detail}\t{also}\t{nerr}\t{_own_tus(text, pkg)}\t{secs}"
        )
        print(f"[{target}] {pkg}: {cat} {detail} ({secs}s)", flush=True)
        if not keep:
            shutil.rmtree(build, ignore_errors=True)
            # `nros build` writes beside the root
            if target == "freertos" and root is not None:
                shutil.rmtree(root / "build", ignore_errors=True)
        with out.open("w") as f:
            f.write("package\tresult\tdetail\talso\terror_lines\town_tus\tseconds\n")
            for rr in rows:
                if rr["package"] in done:
                    f.write(done[rr["package"]] + "\n")


# --------------------------------------------------------------------------
# report


def report(work: pathlib.Path) -> None:
    rows = _read_selection(work)
    res = {}
    for t in TARGETS:
        p = work / f"results-{t}.tsv"
        res[t] = {}
        if p.exists():
            for line in p.read_text().splitlines()[1:]:
                c = line.split("\t")
                res[t][c[0]] = c
    print("## Per package\n")
    print("| # | package | reverse deps | posix | FreeRTOS (mps2-an385) |")
    print("|---:|---|---:|---|---|")
    for r in rows:
        cells = []
        for t in TARGETS:
            c = res[t].get(r["package"])
            if c is None:
                cells.append("not run")
            elif c[1] == "compiles":
                cells.append(f"**compiles** ({c[5]} TUs)")
            else:
                cell = f"{c[1]}: `{c[2]}`" if c[2] else c[1]
                cells.append(cell + (f" (also: {c[3]})" if c[3] else ""))
        print(
            f"| {r['rank']} | `{r['package']}` | {r['reverse_deps']} | {cells[0]} | {cells[1]} |"
        )
    print("\n## Counts by first blocker\n")
    print("| first blocker | posix | FreeRTOS |")
    print("|---|---:|---:|")
    seen = {v[1] for t in TARGETS for v in res[t].values()}
    order = ["compiles", "builds, no TU of its own", "builds only with installed ROS"]
    cats = order + sorted(seen - set(order))
    for c in cats:
        n = [sum(1 for v in res[t].values() if v[1] == c) for t in TARGETS]
        if any(n):
            print(f"| {c} | {n[0]} | {n[1]} |")
    print(f"| **probed** | **{len(res['posix'])}** | **{len(res['freertos'])}** |")
    print("\n## rclcpp-surface errors anywhere in a log\n")
    print(
        "Not only first blockers: every compile error in these categories, deduplicated.\n"
    )
    print("| category | error | packages |")
    print("|---|---|---|")
    surface = (
        "missing rclcpp API",
        "sequence field is not std::vector",
        "unbounded message",
    )
    found: dict[tuple[str, str], set[str]] = collections.defaultdict(set)
    for t in TARGETS:
        for r in rows:
            lp = work / "logs" / t / f"{r['package']}.log"
            if not lp.exists():
                continue
            for cat, detail in surface_errors(lp.read_text(errors="replace")):
                if cat in surface:
                    found[(cat, detail)].add(r["package"])
    for (cat, detail), who in sorted(found.items()):
        print(f"| {cat} | `{detail}` | {', '.join(sorted(who))} |")


def main() -> None:
    ap = argparse.ArgumentParser(description=(__doc__ or "").split("\n\n")[0])
    ap.add_argument("command", choices=["fetch", "probe", "reclassify", "report"])
    ap.add_argument(
        "--dir",
        required=True,
        type=pathlib.Path,
        help="work directory, outside the checkout",
    )
    ap.add_argument(
        "--index-dir", type=pathlib.Path, help="step 1's fetch directory (fetch)"
    )
    ap.add_argument("--distro", default="humble")
    ap.add_argument("--count", type=int, default=50)
    ap.add_argument("--ament-prefix", type=pathlib.Path)
    ap.add_argument("--target", choices=TARGETS)
    ap.add_argument(
        "--jobs", type=int, default=4, help="build parallelism per package (default 4)"
    )
    ap.add_argument(
        "--only", nargs="*", default=[], help="re-probe just these packages"
    )
    ap.add_argument(
        "--keep-build", action="store_true", help="keep each build directory"
    )
    ap.add_argument("--nros", help="the nros CLI (default: its resolver's answer)")
    a = ap.parse_args()
    work = a.dir.resolve()
    ament = a.ament_prefix or pathlib.Path(f"/opt/ros/{a.distro}")
    if a.command == "probe" and not a.nros:
        sys.path.insert(0, str(REPO / "scripts/lib"))
        from source_locate import nros_cli_bin

        # this checkout's CLI: the nano-ros under test, never another's
        a.nros = nros_cli_bin(checkout_only=True)
        if not a.nros:
            ap.error("no nros CLI found: run `just setup-cli`, or pass --nros")
    if a.command == "fetch":
        if not a.index_dir:
            ap.error("fetch needs --index-dir")
        fetch(a.index_dir, work, a.distro, a.count, ament)
    elif a.command == "probe":
        if not a.target:
            ap.error("probe needs --target")
        probe(work, a.target, a.jobs, a.only, ament, a.nros, a.keep_build)
    elif a.command == "reclassify":
        for t in [a.target] if a.target else TARGETS:
            reclassify(work, t)
    else:
        report(work)


if __name__ == "__main__":
    main()

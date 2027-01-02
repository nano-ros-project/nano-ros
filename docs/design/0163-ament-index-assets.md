---
rfc: 0163
title: "ament_index_cpp as build-time bundled assets behind a virtual share path"
status: Accepted
since: 2027-01
last-reviewed: 2027-01-02
tracked-by: ["#8284"]
amends: [0156]
supersedes: []
superseded-by: null
---

# RFC-0163 — ament_index_cpp as build-time bundled assets behind a virtual share path

**Status:** Accepted 2027-01-02. The user answered the three open questions
that day: refuse on POSIX when no materialisation directory is writable, refuse
a bundle over a board's stated flash budget at build time, and keep the
`SharePath` margin a fixed 128 bytes (see "Resolved questions").

The user ruled the shape on 2027-01-01 (#8284): port the
library as a resource system in which the asset path is known only at run time,
like Android's asset manager. `get_package_share_directory` and its siblings
return a virtual path. That path resolves to files bundled into the image at
build time. The index is a built-in table over the image's `package.xml`
dependency closure. Looking up a package that `package.xml` does not declare is a
user error, refused at build time, and the refusal names the package. This RFC
settles the four points the ruling left open, marked (a)–(d) below.

## Summary

A ported ROS package finds its own data files through `ament_index_cpp`. Typical
uses are a YAML config, a lookup table or a model file. The package asks
`get_package_share_directory("pkg")`, appends a relative path, and opens the
result with `std::ifstream`, `fopen` or `YAML::LoadFile`. On ROS that directory
is `<install-prefix>/share/pkg`. An image has no install prefix and usually no
file system, so this RFC supplies four pieces:

- **The files.** They are derived from each package's own `install()` rules into
  `share/`, the same rules colcon runs. The build bundles them into the image as
  a read-only store (D3).
- **The index.** It is a table generated into the entry TU over the image's
  dependency closure (D2).
- **The API.** It keeps upstream's names and is freestanding. Each call returns
  a path view whose prefix is decided at run time (D1, D2).
- **The open path.** There is one store and one reader. Each platform makes the
  store visible under that prefix through its own file layer: a VFS mount on
  Zephyr and NuttX, a libc syscall retarget on an RTOS without a VFS, and a
  materialised directory on POSIX (D4, D5).

A lookup the build can see is checked at build time. A lookup it cannot see
fails loudly at run time. Neither ever gives back a silent empty file (D6).

## Motivation / problem

- **Today.** `cmake/find/Findament_index_cpp.cmake` only sets
  `ament_index_cpp_FOUND`, and no header ships. `find_package` therefore
  succeeds, and the first `#include <ament_index_cpp/...>` fails to compile.
  #8176 §3 filed this.
- **Who it blocks.** The #8008 build probe
  (`docs/research/ros-build-probe-humble.md`) counts two packages stopped here:
  `autoware_utils_system` and, through it, `autoware_motion_utils`.
- **Why it is general.** The Autoware pair is just the first to reach it. ROS's
  convention puts node configuration under `share/<pkg>/config`, and every
  package that follows it calls this API.
- **What else does not exist yet.** The ament surface has no install layout at
  all:
  - `ament_auto_package(INSTALL_TO_SHARE ...)` is parsed and ignored
    (`cmake/NanoRosAmentSurface.cmake:661-676`);
  - nothing observes `install()`;
  - `rclcpp_components_register_nodes` says "no resource index" (`:559`).

  Deriving the files therefore also defines nano-ros's first notion of what a
  package installs.

**Usage shape.** Upstream 1.4.1, the version Humble ships, has seven entry
points:

- `get_package_prefix`
- `get_package_share_directory`
- `get_packages_with_prefixes`
- `get_resource`
- `get_resources`
- `get_search_paths`
- `has_resource`

It also has one exception type, `PackageNotFoundError`, derived from
`std::out_of_range`. Call sites overwhelmingly pass a string literal package name
and concatenate a literal relative path onto the result.

## D1 — The API keeps upstream's names and is freestanding; results are path views

The port is a new ported-library directory under RFC-0156 D1,
a new directory named nros-ament-index-cpp under packages/api, with these pieces:

- upstream's `include/ament_index_cpp/` layout;
- an INTERFACE target `ament_index_cpp::ament_index_cpp`;
- a find module that now creates that target instead of only succeeding.

Every header is an authored stand-in (RFC-0156 D3), because upstream's
signatures take and return `std::string`, `std::map` and `std::list`. The API is
the same on every platform (the freestanding-only ruling; RFC-0160's pattern):

| upstream | here | the result offers |
| --- | --- | --- |
| `std::string get_package_share_directory(const std::string&)` | `SharePath get_package_share_directory(const S&)` | `c_str()`, `size()`, `operator+(const char*)` → `SharePath`, conversion to any `S(const char*, size_t)` or `S(const char*)` |
| `std::string get_package_prefix(const std::string&)` | `SharePath get_package_prefix(const S&)` | same |
| `bool get_resource(type, name, std::string& content, std::string* prefix = nullptr)` | `template <class S> bool get_resource(type, name, S& content, S* prefix = nullptr)` | assigns through `S(const char*, size_t)` |
| `bool has_resource(type, name, std::string* prefix = nullptr)` | same, templated on `S` | — |
| `std::map<std::string, std::string> get_resources(type)` | `ResourceList get_resources(const S&)` | range of `{name, prefix}` views, conversion to any map constructible from that range |
| `std::map<…> get_packages_with_prefixes()` | `ResourceList get_packages_with_prefixes()` | same |
| `std::list<std::string> get_search_paths()` | `PathList get_search_paths()` | range of one view, conversion to any range-constructible container |

**Arguments.** The name arguments accept a `const char*` or anything with
`c_str()`, so an upstream `std::string` argument binds by deduction.

**Return values.** `SharePath` holds its text in a fixed inline buffer. Its
capacity is generated from the longest path the image bundles, plus a margin for
one appended relative path. The margin is a fixed 128 bytes and is not
configurable. An append that overflows the buffer is the same loud failure as
D6's run-time case, never a truncation. Three upstream spellings
therefore compile unchanged:

- `std::string dir = get_package_share_directory("p");`
- `get_package_share_directory("p") + "/config/x.yaml"`
- `YAML::LoadFile(dir + "/x.yaml")`

**Exceptions.** `PackageNotFoundError` is always declared, so an upstream
`catch (const ament_index_cpp::PackageNotFoundError&)` compiles everywhere. It
derives from `std::out_of_range` when `<stdexcept>` passes both probes
(`__STDC_HOSTED__` and `__has_include`, the CLAUDE.md rule). Otherwise it is a
plain class with `package_name()`. It is thrown only when `__cpp_exceptions` is
defined. On other targets, D6's run-time failure applies.

**Allocation.** No call allocates. The views point into read-only data, so every
lookup is RT-safe at any time. Opening the file is not: that is the libc's
`FILE` and stays setup-only under RFC-0160's allocation rule.

## D2 — One virtual prefix per image, resolved at run time; the index is a generated table

**The prefix.** An image has one install prefix, as a merged colcon install has:

- `get_package_prefix(p)` is `<prefix>` for every indexed `p`;
- `get_package_share_directory(p)` is `<prefix>/share/p`;
- `get_search_paths()` is `{<prefix>}`.

The prefix is decided at run time, which is the asset-manager property the user
asked for. D5 says what it is on each platform. A caller that hard-codes a path
instead of asking is already non-portable on ROS, and it is not supported here.

**The index.** It is a `const` table generated into the entry TU, next to the
launch-remap, companion and QoS tables the entry packs already emit
(`codegen/entry/packs/entry/shared/*.jinja`). It lists every package in the
image's `package.xml` closure, which has two parts:

- **Workspace packages.** These are the ones `image_closure_tables`
  (`nros-cli-core/src/cmd/build.rs:7708`) already walks.
- **Declared external dependencies.** These are named in a closure package's
  `<depend>`, `<exec_depend>` or `<build_export_depend>` but resolved from the
  ament prefix, first entry wins (issue 1781). Today's walk drops them. They are
  indexed, so a lookup of one succeeds, but their files are not bundled unless
  D3's subset names them.

The closure is currently available to cmake only as an `add_subdirectory` list.
W2 emits it as a data file, `<build>/nros/assets/<entry>/closure.json`, beside
the sizing descriptor. The entry codegen and D3's bundler both read that file.
Neither re-derives the closure (the "one input, two derivations" class, issue
1025).

**`get_resources(type)`: point (c).** It lists only resources of this image's
closure, which is the right meaning for an image. The `packages` type is
synthesised from the index. Every other type comes from marker files a closure
package installs under `share/ament_index/resource_index/<type>/<name>`. D3
already captures those markers, because they are `share/` installs. Nothing
needs its own registry. The surface gains `ament_index_register_resource`, which
writes exactly such a marker through `install()` as upstream's does. This RFC
does not make `pluginlib` or `class_loader` load anything: that question (#8008
survey question 2) is still with the user.

## D3 — The bundled set is what each package installs to `share/`: point (a)

**Source of truth.** The files are what colcon would put in `share/<pkg>`. That
is each closure package's own `install(FILES|DIRECTORY|PROGRAMS …
DESTINATION share/…)` rules, evaluated by CMake itself. There is no new hand
list and no pattern-matching over CMake sources.

**Mechanism.** After configure, CMake has already written each package
directory's `cmake_install.cmake`, in which every `install()` rule is a
`file(INSTALL DESTINATION … FILES …)` call with resolved absolute sources. A
bundling step runs each closure package's `cmake_install.cmake` in script mode
(`cmake -P`) under a wrapper with two jobs:

- it sets `CMAKE_INSTALL_PREFIX` to a per-entry staging dir
  (`<build>/nros/assets/<entry>/stage`);
- it overrides `file()` so that only `INSTALL` calls whose destination lies under
  `share/` are forwarded, through `_file`. Every other call is dropped, so
  library and executable installs neither run nor need built targets.

The override lives in nano-ros's own wrapper script, never in a user project,
so no user `install()` or `file()` is shadowed.

- **Files generated at build time.** If a `share/` install names a file produced
  at build time, the bundling step depends on that package's targets. The image
  link depends on the bundle, which depends on the package targets: no cycle.
- **Added.** `package.xml`, which ament installs to `share/<pkg>` and which code
  occasionally reads.
- **Excluded.** The build-system-only parts of a real ament install:
  `share/<pkg>/cmake/`, `environment/`, `hook/`, `local_setup.*` and
  `package.{bash,sh,zsh,dsv,ps1}`. nano-ros's surface does not generate them
  anyway, so this only guards against a package that installs them by hand.
- **`ament_auto_package(INSTALL_TO_SHARE dirs)`.** It stops being ignored and
  emits the `install(DIRECTORY … DESTINATION share/${PROJECT_NAME})` that
  `ament_cmake_auto` emits. It is then derived like any other rule.

**Size.** Every build prints the bundled bytes per package and in total. It also
records them in the sizing descriptor, so a before/after comparison is
available. When the board states a flash budget, a bundle larger than that
budget is refused at build time, and the refusal names the bundled size and the
budget. The link is not left to report it. If the derived set is too large, `[image.<id>.assets]` in
`system.toml` narrows it:

```toml
[image.ecu.assets]
autoware_utils_system = ["config/*.yaml"]   # globs relative to share/<pkg>
some_external_pkg     = ["params/default.yaml"]  # the only way an external package's files are bundled
```

A workspace package that the table does not name keeps its whole derived set. A
glob that matches nothing is refused at build time, naming the glob. A subset
can only **narrow** what the install rules give. It can never add a file the
package does not install, because that would make the image differ from what
ROS ships for the same package.

## D4 — One store, one reader

- **The store.** The staged tree is emitted as one generated C TU holding:
  - a sorted path table (path, offset, length);
  - a byte blob (`const`, linked into read-only data).

  It is a generated C array, not `.incbin` or an `objcopy` step, so every
  toolchain and all three build roads (canonical-build-path.md) carry it
  unchanged. No such embed exists in the tree today, so this is the first.
  Nothing here is raw bytes a build script hand-carries.
- **Images that bundle nothing.** An image whose closure bundles no file gets no
  store TU and no reader.
- **The reader.** It is a small freestanding library, `nros-assets`: a `no_std`
  Rust crate with a C ABI, in line with the runtime core. It offers:
  - `open`, `read`, `seek`, `fstat`, `close` over the store, by path relative to
    the prefix;
  - a directory listing, which backs `get_resources` and the adapters'
    `readdir`.

  The reader does no allocation. An open file is an index plus a cursor in a
  fixed table, sized from the image's declared open-file count with a default
  of 4.

## D5 — How `fopen` reaches the store: point (b)

The file open cannot be one shim everywhere, because the thing callers invoke
differs by platform:

- **Zephyr and NuttX.** The libc's `open` already goes through the OS's VFS.
  Zephyr's picolibc routes `fopen` to `fs_open`, and that is why Cyclone's
  `/proc/self/cmdline` read had to be replaced
  (`zephyr/cyclonedds-zephyr/process_zephyr.c:7-10`). A libc-level shim there
  would take over the OS's own files.
- **POSIX.** glibc's `fopen` is called from inside `libstdc++.so`. A link-time
  `--wrap` never reaches that call.

So "one mechanism" is held where it matters:

- one store format, one reader, one generated index;
- one rule for when the store becomes visible: **at the first `ament_index_cpp`
  call**, because every virtual path comes out of such a call. An image that
  never calls the API pays nothing at run time.

Only the last step, which makes the reader answer `fopen`, follows each
platform's own idiom:

| platform | prefix | how `fopen(<prefix>/…)` reaches the reader |
| --- | --- | --- |
| Zephyr | `/nros` | `fs_register` a read-only file-system type backed by the reader, then `fs_mount` it at `/nros`. This is the OS's documented extension point, and other mounts (littlefs, settings) are untouched. |
| NuttX | `/nros` | The same reader, registered as a NuttX mountpoint type, then `mount` at `/nros`. NuttX's out-of-tree file-system types need one entry in its `fs_mount` table, so this is one commit on nano-ros's NuttX patch line. |
| FreeRTOS, ThreadX, bare metal (newlib or picolibc, no VFS) | `/nros` | nano-ros's board glue defines `_open`, `_read`, `_lseek`, `_fstat` and `_close`. Paths under `/nros` go to the reader. Any other path returns `ENOENT`, exactly what these boards return today, since no `_open` is retargeted anywhere. |
| POSIX (native) | `$XDG_RUNTIME_DIR/nros-assets/<store-hash>`, else `$TMPDIR/…` | On first lookup the store is written out once, read-only (`0555`/`0444`), into a content-addressed directory. Later runs of the same image reuse it. No privilege is needed, and a copied-out binary still works. With neither `XDG_RUNTIME_DIR` set nor a writable `TMPDIR`, the first lookup is refused through D6's run-time failure, naming both variables. There is no next-to-binary fallback. |

**NuttX alternative considered.** A generated ROMFS image mounted through
`romdisk_register` (`CONFIG_FS_ROMFS=y` is already on in the QEMU defconfig)
would avoid the patch. It would also add a second store format with its own
generator. It is rejected unless W6 measures the mountpoint route as
impractical. If it is, the ROMFS image is generated from the same staging
directory, so D3 is unchanged.

**ChibiOS.** Boards list `fopen`, `fread`, `read` and `lseek` as
`forbidden_symbols` (e.g. `nros-board-nucleo-h753zi-chibios/nros-board.toml:106-115`).
An image there whose code opens a bundled file is refused by that existing gate,
naming the symbol. Lifting the ban belongs with RFC-0160's ChibiOS work, not
here. The index lookups alone link fine, because they never call the libc.

## D6 — Refusals: build time where visible, loud at run time otherwise: point (d)

**At build time.** This is a scan of each closure package's C/C++ sources. It
runs in the same step that emits D2's index:

1. **An undeclared package is refused.** The first argument of any of the seven
   entry points is checked when it is a string literal. If the package is not in
   the image's closure, the refusal names the package, the call site
   (`file:line`) and the fix (`add <depend>pkg</depend> to <package>/package.xml`).
   This is the user's ruled user error.
2. **An unbundled literal path is refused.** This covers the one-expression form
   `get_package_share_directory("p") + "/rel/path"`, with the relative path a
   string literal. If `share/p/rel/path` is not in the bundled set, the refusal
   names the path and whether a subset (D3) or a missing `install()` rule
   dropped it.
3. **Launch and parameter files.** `$(find-pkg-share p)` in launch and parameter
   files is already resolved at build time by the launch resolver and baked into
   the entry, so it needs no new check.

The scan is deliberately literal-only. A name or path built at run time is not
guessed at: it falls to the run-time rule.

**At run time.**

- **An unknown package.** The call throws `PackageNotFoundError` when exceptions
  are enabled. Otherwise it takes the image's fatal path: an `nros_log` error
  naming the package, then the boot halt of `NanoRosEntityInventory.cmake`. An
  upstream call has no error return to carry it, so this is the loud form.
- **A file under the prefix that the store does not hold.** The open fails with
  `ENOENT`, and the first such failure per path logs one `nros_log` error naming
  the path and the `[image.<id>.assets]` key that would bundle it. **Never a
  zero-length success.** The reader has no empty-file fallback, and a test pins
  that.
- **Paths outside the prefix.** They are untouched and keep the platform's own
  behaviour.

## Work items (sub-issues of #8284 once accepted)

- **W1 — Headers, find module and tests.**
  - The headers and the target in the new nros-ament-index-cpp directory, D1.
  - The find module creates the target.
  - Upstream call-site compile tests (gcc and clang, `-nostdinc++`) and a
    known-answer test in `just check cpp-runtime` against a fixed table
    (RFC-0156 D7).
- **W2 — Closure file and index table.**
  - The closure emitted as `closure.json`, including declared external
    dependencies.
  - The index table in the entry TU.
  - `get_packages_with_prefixes` and `get_search_paths` working on every road.
- **W3 — Bundling.**
  - The `install()` derivation (D3).
  - `INSTALL_TO_SHARE` honoured.
  - `ament_index_register_resource` added.
  - The size report and the descriptor field.
  - The `[image.<id>.assets]` subset.
- **W4 — Store, reader and POSIX.**
  - The store TU and the `nros-assets` reader (D4).
  - POSIX materialisation.
  - A test that an unbundled path is `ENOENT` with the log line, never empty.
- **W5 — Zephyr.** The `fs_register` plus `fs_mount` adapter. Acceptance:
  `fopen` of a bundled YAML file on `native_sim` and `mps2/an385`.
- **W6 — NuttX.** The mountpoint adapter on the NuttX patch line, or the
  measured ROMFS fallback (D5).
- **W7 — FreeRTOS, ThreadX and bare boards.** The syscall retarget. Acceptance on
  one QEMU board of each.
- **W8 — Build-time scan (D6).** A negative fixture (`*-verdict` row, issue 1620)
  for each refusal.
- **W9 — Acceptance.** `autoware_utils_system` builds and reads its file on
  POSIX and one board, and #8176 §3 closes.

W1–W4 and W8 are the POSIX-complete slice. W5–W7 each stand alone after W4.

## Resolved questions

The user ruled all three on 2027-01-02.

1. **POSIX materialisation location.** A deployment with neither
   `XDG_RUNTIME_DIR` nor a writable `TMPDIR` is refused on the first lookup.
   There is no build-time opt-out that resolves the prefix next to the binary,
   for now (D5).
2. **Board flash budget.** A bundle over a board's stated flash budget is
   refused at build time, and the refusal names the size (D3).
3. **`SharePath` margin.** It stays a fixed 128 bytes, with the loud failure on
   overflow. There is no knob (D1).

## Alternatives rejected

- **A hand-written asset list per package.** It drifts from what the package
  installs on ROS, and the user asked for the install rules first.
- **The build's staging directory as the POSIX prefix.** It is simpler, but the
  binary then works only on the machine that built it.
- **One libc-level shim on every platform.** D5 explains why it cannot reach
  `fopen` on Zephyr, NuttX or glibc.
- **A separate refusal switch for the undeclared-package error.** The ruling
  makes that case a user error, so it needs no switch.

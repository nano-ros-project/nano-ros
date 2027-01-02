---
rfc: 0164
title: "pluginlib and class_loader as a build-time plugin table"
status: Accepted
since: 2027-01
last-reviewed: 2027-01-02
tracked-by: ["#8297"]
amends: []
supersedes: []
superseded-by: null
---

# RFC-0164 — pluginlib and class_loader as a build-time plugin table

**Status:** Accepted 2027-01-02. The user settled the container question (D8)
and took the recommended answer to every other open question the same day (see
"Resolved questions"): the closure's plugins narrowed by an image subset, a
safety image only with every lookup name visible at build time, optional
declared plugin keys, C++ only, and `rcpputils` kept unported until a probe
re-run shows a subset would unblock something.

The user ruled on 2027-01-02, answering question 2 of the #8008 survey:

- **No run-time binary loading.** `dlopen` does not exist on most of the RTOS
  targets nano-ros builds for.
- **Choosing an implementation by name from configuration does apply.** It is
  resolved at build time, through a plugin table, for portability.

This RFC designs that table. Its aim is the same as RFC-0163's: a ported
package's source and CMakeLists compile unchanged. The only things that change
are *when* the set of implementations is fixed, and *where* the memory comes
from.

## Summary

A ROS package that uses plugins does two things:

- **It exports implementations.** A plugin package calls
  `pluginlib_export_plugin_description_file(<base_pkg> plugins.xml)` in CMake
  and `PLUGINLIB_EXPORT_CLASS(Derived, Base)` in C++.
- **It creates one by name.** A consumer constructs
  `pluginlib::ClassLoader<Base>("<base_pkg>", "<Base>")` and calls
  `createSharedInstance("<lookup name>")`. The name usually comes from a
  parameter.

On ROS, the consumer finds the description files through the ament index,
`dlopen`s the library a file names, and the library's static constructor
registers a factory. On an image, all of this moves to the build:

- **The declared set.** The build reads the description files the image's
  `package.xml` closure exports, through the ament resource markers RFC-0163
  already indexes (D1).
- **The linked set.** The build links every plugin the closure declares,
  narrowed by an image subset when one is given, and reports their size (D2).
- **Registration.** `PLUGINLIB_EXPORT_CLASS` defines a factory by explicit
  template specialization, which needs no static constructor. The build
  generates a table that names each factory, like the component factory
  nano-ros already uses (D3).
- **Lookup.** `ClassLoader<Base>` keeps upstream's names. A lookup searches the
  table; it never opens a file or a library (D4).
- **Memory.** An image with a heap allocates as upstream does. A static or
  safety image draws from a pool the build sizes, or the build refuses (D5).
- **Misses.** A name the build can see and that is not in the table is refused
  at build time, naming it. Any other miss raises upstream's exception, or fails
  loudly where exceptions are off (D6).

## Motivation / problem

- **Size.** `pluginlib` is the largest single ROS blocker in the Humble index
  survey (`docs/research/ros-index-humble-survey.md`): 521 packages reach it,
  254 of them directly. It covers all of ros2_control, image_transport, nav2
  and the rviz plugins.
- **Measured.** The #8008 build probe (`docs/research/ros-build-probe-humble.md`,
  tracked in #8175) stops at `class_loader` for 16 of the 50 most depended-on C++
  packages on FreeRTOS, through `console_bridge`. On posix it stops 14, through
  `rcpputils`.
- **Porting `class_loader` as-is is not enough.** #8175 notes that clearing
  both dependencies makes `class_loader` compile but does not make plugins work.
  Upstream loads plugins with `dlopen`, and registers them from a static
  constructor. nano-ros avoids both on an RTOS: CLAUDE.md's pitfall "No
  POSIX-style Rust ctor sections on Zephyr/native_sim/RTOS" is the same finding
  for Rust, and the linker drops an unreferenced registration object from a
  static library in any language.
- **Prior art in tree.** `rclcpp_components_register_node` and
  `RCLCPP_COMPONENTS_REGISTER_NODE` already compose nodes at build time. The
  macro defines an explicit specialization (`construct_static<NodeClass>`) in
  the component's own translation unit, and the generated entry declares the
  same specialization knowing only the class's name
  (`packages/api/nros-cpp/include/rclcpp_components/register_node_macro.hpp`).
  The linker joins the two, and the reference keeps the object. D3 reuses that
  pattern for every plugin base class.

## D1 — The source of truth is what the closure exports, through RFC-0163's index

On ROS 2 (measured on Humble's `pluginlib`), the export works like this:

- **The CMake call.** `pluginlib_export_plugin_description_file(<base_pkg>
  <file>)` installs `<file>` into `share/<pkg>/`.
- **The marker.** At `ament_package()` it registers the ament resource
  `<base_pkg>__pluginlib__plugin/<pkg>`. The marker's content is one
  `share/<pkg>/<file>` path per exported file.
- **The lookup.** `ClassLoader<Base>("<base_pkg>", ...)` reads every marker of
  that resource type, then parses each file it names.

The ROS 1 form, a `<export><base_pkg plugin="..."/></export>` entry in
`package.xml`, is not what ROS 2's `pluginlib` reads, so this RFC follows the
marker.

**Proposal.** The build reads exactly what upstream's loader reads:

- **Workspace packages.** nano-ros provides `pluginlib_export_plugin_description_file`.
  It installs the file and writes the marker through
  `ament_index_register_resource`, which is real since #8294 (RFC-0163 W3a). It
  also records `(base_pkg, pkg, file)` at configure time, so the table can be
  generated in the entry TU beside RFC-0163's index, with no build-time step.
- **Packages resolved from the ament prefix.** Their markers and files are read
  at configure time from the prefix that resolved them, the same way RFC-0163
  indexes those packages by name.

The description file's schema is parsed as upstream parses it:

- a `<library path="...">` root, or a `<class_libraries>` root holding several;
- one `<class>` per plugin, with `type`, `base_class_type`, an optional `name`
  (the lookup name; `type` when absent) and `<description>`.

**Closure rule.** A plugin package outside the image's `package.xml` closure is
not in the table, exactly as a package outside the closure is not in RFC-0163's
index. A consumer that names a plugin it does not declare a dependency on is a
user error. The build refuses it where the name is visible (D6), and the
refusal names the missing `<depend>`.

**`library path` is a CMake target.** Upstream treats it as a library file name
to `dlopen`. Here it names the target the plugin package built, and the entry
links that target. A `library path` that names no target in the tree is
refused at configure time, naming the file and the target.

## D2 — What gets linked, and what it costs

**Size report, either way.** The build lists each linked plugin class with its
library and base class, in `<build>/nros/plugins/<entry>/report.json` and on
the build's output. The bytes come from the link map, attributed per library,
beside the size report `nros build` already prints (RFC-0135 D8). Whichever
linked set is chosen, the report is how a user sees what plugins cost.

**Which set** was Q1. The options were:

- **(A) Every plugin the closure declares.** This is simplest, and it is what a
  ROS install offers at run time. The cost is a plugin no configuration selects.
  `--gc-sections` cannot drop it, because the table references it.
- **(B) Only plugins the image's configuration names.** The build already
  resolves the image's parameters and launch files into its SystemModel. But a
  plugin name is an ordinary string parameter, with no marker saying it is one
  (nav2's `planner_plugins: ["GridBased"]` and then `GridBased.plugin:
  "nav2_navfn_planner/NavfnPlanner"` is a two-level indirection). Finding the
  names would mean matching every string parameter value against the table's
  lookup names. That is sound as a filter (a value not in the table cannot
  select anything), but it misses a name built at run time from pieces.
- **(C) (A) by default, narrowed by an image subset**, e.g.
  `[image.<id>.plugins] only = ["nav2_navfn_planner/NavfnPlanner"]`. This is
  the same shape as RFC-0163's asset subset (W3b). A name outside the subset
  fails like any miss (D6).

**Decision (Q1): (C), with (B) as a build-time *report*.** The build lists
which table entries no parameter value matches, as candidates for the subset,
but does not drop them by itself. A guess that drops a plugin becomes a
run-time failure on the board, and that is the failure this design exists to
move to build time.

## D3 — Registration is an explicit specialization named by a generated table

**The macro.** `PLUGINLIB_EXPORT_CLASS(Derived, Base)` and
`CLASS_LOADER_REGISTER_CLASS(Derived, Base)` expand to explicit specializations
of two function templates, defined in the plugin's own translation unit, where
`Derived` is complete:

```cpp
namespace nros_plugin_detail {
template <typename D, typename B> B* construct(void* storage); // placement into storage
template <typename D, typename B> B* create();                 // heap, where the image has one
template <typename D> constexpr PluginLayout layout();         // sizeof/alignof, for D5
}
```

**The table.** It is generated into the entry TU. For each linked plugin it
holds the lookup name, the `type` and `base_class_type` strings, the package,
the description, and pointers to the specializations:

- The entry forward-declares `Derived` and `Base` from the `type` and
  `base_class_type` strings in the description file, and declares the same
  specializations.
- The linker joins the declaration to the definition, and the reference keeps
  the plugin's object in its static library.
- No static constructor runs, and nothing depends on link order or on a
  `KEEP()` section.

**Refusals this form implies.** A `type` that cannot be forward-declared from
its string is refused at configure time, naming the file and the class. That
covers a class template specialization, a nested class, or a type in an inline
namespace the string does not spell. Today's component factory has the same
limit. **Decision (Q2):** refuse such a plugin now. An opt-in one-line
registration header that the entry includes is added only when a ported package
needs one.

**A missing macro** is a link error on `nros_plugin_detail::construct<Derived,
Base>`, as a missing `RCLCPP_COMPONENTS_REGISTER_NODE` is today. W4's
build-time check turns it into a refusal that names the class and the
description file, before the link.

**Duplicate lookup names** for one base class are refused at configure time,
naming both files. Upstream's behaviour there depends on load order.

## D4 — The API keeps upstream's names

`<pluginlib/class_loader.hpp>`, `<pluginlib/class_list_macros.hpp>`,
`<pluginlib/exceptions.hpp>`, and the `class_loader` headers a plugin package
includes (`<class_loader/class_loader.hpp>`, `<class_loader/register_macro.hpp>`,
`<class_loader/multi_library_class_loader.hpp>`) are provided under upstream's
names. The layout is RFC-0156's: an `UPSTREAM.toml` records the Humble version,
and carried files keep their hashes.

`pluginlib::ClassLoader<T>`:

| upstream member | here |
|---|---|
| `ClassLoader(package, base_class, attrib_name = "plugin", plugin_xml_paths = {})` | Selects the table rows whose `base_pkg` is `package` and whose `base_class_type` is `base_class`. A non-default `attrib_name`, or any `plugin_xml_paths`, is refused at build time where literal, and at run time otherwise: there are no files to read. |
| `createSharedInstance(name)` | A table factory into a `std::shared_ptr<T>` (D5). |
| `createUniqueInstance(name)` | A table factory into upstream's `UniquePtr<T>` (D5). |
| `createUnmanagedInstance(name)` | A heap factory; refused in an image without a heap (D5). |
| `getDeclaredClasses()`, `isClassAvailable(name)`, `getName`, `getClassType`, `getClassDescription`, `getClassPackage`, `getBaseClassType` | Answered from the table. |
| `getClassLibraryPath(name)`, `getPluginManifestPath(name)`, `getPluginXmlPaths()` | The library's target name and the file's virtual share path (RFC-0163 D2). No call opens either. |
| `isClassLoaded(name)`, `loadLibraryForClass(name)` | Always loaded. `loadLibraryForClass` checks only that the name is in the table, and raises upstream's exception if not. |
| `unloadLibraryForClass(name)`, `refreshDeclaredClasses()` | Documented no-ops. Unload returns the count upstream would, and nothing is unloaded. |
| `getRegisteredLibraries()` | The linked libraries' target names. |

**Return types.** Calls returning `std::string`, `std::vector` or `std::map`
upstream keep those types where the surface has them. They allocate at the
call, which the std::vector rule allows at setup and not in a callback. A
freestanding view form, following RFC-0163 D1's pattern (a view that converts
to the upstream type), is not added. **Decision (Q3):** these are setup-time
calls, so upstream's types serve. A view form is revisited only if a safety
image needs one of these calls.

**The `class_loader` layer** (`ClassLoader`, `MultiLibraryClassLoader`,
`createInstance<Base>(class_name)`, `getAvailableClasses<Base>()`) is answered
from the same table, keyed by class name rather than lookup name.

**Exceptions.** They are upstream's classes with upstream's messages. For an
unknown lookup name, that is `LibraryLoadException`: "According to the loaded
plugin descriptions the class <name> with base class type <base> does not
exist. Declared types are <list>". They are thrown only where exceptions are
enabled. Otherwise the same message takes the image's fatal path,
`nros_platform_panic`, as RFC-0163 does.

**Thread safety.** The table is `const`, so lookups need no lock. A pool
slot's claim (D5) is an atomic operation.

## D5 — Memory

A factory constructs a `Derived`. Where the bytes come from depends on the
image:

- **An image with a heap** (`alloc`). `create<D,B>()` uses `new`, as upstream
  does. `createSharedInstance` wraps it in a `shared_ptr`, whose control block
  also allocates, and `createUnmanagedInstance` returns the raw pointer.
  Allocation happens at the call. ROS code creates plugins in `configure` or
  `on_configure`, which is setup, so the std::vector rule (allocate at setup
  only) already covers it. A plugin created in a callback is reported by the
  real-time lint that covers other allocations there.
- **A static-memory image** (no heap). Each linked plugin class gets a pool of
  `count` slots. Each slot is `sizeof(Derived)` at `alignof(Derived)` in
  `.bss`, placed by `construct<D,B>(storage)`, the way today's component factory
  places a node.
  - `count` defaults to 1 per class, and the image states more in
    `[image.<id>.plugins] count = { "<lookup name>" = n }`.
  - `createUniqueInstance` returns a `UniquePtr<T>` whose deleter destroys the
    object and frees the slot.
  - `createSharedInstance` uses `std::allocate_shared` over the slot, where the
    surface has `shared_ptr`, so the control block lives in the slot too. The
    slot size is then the control block plus the object, taken from the
    specialization's `layout()`.
  - A claim past `count` fails loudly at run time (D6), naming the class and
    the count.
- **A safety image.** The pool is the only form, and `createUnmanagedInstance`
  is refused at build time. The pool sizes are part of the image's sizing
  descriptor (RFC-0100), so they are stated, not guessed.

**Decision (Q4): a safety image may use plugins only when every lookup name is
visible at build time**, either as a literal at the call site or as the value
of a declared plugin key (D6). A lookup whose name the build cannot see is
refused at build time in a safety image, naming the call site. A safety image
is meant to have a fixed, analysable configuration, and a plugin chosen by an
unchecked name breaks that even if the pool keeps it memory-safe.

## D6 — Misses: at build time where visible, loudly at run time otherwise

**Refused at build time, naming the name and the file and line:**

- a literal lookup name in a `createSharedInstance`, `createUniqueInstance`,
  `createUnmanagedInstance` or `createInstance` call that is not in the linked
  table;
- a string parameter value, in the image's resolved SystemModel, under a key
  the image declares as a plugin key. **Decision (Q5):** the declaration exists
  and is optional: `[image.<id>.plugins] keys = ["*.plugin", "planner_plugins"]`,
  glob patterns over parameter names. Without it, such values are checked only
  at run time, except in a safety image (D5).

The scan shares RFC-0163 W8's machinery. It reads the same call sites, with a
different set of names.

**At run time:** upstream's exception, or the fatal path where exceptions are
off. A pool claim past its count is treated the same way. A miss never returns
a null pointer.

## D7 — Timing analysis

A plugin is not an entity of its own. It is code the owning node calls, and it
reaches the contract the way any of that node's code does:

- **Callback cost.** The cost of a callback that calls into a plugin includes
  the plugin's code. It is measured or stated on the node's callback, as it
  would be for a library call. Nothing in RFC-0108's callback record changes.
- **Entities a plugin creates.** A plugin that creates timers or subscriptions
  on the node handle it is given (nav2's and ros2_control's pattern) creates
  them on the node. The metadata probe runs the node's setup with the image's
  parameters, so those entities appear in the node's sidecar like any other.
  This depends on the probe selecting the same plugin the image will, which the
  build-time table makes deterministic.
- **The certificate.** The linked table (lookup names, classes, libraries and
  pool counts) joins the inputs the certificate covers. An image whose plugin
  set changes is a different image to the analysis.

This RFC adds no new analysis. It keeps plugins from becoming an opening the
analysis cannot see into, which is what run-time loading would be.

## D8 — A component container is a build-time group, not a loader

On Linux, a component container (`rclcpp_components`' `ComponentManager`,
started as `component_container`) exists because of the process boundary. One
process hosts several nodes so they share an address space and a transport,
and its `load_node` service `dlopen`s each class into it at run time. An RTOS
image has no such boundary. The whole launch becomes a set of tasks in one
image, and nano-ros's node API already treats each node as a component the
build composes.

**Decision (the user's direction, 2027-01-02).** A container is not ported as a
run-time loader. It becomes what it means on an RTOS: a group of the nodes the
launch file places in it, composed at build time. The planner already does
this: it records a `<node_container>`'s composable children under the
container's instance (`plan.rs`/`planner.rs`, Phase 211.B). So:

- **`<node_container>` and `<composable_node>`** in a launch file compose their
  children into the image at build time, as today. The container's stock
  executable (`rclcpp_components::component_container`) is not built or run.
- **`<load_composable_node>`** into a container the launch file names is the
  same composition, resolved at build time.
- **`RCLCPP_COMPONENTS_REGISTER_NODE` and `rclcpp_components_register_node(s)`**
  stay the build-time registration they are. The plugin table does not carry
  components: they are reached by the launch file, not by a name looked up at
  run time.
- **A run-time `load_node` / `unload_node` call**, from `ros2 component load` or
  a hand-written manager, is not served. An image offers no `ComponentManager`
  services. A package that constructs `rclcpp_components::ComponentManager`
  itself is refused at build time, naming the class. Composing at build time
  through the launch file is the replacement.

Whether the group carries any scheduling meaning, such as one executor or tier
per container, is left to the placement rules (RFC-0079). This RFC adds none.

## D9 — Languages

**C++ only, for now.** Upstream's plugins are C++, and every package the survey
counts is C++.

A Rust equivalent would mean choosing a trait implementation by name from
configuration: a `#[nros::plugin(Base)]` attribute and a table generated by
`nros::main!`. The usual Rust crates for this (`inventory`, `linkme`) rely on
the same static-constructor or link-section tricks D3 avoids. Rust components are already chosen by name, at
build time, through `nros::main!` and the launch file. **Decision (Q7):** no
Rust plugin table for now. It is new design with no user yet, and it is
revisited when a Rust port asks for one.

## D10 — What `class_loader` needs: `console_bridge` and `rcpputils`

**`console_bridge`.** `class_loader` logs through it, and it is the first
FreeRTOS blocker for 16 packages (#8175).

**Proposal.** Port `console_bridge`'s header API onto `nros_log`: the
`CONSOLE_BRIDGE_logError`/`Warn`/`Inform`/`Debug` macros, `console_bridge::log`,
and the level setters. It is a small port, and since `class_loader` here is
nano-ros's own, the table does not need it. It is included because packages
also call it directly.

**`rcpputils`.** The earlier user ruling stands: `rcpputils` is not ported. Two
facts bear on it:

- **The plugin path does not need it.** This `class_loader` is nano-ros's own,
  not upstream's, so it does not depend on `rcpputils`. The 14 posix packages
  that met `rcpputils` only through `class_loader` would no longer meet it
  there.
- **Some packages still would.** 3 name it directly (`cv_bridge`,
  `realtime_tools`, `camera_info_manager`), and 3 reach it through
  `backward_ros` (#8175).

**Decision (Q8): keep the ruling for now, and decide on evidence.** Once this
RFC's `class_loader` lands, re-run the #8008 build probe. If `realtime_tools`
and `camera_info_manager` then stop only at `rcpputils`, port the named
subset: the header-only helpers (`split`, `join`, `find_and_replace`,
`scope_exit`, `pointer_traits`, `asserts`, `endian`, `tl_expected`), with the
OS-bound ones (`filesystem_helper`, `shared_library`, `find_library`,
`process`, `env`, `get_env`) refused by name. If they stop at something else
as well, the subset buys nothing yet. `backward_ros` (MoveIt) is not a reason
on its own. **Boost** is out of scope;
it is taken piece by piece from the survey.

## Work items (sub-issues of #8297)

| | item | acceptance |
|---|---|---|
| W1 | Headers: `pluginlib`, `class_loader`, the export macros (D3, D4), freestanding probes | Upstream call sites compile unchanged, and a known-answer run covers create, lookup and misses, with exceptions and with `-fno-exceptions` |
| W2 | `pluginlib_export_plugin_description_file`; the description-file parser; the configure-time record for workspace and prefix packages (D1) | A probe package's plugins appear in the table; an unknown `library path`, a duplicate name and an undeclarable `type` are refused |
| W3 | The table generator in the entry TU and the metadata probe; the size report (D2, D3) | A native image creates a plugin chosen by a parameter; `report.json` lists it with its bytes |
| W4 | Pools and the static and safety forms (D5); sizing descriptor fields | A no-heap image creates `count` instances, the next claim fails loudly, and the descriptor states the pool |
| W5 | The build-time miss scan (D6), sharing RFC-0163 W8 | A literal undeclared name is refused, naming file and line |
| W6 | Containers as build-time groups (D8): the `ComponentManager` refusal | A launch file with a `<node_container>` composes its children; a package constructing `ComponentManager` is refused, naming it |
| W7 | `console_bridge` onto `nros_log` (D10) | The #8008 probe re-run moves the 16 FreeRTOS packages past `console_bridge` |
| W8 | Acceptance: one survey package that uses plugins, built and run on a board | For example `image_transport`'s raw transport, or a ros2_control mock hardware plugin, on native and on one RTOS |
| W9 | Re-run the #8008 build probe; decide Q8's `rcpputils` subset on its result (D10) | The probe report names what `realtime_tools` and `camera_info_manager` stop at |

## Resolved questions

All answered 2027-01-02.

- **Q1 (D2), the linked set:** every plugin the closure declares, narrowed by
  `[image.<id>.plugins] only = [...]` when given. The build reports the entries
  no parameter value names, as candidates for the subset, and never drops one
  by itself.
- **Q2 (D3), a `type` that cannot be forward-declared:** refused at configure
  time. A registration header is added only when a ported package needs it.
- **Q3 (D4), freestanding views for the query calls:** not added. Upstream's
  `std` return types are used, at setup.
- **Q4 (D5), safety images:** plugins are allowed only when every lookup name is
  visible at build time (a literal, or a declared plugin key's value).
- **Q5 (D6), declared plugin keys:** yes, optional,
  `[image.<id>.plugins] keys = [...]`.
- **Q6 (D8), components:** a container is a build-time group, not a run-time
  loader. This was the user's direction.
- **Q7 (D9), Rust:** C++ only for now.
- **Q8 (D10), `rcpputils`:** the ruling stands. Re-run the build probe after the
  `class_loader` lands, and port the named header-only subset only if it would
  unblock packages.

## Alternatives rejected

- **Run-time loading with `dlopen`.** Ruled out by the user: most RTOS targets
  have no dynamic loader.
- **Upstream's static-constructor registration, kept alive by
  `--whole-archive` or a `KEEP()` section.** It depends on a C++ runtime that
  runs constructors before `main`, which freestanding images do not all have. It
  also depends on linker flags that every board and every build road (cmake,
  west, cargo) would have to carry. CLAUDE.md records the same failure for Rust
  ctor sections.
- **A hand-written registration table per image.** It works, but it breaks the
  rule that upstream code compiles unchanged, and it duplicates what the
  description files already state.
- **Parsing the description files at run time from the RFC-0163 store.** It
  keeps upstream's loader code closer. But it still needs every factory linked,
  which is the table anyway, and it moves every miss to run time.

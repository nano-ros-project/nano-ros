---
rfc: 0160
title: "Freestanding node-interface views, parameter clients and set-parameter callbacks"
status: Draft
since: 2026-12
last-reviewed: 2026-12
tracked-by: ["#7745"]
amends: [0096, 0089]
supersedes: []
superseded-by: null
---

# RFC-0160 — Freestanding node-interface views, parameter clients and set-parameter callbacks

**Status:** Draft (2026-12-25). Work: #7745. Opened on a user ruling: reopen three rclcpp
surfaces the API parity ledger had declined, and design them for an RTOS. A
second ruling the same day fixed the frame: **freestanding C++ only, with no
hosted/non-hosted distinction; the same design on every platform, Linux
included.** That ruling restates RFC-0096's decision. This RFC applies it to
three surfaces that RFC-0096 never reached.

## Summary

Three upstream rclcpp surfaces are absent or hosted-only today:

1. the `get_node_topics_interface()` / `get_node_timers_interface()` /
   `get_node_services_interface()` slices, which generic helper libraries take
   instead of a node;
2. `rclcpp::AsyncParametersClient` and `rclcpp::SyncParametersClient`, the
   client half of the parameter services;
3. the set-parameter callbacks: `add_on_set_parameters_callback` (Humble), plus
   `add_pre_set_parameters_callback` and `add_post_set_parameters_callback`
   (Jazzy).

All three rest on one missing piece: a freestanding `rclcpp::Parameter`. Today
`Parameter::get_name()`, `as_string()` and every `as_*_array()` exist only under
`NROS_CPP_STD`. An on-set callback that cannot ask a parameter its name cannot
do anything useful, so that piece comes first, as D0.

Every decision below follows one rule. **The API names no `std` type. It works
in fixed storage. Where ported code spells a `std` type, deduction (not a gate)
lets that spelling bind wherever the toolchain has the type.** This is
RFC-0096 D8's move, carried from parameters into return values and callback
arguments.

## Usage evidence

Counted over the Humble branches of Nav2, ros2_controllers, geometry2 and
Autoware (survey of 2026-12-25):

| surface | use | where |
| --- | --- | --- |
| interface slices | 71 `get_node_topics_interface`, 59 `get_node_services_interface`, 6 `get_node_timers_interface` | Mostly `tf2_ros::CreateTimerROS` (base + timers handed to `rclcpp::create_timer(base, timers, clock, period, cb, group)`). A few `topics->resolve_topic_name(...)`. Two `services->add_client/add_service`. |
| `AsyncParametersClient` | 56 uses, one project | Nav2, and only in tests. Production code uses `SyncParametersClient` for a one-shot remote read at boot (Autoware's `wait_for_param`). |
| `add_on_set_parameters_callback` | ~85 sites, 1–8 per node | Almost all cache a new value into a member. 183 Autoware files spell `std::vector<rclcpp::Parameter>`. |
| pre/post-set callbacks | 29 uses | Jazzy only. Absent from Humble entirely. |

## D0 — `rclcpp::Parameter` is freestanding, and its accessors return views

`Parameter` and `ParameterValue` lose their `NROS_CPP_STD` blocks. The accessors
keep upstream's names and return fixed-storage views:

| accessor | returns | the view offers |
| --- | --- | --- |
| `get_name()` | `rclcpp::ParameterName` | `c_str()`, `size()`, `==`/`!=` against anything with `c_str()` or a `const char*` |
| `as_string()` | `rclcpp::ParameterString` | same as above |
| `as_bool_array()`, `as_integer_array()`, `as_double_array()`, `as_byte_array()` | `rclcpp::ParameterArray<T>` | `size()`, `empty()`, `operator[]`, `data()`, `begin()`/`end()` |
| `as_string_array()` | `rclcpp::ParameterArray<ParameterString>` | as above |

**Interop by deduction, not by gate.** Each view carries one constrained
conversion template:

```cpp
// names no std type; binds std::string where <string> exists
template <typename S, typename = decltype(S(static_cast<const char*>(nullptr), ::size_t{}))>
operator S() const { return S(c_str(), size()); }
// ParameterArray<T>: binds std::vector<T> (any range-constructible container)
template <typename C, typename = decltype(C(static_cast<const T*>(nullptr), static_cast<const T*>(nullptr)))>
operator C() const { return C(begin(), end()); }
```

So `std::string s = p.as_string();` and `std::vector<double> v =
p.as_double_array();` compile unchanged on any toolchain that has those types.
`auto& v = p.as_double_array();`, `p.get_name() == "gain"` and range-for compile
everywhere. The signature is the same on every target. Only the user's own
choice of type decides whether a `std` container gets built.

**Storage.** A `Parameter` owns its value in a fixed inline buffer. The store
already bounds every slot it holds, so the buffer is sized to the store's
largest slot, which the build knows. A `Parameter` handed to a callback is the
same type. It borrows nothing, so keeping one past the call is safe.

This absorbs step 1 of GitHub #7743 (retiring the hosted parameter pieces) for
`Parameter`, `ParameterValue`, `NodeParametersInterface` and the on-set
callback. #7743 keeps everything else.

## D1 — The topics, timers, services and parameters slices are `NodeInterfaceHandle`s

The existing non-owning `node_interfaces::NodeInterfaceHandle<Tag>` (base,
clock, graph, logging, waitables) gains four tags:

| slice | members provided | disposition |
| --- | --- | --- |
| `NodeTopicsInterface` | `resolve_topic_name(name, only_expand = false)`, which returns `rclcpp::ResolvedName` (a fixed view, as in D0, sized to the image's topic-name bound); `get_node_base_interface()` | ADOPT-BOUNDED |
| `NodeTimersInterface` | used only through `rclcpp::create_timer` (below) | ADOPT-BOUNDED |
| `NodeServicesInterface` | the name exists; `add_client` / `add_service` are dependent `static_assert`s. Entities are created through the node, never handed in. | REFUSE-LOUD |
| `NodeParametersInterface` | `has_parameter`, `declare_parameter`, `get_parameter`, `get_parameter_overrides`, with deduced name parameters (RFC-0096 D8). It becomes freestanding; the hosted class goes. | ADOPT-BOUNDED |

`LifecycleNode` returns the same handles.

**`rclcpp::create_timer(base, timers, clock, period, callback, group = nullptr)`**
is a free function over the two handles. It creates the timer on the node the
handles name, through the same arena path `Node::create_timer` takes. The
callback is stored inline (`NROS_CPP_CALLBACK_CAPACITY`, RFC-0096 open question
1), and the timer counts against the image's declared timer pool. This is what
makes `tf2_ros::CreateTimerROS` compile unchanged.

`node_interfaces::NodeInterfaces<...>` (19 uses, Iron+) is out of scope and
keeps its ABSENT row.

## D2 — Parameter clients over the `rcl_interfaces` services, as raw CDR

`AsyncParametersClient(node, remote_node_name = "")` and
`SyncParametersClient(...)` are ordinary service clients. They speak
`rcl_interfaces/srv/{GetParameters, SetParameters, SetParametersAtomically,
ListParameters, DescribeParameters, GetParameterTypes}` to the remote node's
parameter server: six clients per remote node, created the way the server's six
services are (each type registered first, the parameter-services QoS profile).
They count against the image's client pool.

**Amended 2026-12-30 (GitHub #7786); accepted by the user 2026-12-30.** The
user accepted this design (the raw-CDR client and its one reply byte budget)
because it saves space and stays compliant with stock ROS 2 peers. This section
first said the clients are
built on the generated `rcl_interfaces` types, bounded by `nros-codegen.toml`
defaults. They are not, and the measurement is why. An uncapped
`rcl_interfaces` generates multi-megabyte bounds. Capped at the store's
defaults, one inline `Parameter` is 8,688 bytes, so a reply holding the RFC's
16 is about 139 KB, per client, before anything is received. Instead, nros-node
writes each request as raw CDR from borrowed names and values, and reads each
reply in the bytes it arrived in, through views. The server already writes the
same wire, and the client's tests run every request through the server's
handlers and compare against the generated types.

* **Storage.** One client holds ONE reply buffer, shared by its six services,
  of `NROS_PARAMS_CLIENT_REPLY_BYTES` (registry key
  `params.client_reply_bytes`, default 4096). A request is written into the
  same buffer before it is sent. A reply that does not fit is REFUSED, with a
  log line naming the knob and the size the reply needed. It is never
  truncated. The default is measured: the CDR size of each reply from stock
  ROS 2 Humble nodes, encapsulation header included, serialized with rclpy.
  The largest was 1,212 bytes, `describe_parameters` over all 15 parameters of
  `image_tools`' `cam2image` (its `get_parameters` reply: 896 bytes).
  `demo_nodes_cpp`'s `talker` and `turtlesim` stayed under 1,000 bytes for
  every service.
* **Declared, not derived.** An image turns the client on by declaring the
  capability `parameter_client` in `features`, which lowers to the
  `param-client` cargo feature on every road. It is not derived from the
  census: the census and the metadata probe build with the image's own
  features, so they cannot observe a client the feature has not compiled in.
  Without the declaration, `parameter_client.hpp` refuses at build time,
  naming it. It is not a stock node interface, because an rclcpp node creates
  no parameter client by default.
* **Bounds.** A request is bounded by the reply buffer it is written into, and
  its names by the store's parameter count.
* **Async.** `get_parameters(names, callback = {})` returns an
  `AsyncParametersClient::SharedFuture<ParameterList>`, the driven shared
  future a service client's `SharedFuture` already is. It exists where the
  toolchain has `std::shared_ptr`; elsewhere the class is declared and its
  constructor refuses at build time. One request per service is in flight at a
  time. `ParameterList` holds the
  reply's bytes (at most `NROS_PARAMS_CLIENT_REPLY_BYTES`) and the request's
  names, and hands out one D0 `Parameter` per element on access, with the same
  conversion template to `std::vector<Parameter>`. It is not a fixed-capacity
  array of `Parameter`s, which at 8,688 bytes each would cost what the
  generated types did. `names` is deduced: an initializer list of
  literals, an array, or any range of things with `c_str()`. The callback is an
  inline callable.
* **Sync.** `SyncParametersClient::get_parameters(names, timeout)` drives the
  node's executor until the reply arrives or the timeout expires. Called from
  inside a callback it cannot drive the executor. It returns an empty list and
  logs the refusal, never blocking. `wait_for_service(timeout)` and
  `has_parameter` follow the same rule.
* `set_parameters`, `set_parameters_atomically`, `list_parameters`,
  `get_parameter_types` and `describe_parameters` follow the same two shapes.
  `describe_parameters` returns a `ParameterDescriptorList`, whose elements
  carry upstream's member names and convert into
  `rcl_interfaces::msg::ParameterDescriptor` where that message exists.

The `REFUSE-LOUD` `SyncParametersClient` added for GitHub #6969 is replaced, not
extended.

## D3 — Set-parameter callbacks are inline callables over a parameter span

**On-set (Humble).**
`add_on_set_parameters_callback(F callback)` returns
`OnSetParametersCallbackHandle::SharedPtr`:

* **The callback** is stored inline in a registry slot. It is invoked with
  `const rclcpp::ParameterSpan&` (a pointer + count over D0 `Parameter`s). It
  returns anything with a `successful` member, optionally with a `reason` that
  has `c_str()` or is a character array. Upstream's
  `rcl_interfaces::msg::SetParametersResult` qualifies.
* **Ported callbacks bind unchanged, and dispatch stays heap-free.** If `F`
  is not invocable with `ParameterSpan` but its argument type is
  range-constructible from it (a lambda written
  `const std::vector<rclcpp::Parameter>&`), the slot keeps ONE container of
  that type, built and reserved **at registration** to the callback batch
  bound, `NROS_PARAMS_CALLBACK_BATCH` (see "The batch bound" below). Each call clears and
  refills it within that capacity. D0 `Parameter`s hold their values inline,
  so the refill never allocates. A callback written `const auto&` takes the
  span directly and keeps no container. See "Real-time and memory guarantee"
  below.
* **One write per call, as upstream.** Upstream's `set_parameters` runs the
  callback once per parameter; only `set_parameters_atomically` hands it a
  batch. Ours does the same. The store gains a batch path for the atomic
  service and the atomic setter, so the callback sees the whole batch exactly
  when upstream's does.
* **The `reason` reaches the wire.** The store's hook answers a `bool` today
  and drops `reason`. It changes to answer `(successful, reason)`, with the
  reason copied into a fixed buffer (`NROS_PARAMS_REASON_BYTES`, default
  128 bytes; longer text is truncated and says so) and returned in the
  `~/set_parameters` reply.
* **The handle** is a reference-counted handle to its registry slot, in the
  same block-pool form RFC-0096 D5 item 4 gave publishers (GitHub #7083): heap
  on the native host, a static pool slot elsewhere. When the last copy is
  destroyed, the callback unregisters. `remove_on_set_parameters_callback(h)`
  unregisters early.
* **Registry size** becomes a knob, `NROS_PARAMS_MAX_SET_CALLBACKS` (default 8,
  up from the hard-coded 4; the survey's busiest node registers 8). A full
  registry returns a null handle and logs. It never evicts somebody else's
  hook.

The existing function-pointer + token form stays, as the C-shaped spelling.

**The batch bound** (ruling 2026-12-30, accepted by the user 2026-12-30, GitHub #7783). The first text reserved
to "the store's largest batch", which is the atomic service's
`MAX_PARAMS_PER_REQUEST` = 64. Measured at the default parameter bounds, one D0
`Parameter` is 8,688 bytes on x86_64 (its widest variant is the string array,
32 x 256 bytes), so a 64-parameter span is 556,032 bytes, and so is each
`std::vector` slot's reservation. That does not fit the FreeRTOS acceptance
target. So the bound is its own knob, `[knobs.params] callback_batch`
(`NROS_PARAMS_CALLBACK_BATCH`, default 4):

* the span is ONE shared array of that many `Parameter`s per image (34,752
  bytes at the defaults), since callbacks are dispatched one at a time;
* each `std::vector` slot reserves the same count at registration;
* the store refuses an atomic batch larger than the bound, on a node with a
  callback, before any callback sees it. The reason reaches the ROS reply and
  names the knob, so a stock `ros2 param load` user sees why. A plain
  `set_parameters` is always one parameter per call and always fits.

A byte arena, as the parameter client uses, cannot serve here. The span hands
out `const Parameter*` iterators, so its parameters must be contiguous
`Parameter` objects, not bytes that a call copies in and out.

The store's hook gains the element's place in its batch and a reason buffer
(`params.reason_bytes`, default 128). An atomic set's callbacks vote in the
CHECK pass, before anything is written, and the write pass does not ask
again. (Before, the served `~/set_parameters_atomically` ran its hooks only
in the write pass, one element at a time, so a refusal of element k left
elements 0..k applied.) The registry knob is `[knobs.params]
max_set_callbacks`, spelled `NROS_PARAMS_MAX_SET_CALLBACKS`.

**Real-time and memory guarantee** (user ruling, 2026-12-25: keep the `std`
convenience, but keep the RT and memory-bound guarantees):

* **Registration may allocate, dispatch never does.** Every allocation the
  nano-ros path makes for a callback happens when it is registered, which is
  setup time, as upstream's. Invoking a callback (validation, the span or
  reserved container, the vote, the reason copy) touches only storage that
  already exists.
* **The bound is static and stated:** slots × (inline callable + reason buffer),
  plus, for a callback over a `std` container, that container's reservation
  (batch bound × `sizeof(Parameter)`). The store caps a batch at the same bound,
  so the reservation can never be outgrown.
* **The same on every platform.** No build switch changes it.
* **Outside the guarantee:** allocations the user's own callback body makes,
  for example `std::string s = p.as_string();`. That is their code's cost,
  exactly as in any other callback. The documentation recommends `const auto&`
  and the views for code that must stay allocation-free.

**Pre-set and post-set (Jazzy, edition-gated).** These live in the same
registry, with the same handle and the same inline storage:

* **Pre-set** gets `rclcpp::ParameterEditList&`: the proposed writes, editable,
  with room for `NROS_PARAM_PRESET_EXTRA` (default 4) parameters added by the
  callback. Upstream's `std::vector<Parameter>&` binds through the same
  reserved-at-registration container, copied back after the call; it is
  reserved to the batch bound plus the extra room. An addition past capacity fails the whole set
  with a reason.
* **Post-set** gets `const ParameterSpan&` after the store commits, and returns
  nothing.

As shipped (GitHub #7784, 2026-12-30):

* **Storage.** The edit list is one shared static of
  `callback_batch + preset_extra` parameters (69,504 bytes at the defaults on
  x86_64). It is kept apart from the on-set span, so an image that registers
  no pre-set callback does not pay for it. Pre-set callbacks run in
  registration order, each over the list the previous one left.
* **Applying an edit.** The store learns of an edit through a fill function
  that hands each edited write back in the shape the atomic set takes. It
  then applies the edited list as one atomic batch: the store's rules, the
  on-set vote, every write, then post-set. The pre-set callbacks are not run
  again.
* **Untouched batches.** A byte fingerprint of the list tells an untouched
  batch apart, and an untouched batch keeps the proposed path. That matters
  because a string array has no write form: an edit that carries one is
  refused, while an untouched batch is unaffected.
* **Bounds.** An emptied list is refused with rclcpp's reason, and an append
  past the list's room is refused naming `NROS_PARAMS_PRESET_EXTRA`. An
  edited batch larger than `callback_batch` is refused naming that knob when
  the node also has an on-set or post-set callback, because their span holds
  `callback_batch` parameters.
* **Edition.** There is no edition switch. The members are present on every
  edition, since a Humble port loses nothing by their presence; the ledger
  row records them as Jazzy's.

## D4 — What stays an edit (RFC-0096 D5 additions)

1. A helper function that takes `const std::vector<rclcpp::Parameter>&` and is
   called *with the span* (e.g. Autoware's `update_param(parameters, name,
   value)` called inside a span-taking callback). Write the callback over
   `const std::vector<...>&` (D3's reserved container), or make the helper a
   template.
2. `services->add_client(...)` / `add_service(...)` (D1, REFUSE-LOUD).
3. A `SyncParametersClient` call inside a callback returns empty instead of
   blocking (D2). Upstream deadlocks a single-threaded executor there, so
   nothing that worked upstream stops working.

## Ledger rows this changes

| key | from | to |
| --- | --- | --- |
| `cpp:Node::get_node_topics_interface`, `_timers_`, and the lifecycle twins | absent / declined | adopt-bounded |
| `cpp:Node::get_node_services_interface`, and the lifecycle twin | absent / declined | refuse-loud |
| `cpp:AsyncParametersClient` | absent / declined | adopt-bounded |
| `cpp:SyncParametersClient` (+ members) | refuse-loud | adopt-bounded |
| `cpp:Node::add_on_set_parameters_callback` (+ lifecycle) | adopt-bounded, hosted | adopt-bounded, freestanding, reason carried |
| `cpp:Node::add_pre_set_parameters_callback` / `_post_` (+ remove) | absent / declined | adopt-bounded (jazzy) |

## Work items (sub-issues of the tracking issue)

* **W0 — D0.** Freestanding `Parameter` / `ParameterValue` views and conversion
  templates. Measure the inline buffer on mps2-an385 and native.
* **W1 — D3 on-set.** Inline registry, span dispatch, the reserved-at-registration container, the
  store's batch path and reason, the handle pool, the knob.
* **W2 — D3 pre/post-set** (jazzy).
* **W3 — D1.** The four slices and free `create_timer`. Acceptance: upstream
  `tf2_ros::CreateTimerROS` compiles unchanged in a port fixture.
* **W4 — D2.** Bounded `rcl_interfaces` codegen defaults and both clients.
  Acceptance: a fixture reads and sets another node's parameters, native and
  one RTOS.
* **W5.** Ledger rows, RFC-0096 D5 additions, and a port fixture with an
  Autoware on-set callback written over `std::vector`, compiled unchanged, plus
  a test that counts allocations across dispatch and asserts zero after
  registration.

Each work item's acceptance includes **the same source compiling on FreeRTOS
and native**. That is the ruling made testable.

## Open questions

1. ~~**Is deduced interop in D0/D3 within the ruling?**~~ **Answered
   2026-12-25 (user): keep the convenience, keep the RT and memory bounds.**
   Deduced interop stays. The `std` container a ported callback names is
   reserved at registration, so dispatch never allocates (see "Real-time and
   memory guarantee" in D3). #7743 follows the same rule: an interop site may
   allocate only at setup, never on a dispatch path.
2. ~~**The inline `Parameter` buffer size** (W0 measures it).~~ **Answered
   (user): inline storage (A).** Measured by W0 (GitHub #7782) at the store's
   default capacities: `ParameterValue` 8,608 bytes, `Parameter` 8,688 bytes,
   the same on x86_64 and Cortex-M3 (mps2-an385). The string array is the
   largest slot (32 strings of 256 bytes); every other payload is at most 268
   bytes. The size scales with the board's `[knobs.params]` capacities. The
   rejected fallback was a view that borrows the store with a generation
   check, so a `Parameter` kept past a write would fail loudly rather than
   read stale data.
3. **The registry default (8)** comes from the survey's busiest node. A
   derived count (the image's declared components × a per-node figure) would be
   tighter. The knob comes first; derivation can follow.

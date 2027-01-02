---
rfc: 0162
title: "Datagram sender: a declared, send-only, non-blocking UDP output for nodes"
status: Draft
since: 2027-01
last-reviewed: 2027-01-02
tracked-by: ["#8263"]
amends: []
supersedes: []
superseded-by: null
---

# RFC-0162 — Datagram sender: a declared, send-only, non-blocking UDP output for nodes

**Status:** Draft (2027-01-02). Work: #8263. The design answers in #8263 shape it:
the socket opens at boot, one destination per sender, and a safety image
refuses a sender whose timing premise is unstated.

## Problem

Some nodes must hand data to equipment that speaks plain UDP, not a ROS 2
middleware: a display panel, a data logger, a legacy gateway. Today a node on
an embedded image has no way to do this. `PlatformUdp` exists, but only the
RMW transports use it. A node that opens its own socket would go around
sizing, around the boot checks and around the timing analysis.

## Decision

### D1 — Declared in `system.toml`, not in the contract

A datagram sender is a nano-ros build fact with no Linux ROS 2 meaning, so it
is declared in the bringup's `system.toml` and carried to the build in the
overlay (`nros.toml`). It does not go in ros-contract, following the RFC-0060
amendment: no nano-ros-only fact goes into the shared model.

```toml
[[datagram_sender]]
name        = "panel"          # looked up by this name at run time
node        = "gateway"        # the component (bare node name) that owns it
max_payload = 512              # bytes; a larger send is refused
address     = "192.0.2.10"     # IPv4 literal
port        = 30501
max_rate_hz = 30.0             # send-rate bound (or period_ms)
send_cost_us = 40              # optional: per-send cost for the timing analysis
charged_to  = ["on_frame"]     # optional: callbacks that pay; default every callback of `node`
```

`name` is unique per node. An image can override `address` and `port` in
`[image.<id>.datagram.<node>.<name>]`, and `[image_defaults.datagram…]`
supplies a base. Folding is key by key, the same way `[image.<id>.can]` folds.

There is one destination per sender. Several ports means several senders, so
each sender has one rate bound and one cost.

### D2 — Opened at boot

The generated boot code installs a static table of senders before the first
spin. Each sender resolves its endpoint and opens its socket at boot. A bad
address, or a port without the platform support below, fails the image at
start rather than in the field.

The generated boot code also hands the install the platform's UDP functions
(`DatagramUdpOps` in Rust, `rclc_datagram_udp_ops_t` in C and C++). Nothing
else in the runtime names them, so an image that declares no sender links none
of them, on any port and in any build profile.

### D3 — Send-only, non-blocking, one datagram per call

| Outcome | Rust | C | C++ |
|---|---|---|---|
| sent | `Ok(())` | `RCL_RET_OK` | `NROS_CPP_RET_OK` |
| socket buffer full | `Err(SendError::Full)` | `RCLC_RET_FULL` | `NROS_CPP_RET_FULL` |
| payload over `max_payload` | `Err(SendError::Oversize)` | `RCL_RET_INVALID_ARGUMENT` | `NROS_CPP_RET_INVALID_ARGUMENT` |
| any other failure | `Err(SendError::Io)` | `RCL_RET_ERROR` | `NROS_CPP_RET_ERROR` |

A send never blocks and never retries. On `Full` the runtime counts the drop
and returns; it applies no other congestion policy. A wider policy is left
to a later decision.

The API looks a sender up by name from the node's context:

- Rust: `ctx.datagram_sender("panel") -> Option<DatagramSender>`, then
  `tx.send(&bytes) -> Result<(), SendError>`.
- C (`<rclc/datagram.h>`): `rclc_datagram_sender_init(&tx, &node, "panel")`
  on a zeroed `rclc_datagram_sender_t`, then
  `rclc_datagram_send(&tx, buf, len)`. The names take `rclc_` because rclc has
  no counterpart (RFC-0089).
- C++ (`<rclcpp/datagram.hpp>`): `node.datagram_sender("panel")`, then
  `tx.send(buf, len)`; `tx.valid()` is false for an undeclared name.

All three look the sender up under a node's bare name. C and C++ use the node
passed in. A Rust component context (registration, callback or tick) uses the
component's first node.

A lookup of an undeclared name fails (`None`, `RCL_RET_ERROR`, an invalid
handle); it never creates a socket.

The build-time metadata and recording run constructs components without booting
an image. There a lookup of any sender name returns a stand-in that opens and
sends nothing, so a component that treats a missing sender as an error still
builds. At a real boot an undeclared name fails as above.

### D4 — Platform seam

The platform C header stays the single source of truth (RFC-0054).
`platform_net.h` gains one optional function on the existing UDP surface:

```c
int8_t nros_platform_udp_try_send(const void *sock, const uint8_t *buf,
                                  size_t len, const void *endpoint);
```

It returns `NROS_PLATFORM_UDP_SENT` (0), `NROS_PLATFORM_UDP_FULL` (1) when the
send would block, a negative value on an error, and
`NROS_PLATFORM_UDP_UNSUPPORTED` (-2) from the stub of a port without it. The
sender treats "unsupported" as a boot refusal, never a silent drop.
`PlatformUdp` gains a defaulted `try_send` that returns the unsupported
answer.

POSIX implements it with `sendto(…, MSG_DONTWAIT)`, mapping
`EAGAIN`/`EWOULDBLOCK`/`ENOBUFS` to full. freertos-posix runs on host
sockets with no lwIP, and gains a host-socket source for the UDP send
functions on both the CMake and cargo roads.

### D5 — Safety images and timing

A sender's per-send cost is charged to its calling callbacks: the rate bound
times `send_cost_us` (no platform measures a per-packet transmit cost yet).
`charged_to` defaults to every callback of the node. A sender without a
stated cost is an unstated timing premise (the rt-premise-gap path): a
warning on an ordinary image, a refusal on a safety image. A safety image
also refuses a sender with no `max_payload`, no rate bound, or a destination
that is not a literal. String-valued parameters do not exist yet, so a
parameter-sourced destination is deferred until
[string-valued parameters](https://github.com/nano-ros-project/nano-ros/issues/8281)
exist.

**Interim rule.** Until the timing term and these checks land (the second PR
under #8263), a safety image refuses any datagram sender outright. The
reason names the missing fact, that the per-send timing cost is not analysed.
It carries no tracker id.

## Alternatives

- **A `datagram_senders:` key in the node contract.** Rejected: the contract
  is ros-contract's shared model, and this fact has no meaning there.
- **A second datagram trait in the platform layer.** Rejected: it would
  duplicate the UDP surface. An optional function on the existing one is
  enough.
- **Let nodes open sockets themselves.** Rejected: nothing would size, check
  or time them.

## Scope of the first implementation

The first PR covers freertos-posix and POSIX, in Rust, C and C++, with a
native test that receives on a host socket. NuttX compiles the POSIX port's
source, so `try_send` compiles there, but no NuttX image has been run: NuttX
is not claimed as supported until a NuttX test exists. Other boards
get the stub ("unsupported") until their port implements `try_send`; a sender declared
for one of them fails at boot.

//! phase-441 W3 — a SECOND KERNEL meets a live ROS 2 peer.
//!
//! The tree's only other on-target live-peer cell is
//! `qos_zephyr_ros2_interop_e2e`, and phase-441's own analysis is why this file
//! exists: that cell runs on `native_sim/native/64`, where the sockets are the
//! HOST's (NSOS), the pointer width is the host's and the libc is the host's.
//! It proves our zenoh-pico code talks to `rmw_zenoh_cpp`; it does not prove it
//! does so from anything shaped like a device.
//!
//! This one moves five axes at once and keeps the crossing mechanism identical:
//!
//! | axis | zephyr cell | here |
//! | --- | --- | --- |
//! | kernel | Zephyr | **FreeRTOS** |
//! | IP stack | host (NSOS offload) | **lwIP over emulated LAN9118** |
//! | pointers | 64-bit host | **32-bit thumbv7m** |
//! | libc | host glibc | **newlib-nano** |
//! | API | Rust | **C** (`nros_cpp_publisher_create`) |
//!
//! ## How the guest reaches the peer, and why it is affordable
//!
//! `scripts/qemu/launch-mps2-an385.sh` offers slirp and TAP. TAP needs
//! `ip tuntap add` — root — and CLAUDE.md forbids `sudo` outright, so slirp is
//! the only path an agent or a CI runner can take. Slirp is **unicast only**:
//! the guest sits on QEMU's own network (10.0.2.0/24) and the gateway 10.0.2.2
//! forwards to the host machine (`QemuProcess::start_mps2_an385_networked`;
//! the board's `[board.net] network = "qemu"` puts its static lwIP config on
//! the same plan — RFC-0103 D10).
//!
//! Unicast-only is exactly what zenoh-pico client mode already does: the image
//! carries a COMPILE-TIME `NROS_ENTRY_LOCATOR` of `tcp/10.0.2.2:<port>` (baked
//! by the `workspace-c-freertos` row of `examples/fixtures.toml`) and dials it.
//! Nothing about this cell needs a multicast crossing — which is what makes it
//! the RMW to do first. Cyclone's SPDP would need a configured unicast peer
//! list plus a QEMU `hostfwd` this tree does not emit; that is issue 1251 and
//! phase-441 W2's measurement, deliberately not this cell's problem.
//!
//! The router is ROS's own `rmw_zenohd` (RFC-0075 — we ship none), started on
//! `0.0.0.0` so the slirp gateway can forward to it, while the ROS 2 peer dials
//! `tcp/127.0.0.1:<port>`. One router, two sides, no multicast anywhere.
//!
//! ## What it asserts
//!
//! The image's `demo_bringup` talker is the ROS 2 tutorial talker (phase-535,
//! RFC-0122 option B): a CDR `std_msgs/msg/String` "Hello World: N" on
//! `/chatter` at 1 Hz. A stock `ros2 topic echo` (rmw_zenoh_cpp,
//! multicast scouting off via the session config `ros2_env_setup_with_locator`
//! writes) must receive one. That is the nano-pub → ros2-sub direction, the same
//! direction issue 0141 found dead against a healthy publisher on Zephyr.
//!
//! ## Preconditions, all of which FAIL when absent
//!
//! ROS 2 + `rmw_zenoh_cpp`, the FreeRTOS kernel + lwIP trees, `arm-none-eabi-gcc`,
//! `qemu-system-arm`, and the `workspace-c-freertos` fixture
//! (`just freertos build-fixtures`). A missing one is an `unmet!` red
//! (issue 1758); a lane that does not claim ROS 2 or this platform
//! deselects the test by scope (`lane_skip!`) before any probe.
//!
//! Its baked router port is shared with `entry_e2e`'s freertos_c cell, so
//! `.config/nextest.toml` puts this binary in `matrix-consumers-serial` —
//! ABOVE the `binary(~freertos)` → `qemu-emulated` override, or that one claims
//! it first and the serialization silently does not happen (phase-373 W1's
//! defect, one binary over).
//!
//! A second cell shares the binary: the C++ parameter client
//! (`examples/linux/cpp/parameter-client`, its FreeRTOS image) reads and sets a
//! stock rclpy node's parameters over the same crossing, on its own port.
//!
//! Run with:
//! `just freertos test-ros2` (or
//! `cargo nextest run -p nros-tests --test pubsub_freertos_ros2_interop_e2e`)

use nros_tests::{
    alloc::port_of,
    fixtures::{
        QemuProcess, RequireFixture, Rmw, ZenohRouter, build_freertos_workspace_c_entry, freertos,
        is_qemu_available, migrated_leaf::LeafVariant, migrated_leaf_binary_named,
    },
    matrix::{Lang, PlatformId, Workload},
    output::{PARAM_CLIENT_DONE, assert_param_client_answered},
    ros2::{
        DEFAULT_ROS_DISTRO, require_ros2, ros2_env_setup_with_locator, ros2_param_get,
        ros2_param_set, ros2_param_set_refusal_reason, spawn_param_peer,
    },
    unmet,
};
use std::{
    process::Command,
    time::{Duration, Instant},
};

/// The router port baked into the FreeRTOS C workspace entry — the allocator's
/// `(freertos-mps2, c, entry-pubsub)` number, the SAME formula the fixture
/// baker uses for that row's `NROS_ENTRY_LOCATOR` cmake def. Never a literal:
/// the image and the router can then not disagree by hand.
const FREERTOS_C_ENTRY_PORT: u16 =
    port_of(PlatformId::FreertosMps2, Lang::C, Workload::EntryPubsub);

/// How long to keep asking `ros2 topic echo` for a sample. The guest is an
/// emulated Cortex-M3 doing a cold boot, an lwIP DHCP-less bring-up and a
/// zenoh-pico session handshake before it publishes anything, and each attempt
/// pays multi-second ros2 CLI startup on top; `entry_e2e`'s QEMU cells budget
/// 60–90 s for the same boot with a native observer.
const DELIVERY_WINDOW: Duration = Duration::from_secs(150);

#[test]
fn nros_freertos_mps2_publisher_reaches_ros2_topic_echo() {
    nros_tests::fixtures::lane::require_platform_in_lane(
        &[nros_tests::matrix::PlatformId::FreertosMps2],
        "the FreeRTOS mps2 ROS 2 interop cell",
    );
    require_ros2();
    if !freertos::is_freertos_available() {
        unmet!(
            "no FreeRTOS kernel tree provisioned — run `just freertos setup`, or set FREERTOS_DIR"
        );
    }
    if !freertos::is_lwip_available() {
        unmet!("no lwIP tree provisioned — run `just freertos setup`, or set LWIP_DIR");
    }
    if !freertos::is_arm_gcc_available() {
        unmet!("arm-none-eabi-gcc not found — `nros setup --tool arm-none-eabi-gcc`");
    }
    if !is_qemu_available() {
        unmet!("qemu-system-arm not found");
    }

    let entry = build_freertos_workspace_c_entry().require("freertos C workspace entry");

    // 0.0.0.0, not 127.0.0.1: the guest reaches this router through the slirp
    // gateway 10.0.2.2, which is a DIFFERENT host address than loopback. The
    // ROS 2 peer below dials loopback for the same one router.
    let _router = ZenohRouter::start_on("0.0.0.0", FREERTOS_C_ENTRY_PORT)
        .unwrap_or_else(|e| unmet!("zenohd failed to start on {FREERTOS_C_ENTRY_PORT}: {e}"));
    let peer_locator = format!("tcp/127.0.0.1:{FREERTOS_C_ENTRY_PORT}");

    let mut guest = QemuProcess::start_mps2_an385_networked(entry)
        .unwrap_or_else(|e| panic!("boot freertos QEMU (mps2-an385): {e}"));

    // Poll `ros2 topic echo --once` until a sample lands. Each attempt pays
    // multi-second ros2 CLI startup, so bail on the first success.
    let (env, _config_guard) = ros2_env_setup_with_locator(DEFAULT_ROS_DISTRO, &peer_locator);
    let deadline = Instant::now() + DELIVERY_WINDOW;
    let mut last = String::new();
    let mut delivered = false;
    while Instant::now() < deadline {
        let deadline = nros_tests::process::deadline(12);
        let script = format!(
            "{env} && {deadline} ros2 topic echo --once /chatter std_msgs/msg/String \
             --no-daemon --spin-time 2 2>&1"
        );
        let out = Command::new("bash")
            .args(["-c", &script])
            .output()
            .expect("failed to spawn bash for ros2 invocation");
        last = String::from_utf8_lossy(&out.stdout).into_owned();
        // `data: Hello World: N` — the payload, not just a field name.
        if last.contains("data:") && last.contains(nros_tests::output::TUTORIAL_PAYLOAD_PREFIX) {
            delivered = true;
            break;
        }
    }

    // The guest's own console is the only diagnosis available when this fails:
    // a board that never got a lwIP address, never opened the TCP session or
    // died in the kernel all look identical from the ROS side — an empty
    // `ros2 topic echo`. issue 0667's shape in particular, an undersized task
    // stack, lands as `*** MALLOC FAILED ***` rather than as a stack-overflow
    // message, because heap_4 hands out the stack. Collected only on the
    // failure path, and as a DRAIN rather than a wait: `collect_until` returns
    // whatever was printed whether or not its pattern appears, and renders a
    // harness fault INTO the text instead of dropping it. Defaulting away a
    // `wait_for_*` error does the opposite — it reports an empty console for a
    // guest that had plenty to say, which is issue 0670 and what
    // `check-wait-evidence-discarded` refuses. The sentinel is a string the
    // image cannot emit, so the call always runs its whole window and hands
    // back the entire console.
    const DRAIN_SENTINEL: &str = "\u{1}nros-drain-sentinel";
    let guest_console = if delivered {
        String::new()
    } else {
        let log = guest.collect_until(DRAIN_SENTINEL, Duration::from_secs(2));
        let note = nros_tests::output::runtime_silence_note(&log)
            .map(|n| format!("\n  {n}"))
            .unwrap_or_default();
        format!("{note}\n  --- guest output ---\n{log}\n  --- end guest output ---")
    };
    guest.kill();

    assert!(
        delivered,
        "`ros2 topic echo` (rmw_zenoh_cpp) never received the FreeRTOS/MPS2-AN385 \
         entry's 1 Hz `/chatter` publish within {}s — the nano-pub → ros2-sub \
         direction does not cross a second kernel (phase-441 W3).\n\
         router: tcp/0.0.0.0:{FREERTOS_C_ENTRY_PORT} (guest dials \
         tcp/10.0.2.2:{FREERTOS_C_ENTRY_PORT} through slirp; peer dials \
         {peer_locator})\n\
         last ros2 output:\n{last}\n\
         guest console:\n{guest_console}",
        DELIVERY_WINDOW.as_secs()
    );
}

// ── GitHub #7786 — the C++ parameter client on FreeRTOS ──────────────────
//
// The same program as `examples/linux/cpp/parameter-client`'s host image, its
// `mps2-an385-freertos` image (row `freertos-cpp-zenoh-parameter-client`),
// against a STOCK rclpy node on the host. Same crossing as the case above: the
// guest dials the router through slirp, the rclpy node dials loopback.

/// The router port the parameter client image bakes: the allocator's
/// `(freertos-mps2, cpp, params)` number, the one its `system.toml` states.
const FREERTOS_CPP_PARAMS_PORT: u16 =
    port_of(PlatformId::FreertosMps2, Lang::Cpp, Workload::Params);

/// Boot, lwIP bring-up, session and discovery on the emulated Cortex-M3, then
/// seven round trips.
const PARAM_CLIENT_WINDOW: Duration = Duration::from_secs(150);

/// The parameter client on FreeRTOS reads and sets a stock rclpy node's
/// parameters: `rate` and `stepped`, `stepped`'s description and range, an
/// accepted set that stock `ros2 param get` then reads, and an off-step set
/// refused with the reason stock `ros2 param set` gets.
#[test]
fn nros_freertos_mps2_parameter_client_reads_and_sets_a_stock_rclpy_node() {
    nros_tests::fixtures::lane::require_platform_in_lane(
        &[nros_tests::matrix::PlatformId::FreertosMps2],
        "the FreeRTOS mps2 parameter client interop cell",
    );
    require_ros2();
    if !is_qemu_available() {
        unmet!("qemu-system-arm not found");
    }
    let image = migrated_leaf_binary_named(
        "examples/linux/cpp/parameter-client",
        Rmw::Zenoh,
        LeafVariant::Image("mps2-an385-freertos"),
        "cpp_parameter_client",
    )
    .unwrap_or_else(|| panic!("examples/linux/cpp/parameter-client has no workspace fixture row"))
    .require("freertos-cpp-zenoh-parameter-client -- run `just build freertos`");

    // 0.0.0.0 for the guest's slirp gateway; the rclpy node and the CLI dial
    // loopback for the same router.
    let _router = ZenohRouter::start_on("0.0.0.0", FREERTOS_CPP_PARAMS_PORT)
        .unwrap_or_else(|e| unmet!("zenohd failed to start on {FREERTOS_CPP_PARAMS_PORT}: {e}"));
    let peer_locator = format!("tcp/127.0.0.1:{FREERTOS_CPP_PARAMS_PORT}");
    let (mut peer, _config) = spawn_param_peer(&peer_locator, "alpha", "alpha");

    let mut guest = QemuProcess::start_mps2_an385_networked(&image)
        .unwrap_or_else(|e| panic!("boot freertos QEMU (mps2-an385): {e}"));
    let out = guest.collect_until(PARAM_CLIENT_DONE, PARAM_CLIENT_WINDOW);
    guest.kill();
    println!("=== FreeRTOS cpp_parameter_client -> /alpha ===\n{out}");

    let reason = assert_param_client_answered(&out, "the stock rclpy node /alpha").to_string();
    let rate = ros2_param_get("/alpha", "rate", &peer_locator, DEFAULT_ROS_DISTRO)
        .expect("run ros2 param get");
    assert!(
        rate.contains("Integer value is: 20"),
        "the FreeRTOS client reported `rate` set to 20, and stock `ros2 param get` \
         does not read 20:\n{rate}"
    );
    let stock = ros2_param_set("/alpha", "stepped", "12", &peer_locator, DEFAULT_ROS_DISTRO)
        .expect("run ros2 param set");
    let stock_reason = ros2_param_set_refusal_reason(&stock).unwrap_or_else(|| {
        panic!("stock `ros2 param set /alpha stepped 12` was not refused:\n{stock}")
    });
    assert_eq!(
        reason, stock_reason,
        "the FreeRTOS client must hand back the node's own refusal reason"
    );
    peer.kill();
}

// Issue 0352 / phase-324 — bind this test to `interop::CELLS`. The coordinates
// below must equal what the list declares for `pubsub_freertos_ros2_interop_e2e`;
// adding/retiring an interop cell for this test, or drifting a cell's coordinate
// (issue 0341 defect 2), turns this RED. Needs no fixtures — runs in tier 1.
#[test]
fn cases_bound_to_interop_cells() {
    #[allow(unused_imports)]
    use nros_tests::matrix::{Lang::*, PlatformId::*, Rmw::*, Workload::*};
    nros_tests::interop::assert_test_bound(
        "pubsub_freertos_ros2_interop_e2e",
        &[
            (FreertosMps2, C, Zenoh, EntryPubsub),
            (FreertosMps2, Cpp, Zenoh, Params),
        ],
    );
}

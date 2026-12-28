//! A Rust component on the FreeRTOS POSIX simulator publishes a topic its
//! contract protects with E2E companion frames, and a companion subscriber
//! validates what it sends.
//!
//! The image is the `safety` workspace's `freertos_posix_companion_talker`: the
//! Rust talker under `companion_talker.contract.yaml` (/chatter, Data ID
//! 0x0101, carrier `companion`). Its companion publisher used to be refused at
//! start (`publisher '/chatter' was refused by the RMW backend: Unsupported`)
//! because the image built the zenoh backend without `alloc`. The receiver is
//! the `linux_companion` image, whose listener requires that protection on
//! /chatter: every sample it hands over was carried by a valid frame.
// GitHub #8009.

use nros_tests::{
    alloc::port_of,
    fixtures::{
        ManagedProcess, RequireFixture, ZenohRouter, build_freertos_posix_companion_talker_entry,
        build_native_workspace_cpp_companion_entry, require_zenohd,
    },
    matrix::{Lang, PlatformId, Workload},
    output::{INT32_LISTENER_LOG_PREFIX, SAFETY_LISTENER_READY_MARKER},
};
use std::{process::Command, time::Duration};

/// The router port the talker image bakes (`[image.freertos_posix_companion_talker]
/// locator` in the workspace's `system.toml`).
const PORT: u16 = port_of(PlatformId::FreertosPosix, Lang::Rust, Workload::Safety);

/// What the image logs when the backend refuses a publisher.
const REFUSED: &str = "refused by the RMW backend";

#[test]
fn a_freertos_posix_component_publishes_through_its_companion_publisher() {
    nros_tests::fixtures::lane::require_platform_in_lane(
        &[PlatformId::FreertosPosix],
        "the FreeRTOS POSIX companion talker",
    );
    require_zenohd();
    let talker = build_freertos_posix_companion_talker_entry()
        .require("the freertos_posix_companion_talker image");
    let listener = build_native_workspace_cpp_companion_entry()
        .require("the linux_companion image (its companion listener)");

    let router = nros_tests::fixtures::or_unmet(ZenohRouter::start(PORT));
    let mut listener_cmd = Command::new(listener);
    listener_cmd
        .env("NROS_LOCATOR", router.locator())
        .env("RUST_LOG", "info");
    let mut listener = ManagedProcess::spawn_image(listener_cmd, "companion-listener")
        .expect("start the companion listener");
    listener
        .wait_for_output_pattern(SAFETY_LISTENER_READY_MARKER, Duration::from_secs(10))
        .expect("the companion listener did not start");

    let mut talker_cmd = Command::new(talker);
    talker_cmd.env("RUST_LOG", "info");
    let mut talker = ManagedProcess::spawn_image(talker_cmd, "freertos-posix-companion-talker")
        .expect("start the freertos-posix companion talker");

    let heard = listener
        .wait_for_output_pattern(
            &format!("{INT32_LISTENER_LOG_PREFIX} data=3 "),
            Duration::from_secs(30),
        )
        .unwrap_or_else(|e| {
            let said = talker.collect_until(REFUSED, Duration::from_millis(500));
            panic!("the listener received no validated data=3: {e:?}\ntalker said:\n{said}")
        });
    let said = talker.collect_until(REFUSED, Duration::from_millis(500));
    assert!(
        !said.contains(REFUSED),
        "the talker's companion publisher was refused:\n{said}"
    );
    // Every sample the listener handed over carried the transport CRC, checked
    // and passed, with no gap and no repeat (the companion subscription hands
    // over only samples from valid frames).
    let samples: Vec<&str> = heard
        .lines()
        .filter(|l| l.contains(&format!("{INT32_LISTENER_LOG_PREFIX} data=")))
        .collect();
    assert!(samples.len() >= 3, "fewer samples than expected:\n{heard}");
    for l in &samples {
        assert!(
            l.contains("seq_gap=0 dup=false crc=ok"),
            "a sample whose frame CRC was not checked and passed: {l}\n{heard}"
        );
    }
}

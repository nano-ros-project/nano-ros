//! GitHub #7728 -- a host firmware that owns `main` and the kernel, as
//! ArduPilot does on its flight board, links a ChibiOS nano-ros image built as
//! a staticlib with the start/stop entry, and drives it from its own thread.
//!
//! The host (`fixtures/start_stop_entry_chibios/host/main.c`) starts the HAL
//! and the kernel itself, calls `nros_app_start` twice (0, then
//! `NROS_APP_ALREADY_STARTED`), counts the image's 10 ms timer callbacks over
//! a window while it runs and over the same window after `nros_app_stop`, and
//! prints `HOST OK` when the image ran and then stopped. Run in the
//! Nucleo-H753ZI's Renode twin.

use nros_tests::{
    fixtures::{RequireFixture, require_compile_check_bin},
    matrix::PlatformId,
    output::{
        CHIBIOS_HOST_BEATS_AFTER_STOP, CHIBIOS_HOST_BEATS_RUNNING, CHIBIOS_HOST_FAIL,
        CHIBIOS_HOST_OK, CHIBIOS_HOST_START, CHIBIOS_HOST_START_AGAIN,
    },
    run,
};

const BOARD: &str = "nros-board-nucleo-h753zi-chibios";
const TIMEOUT_S: &str = "120";

/// The number after `prefix` on the console's line that starts with it.
fn value_after(console: &str, prefix: &str) -> Option<i64> {
    console
        .lines()
        .find_map(|l| l.trim_end().strip_prefix(prefix))
        .and_then(|v| v.trim().parse().ok())
}

#[test]
fn chibios_host_owns_main_starts_and_stops_image() {
    nros_tests::fixtures::lane::require_platform_in_lane(
        &[PlatformId::ChibiosNucleoH753zi],
        "the ChibiOS start/stop host firmware on the Nucleo-H753ZI twin",
    );
    let elf = require_compile_check_bin("start_stop_entry_chibios", "host.elf")
        .require("start_stop_entry_chibios -- build the compile-check fixture row");
    let mut plan = run::renode_image(&elf, BOARD).expect("writing the plan");
    let out = plan
        .take_command()
        .args(["--expect", CHIBIOS_HOST_OK, "--timeout", TIMEOUT_S])
        // The host says when a result is wrong, so the run ends there.
        .args(["--forbid", CHIBIOS_HOST_FAIL])
        .output()
        .expect("spawning `nros run --plan`");
    let console = String::from_utf8_lossy(&out.stdout);
    let ctx = || format!("on {}:\nconsole:\n{console}", plan.image_line);
    assert_eq!(
        value_after(&console, CHIBIOS_HOST_START),
        Some(0),
        "the first nros_app_start returns 0 {}",
        ctx()
    );
    assert_eq!(
        value_after(&console, CHIBIOS_HOST_START_AGAIN),
        Some(-2),
        "a second nros_app_start returns NROS_APP_ALREADY_STARTED {}",
        ctx()
    );
    let running = value_after(&console, CHIBIOS_HOST_BEATS_RUNNING);
    assert!(
        running.is_some_and(|n| n > 0),
        "the image's timer ran between start and stop (got {running:?}) {}",
        ctx()
    );
    assert_eq!(
        value_after(&console, CHIBIOS_HOST_BEATS_AFTER_STOP),
        Some(0),
        "nothing of the image runs after nros_app_stop {}",
        ctx()
    );
    assert!(
        out.status.success(),
        "`nros run --plan` never saw `{CHIBIOS_HOST_OK}` within {TIMEOUT_S} s ({}) {}\nstderr:\n{}",
        out.status,
        ctx(),
        String::from_utf8_lossy(&out.stderr)
    );
}

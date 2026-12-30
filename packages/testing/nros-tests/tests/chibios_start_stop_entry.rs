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
//!
//! The host compiles ChibiOS itself and the image is built against the host's
//! kernel (the `chibios.host_*` knobs), so its archive carries no kernel, HAL
//! or startup. Twice: the board's chconf.h, and the same with
//! CH_DBG_FILL_THREADS and CH_DBG_ENABLE_STACK_CHECK on, as ArduPilot's
//! flight config has them.
//!
//! GitHub #8098 -- and a third time with a 16-bit system timer
//! (`CH_CFG_ST_RESOLUTION 16`, so 16-bit intervals: 65.5 ms at 1 MHz), as most
//! ArduPilot boards run it. Before the host starts the image, every variant
//! checks the port's timing on the kernel's own timestamp: the clock across
//! wraps, a 200 ms sleep, timed wait and one-shot timer, and a 150 ms periodic
//! timer to its fourth expiry. On the 16-bit kernel each of those 200 ms is
//! more than one interval, which the port's timers used to clamp to one.

use nros_tests::{
    fixtures::{RequireFixture, require_compile_check_bin},
    matrix::PlatformId,
    output::{
        CHIBIOS_HOST_BEATS_AFTER_STOP, CHIBIOS_HOST_BEATS_RUNNING, CHIBIOS_HOST_FAIL,
        CHIBIOS_HOST_OK, CHIBIOS_HOST_ST_RESOLUTION, CHIBIOS_HOST_START, CHIBIOS_HOST_START_AGAIN,
        CHIBIOS_HOST_TIMING_CLOCK_STEP_ERR, CHIBIOS_HOST_TIMING_OK, CHIBIOS_HOST_TIMING_ONESHOT,
        CHIBIOS_HOST_TIMING_PERIODIC_FIRST, CHIBIOS_HOST_TIMING_PERIODIC_FOURTH,
        CHIBIOS_HOST_TIMING_SLEEP, CHIBIOS_HOST_TIMING_WAIT, CHIBIOS_LEVEL_STACK_PEAK,
        CHIBIOS_PRIORITY_CEILING,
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

/// Run the host firmware `elf_name` and check what it reports.
// GitHub #8098.
/// How late a timing check may be: two ticks of the 1 MHz timestamp's
/// tickless re-arm, and the wake.
const TIMING_SLACK_US: i64 = 2_000;

fn host_starts_and_stops_image(elf_name: &str, ceiling: i64, st_resolution: i64, painted: bool) {
    nros_tests::fixtures::lane::require_platform_in_lane(
        &[PlatformId::ChibiosNucleoH753zi],
        "the ChibiOS start/stop host firmware on the Nucleo-H753ZI twin",
    );
    let elf = require_compile_check_bin("start_stop_entry_chibios", elf_name)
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
    // GitHub #8098 -- the kernel this host built, and the port's timing on it.
    for l in console.lines().filter(|l| l.starts_with("host: timing")) {
        eprintln!("{elf_name}: {l}");
    }
    assert_eq!(
        value_after(&console, CHIBIOS_HOST_ST_RESOLUTION),
        Some(st_resolution),
        "the host's system-timer width {}",
        ctx()
    );
    for (what, prefix, want) in [
        ("a 200 ms sleep", CHIBIOS_HOST_TIMING_SLEEP, 200_000),
        ("a 200 ms timed wait", CHIBIOS_HOST_TIMING_WAIT, 200_000),
        (
            "a 200 ms one-shot timer",
            CHIBIOS_HOST_TIMING_ONESHOT,
            200_000,
        ),
        (
            "a 150 ms periodic timer's first expiry",
            CHIBIOS_HOST_TIMING_PERIODIC_FIRST,
            150_000,
        ),
        (
            "a 150 ms periodic timer's fourth expiry",
            CHIBIOS_HOST_TIMING_PERIODIC_FOURTH,
            600_000,
        ),
    ] {
        let got = value_after(&console, prefix);
        assert!(
            got.is_some_and(|us| us >= want && us - want <= TIMING_SLACK_US),
            "{what} took {got:?} us, not {want} us (never early, at most {TIMING_SLACK_US} us \
             late) {}",
            ctx()
        );
    }
    let step = value_after(&console, CHIBIOS_HOST_TIMING_CLOCK_STEP_ERR);
    assert!(
        step.is_some_and(|us| us <= 50),
        "the port clock stepped {step:?} us off the kernel's timestamp across wraps {}",
        ctx()
    );
    assert_eq!(
        value_after(&console, CHIBIOS_HOST_TIMING_OK),
        Some(1),
        "the host judged the port's timing {}",
        ctx()
    );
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
    // The ceiling the image states reaches the port it compiles.
    assert_eq!(
        value_after(&console, CHIBIOS_PRIORITY_CEILING),
        Some(ceiling),
        "the boot report names the priority ceiling {}",
        ctx()
    );
    // GitHub #8184 -- where the kernel paints stacks, every level reports how
    // deep its setup went against the stack it was given; nowhere else.
    let peaks: Vec<(u64, u64)> = console
        .lines()
        .filter_map(|l| l.split_once(CHIBIOS_LEVEL_STACK_PEAK))
        .map(|(_, rest)| {
            eprintln!("{elf_name}: stack peak {rest}");
            let mut w = rest.split_whitespace();
            let used = w.next().and_then(|v| v.parse().ok());
            let size = w.nth(1).and_then(|v| v.parse().ok());
            used.zip(size)
                .unwrap_or_else(|| panic!("an unreadable stack report `{rest}` {}", ctx()))
        })
        .collect();
    if painted {
        assert!(
            !peaks.is_empty(),
            "no level reported its stack peak {}",
            ctx()
        );
        // The image states no `[tasks]` and no member stack, so its one level
        // is given the Rust level's need, not the port's 16 KiB default.
        let need = u64::from(
            nros_orchestration_ir::rust_no_member_level_stack_bytes("chibios", Some(4))
                .expect("a measured ChibiOS Rust level frame"),
        );
        for (used, size) in &peaks {
            assert!(
                0 < *used && used < size,
                "a level used {used} of {size} stack bytes {}",
                ctx()
            );
            assert!(
                *size >= need,
                "a level was given {size} stack bytes, below the {need} a Rust level needs {}",
                ctx()
            );
        }
    } else {
        assert!(
            peaks.is_empty(),
            "an unpainted stack reported a peak it cannot know {}",
            ctx()
        );
    }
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

#[test]
fn chibios_host_owns_main_starts_and_stops_image() {
    // The image states no ceiling: the port's default, NORMALPRIO.
    host_starts_and_stops_image("host.elf", 128, 32, false);
}

// GitHub #7728 -- the host's flight debug options on, and its ceiling.
#[test]
fn chibios_host_with_thread_debug_options_starts_and_stops_image() {
    // This image states ArduPilot's ceiling, 57.
    host_starts_and_stops_image("host-debug.elf", 57, 32, true);
}

// GitHub #8098 -- a 16-bit system timer, as most ArduPilot boards run it.
#[test]
fn chibios_host_with_a_16_bit_system_timer_starts_and_stops_image() {
    host_starts_and_stops_image("host-st16.elf", 128, 16, false);
}

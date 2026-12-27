//! How late a timer release is when a higher-priority task preempts the
//! executor between its clock read and its park, with the relative park and
//! then with the absolute one, on FreeRTOS + MPS2-AN385.
//!
//! The executor runs one periodic timer ([`PERIOD_US`]). Its park primitives
//! are this image's wrappers around the port's: each wrapper first wakes a
//! higher-priority "hog" task that runs for a length cycled through
//! [`HOG_US`] (from under one tick to three), which preempts the executor at
//! once, and only then calls the port's park. That is the window the absolute
//! park exists for: the executor has fixed the deadline, and the task is
//! preempted before it blocks. The hog runs only when its run ends before the
//! park's target, so the CPU is free again at the deadline and any lateness
//! is the park's own.
//!
//! - The relative park counts its ticks from the call, so a release is late
//!   by about the hog's run.
//! - The absolute park waits for the first tick at or after the instant the
//!   executor computed, so the hog moves nothing.
//!
//! A lowest-priority spinner keeps the guest from ever idling: with a fixed
//! `-icount` shift its clock is then its instruction count, and the numbers
//! are the wake path's, not the host's.
//!
//! Output, per phase (`rel`, then `abs`):
//! - `PARK_TIMING mode=<m> parks=<n> hogged=<n> expired=<n> signalled=<n>
//!   early=<n> max_late_us=<x> p50_late_us=<x> p90_late_us=<x>`: every park
//!   that expired, measured from its own target (`early` counts wakes before
//!   it);
//! - `RELEASE_TIMING mode=<m> releases=<n> spread_us=<x> cum_phase_us=<x>`:
//!   each timer callback's time against the phase of the earliest one, and the
//!   drift between the first and the last (the negative control: flat for both
//!   parks, because the executor keeps a timer's phase).
//!
//! Then `SCHED_CAPS abi=<n> park_abs=<n> rounding=<n> granularity_us=<n>
//! in_use=<0|1>` and `PARK_TIMING_DONE`.

#![no_std]
#![no_main]

use core::sync::atomic::{AtomicU32, Ordering};
use cortex_m_semihosting::debug::{EXIT_SUCCESS, exit};
use nros::{Executor, ExecutorConfig, port_park};
use nros_board_mps2_an385_freertos::{Config, Mps2An385, println};
use nros_platform_cffi as plat;
use panic_semihosting as _;

extern crate nros_platform as _;

const CONFIG: &str = include_str!("../config.toml");

/// The timer's period: ten 1 ms ticks.
const PERIOD_US: u64 = 10_000;
/// Releases measured per phase, after [`WARMUP`] are dropped.
const RELEASES: usize = 60;
const WARMUP: usize = 3;
/// The hog's run lengths, cycled: below one tick, then up to three.
const HOG_US: [u64; 5] = [300, 700, 1_300, 2_100, 3_000];
/// The hog runs only when its run ends this long before the park's target.
const HOG_MARGIN_US: u64 = 500;
/// Raw FreeRTOS priorities: the executor's task is the board's app task (3),
/// the transport band sits at 4.
const HOG_PRIORITY: u32 = 6;
const SPINNER_PRIORITY: u32 = 1;

fn now_ns() -> u64 {
    // SAFETY: the port's clock, callable from any task.
    unsafe { plat::nros_platform_clock_ns() }
}

// ---- The hog -------------------------------------------------------------

/// Wake-object storage for the hog's start signal, and its task storage.
/// Sized well above what the FreeRTOS port asks for; checked at start.
static mut HOG_WAKE: [u64; 8] = [0; 8];
static mut HOG_TASK: [u64; 16] = [0; 16];
static mut SPIN_TASK: [u64; 16] = [0; 16];
/// The run length the next hog start uses, in microseconds.
static HOG_RUN_US: AtomicU32 = AtomicU32::new(0);
/// The hog finished its run (the wrapper waits for nothing: the hog's higher
/// priority means it has finished by the time the wrapper runs again).
static HOG_RUNS: AtomicU32 = AtomicU32::new(0);

fn hog_wake() -> *mut core::ffi::c_void {
    (&raw mut HOG_WAKE).cast()
}

extern "C" fn hog_task(_arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    loop {
        // SAFETY: initialised before this task was created.
        let _ = unsafe { plat::nros_platform_wake_wait_ms(hog_wake(), 1_000_000) };
        let run_ns = u64::from(HOG_RUN_US.load(Ordering::Acquire)) * 1_000;
        if run_ns == 0 {
            continue;
        }
        let start = now_ns();
        while now_ns().wrapping_sub(start) < run_ns {
            core::hint::spin_loop();
        }
        HOG_RUNS.fetch_add(1, Ordering::Release);
    }
}

extern "C" fn spinner_task(_arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    loop {
        core::hint::spin_loop();
    }
}

fn spawn(
    storage: *mut core::ffi::c_void,
    name: &'static [u8],
    priority: u32,
    entry: extern "C" fn(*mut core::ffi::c_void) -> *mut core::ffi::c_void,
) {
    // SAFETY: `storage` is a static sized above the port's request (checked
    // by the caller); the attribute is initialised by the port first.
    unsafe {
        let mut attr: plat::nros_platform_task_attr_t = core::mem::zeroed();
        plat::nros_platform_task_attr_init(&mut attr);
        attr.name = name.as_ptr().cast();
        attr.stack_bytes = 2048;
        attr.priority = -0x4000_0000 - priority as i32;
        attr.flags = 0x01; // detached
        let rc = plat::nros_platform_task_init(
            storage,
            (&raw mut attr).cast(),
            Some(entry),
            core::ptr::null_mut(),
        );
        assert_eq!(rc, 0, "spawn a test task");
    }
}

// ---- The park wrappers ---------------------------------------------------

static PARKS: AtomicU32 = AtomicU32::new(0);
static HOGGED: AtomicU32 = AtomicU32::new(0);
static SIGNALLED: AtomicU32 = AtomicU32::new(0);
static EARLY: AtomicU32 = AtomicU32::new(0);
static HOG_INDEX: AtomicU32 = AtomicU32::new(0);

/// Lateness of every expired park in the phase, microseconds.
static mut LATE: [u32; 512] = [0; 512];
static LATE_N: AtomicU32 = AtomicU32::new(0);

/// Start the hog when its run ends [`HOG_MARGIN_US`] before `target_ns`.
fn maybe_hog(target_ns: u64) {
    let now = now_ns();
    let i = HOG_INDEX.load(Ordering::Relaxed) as usize % HOG_US.len();
    let run_us = HOG_US[i];
    if target_ns <= now || (target_ns - now) / 1_000 < run_us + HOG_MARGIN_US {
        return;
    }
    HOG_INDEX.fetch_add(1, Ordering::Relaxed);
    HOGGED.fetch_add(1, Ordering::Relaxed);
    HOG_RUN_US.store(run_us as u32, Ordering::Release);
    // SAFETY: the hog's wake object, initialised at start. The hog has the
    // higher priority, so this preempts us until its run is over.
    let _ = unsafe { plat::nros_platform_wake_signal(hog_wake()) };
}

fn record(rc: i8, target_ns: u64) {
    PARKS.fetch_add(1, Ordering::Relaxed);
    match rc {
        0 => {
            SIGNALLED.fetch_add(1, Ordering::Relaxed);
        }
        1 => {
            let now = now_ns();
            if now < target_ns {
                EARLY.fetch_add(1, Ordering::Relaxed);
            } else {
                let n = LATE_N.fetch_add(1, Ordering::Relaxed) as usize;
                // SAFETY: only the executor's task writes, one park at a time.
                let late = unsafe { &mut *(&raw mut LATE) };
                if n < late.len() {
                    late[n] = ((now - target_ns) / 1_000) as u32;
                }
            }
        }
        _ => {}
    }
}

unsafe extern "C" fn rel_park(ctx: *mut core::ffi::c_void, deadline_us: u64) -> i8 {
    // The relative park's target as the executor meant it: from (about) now.
    let target_ns = now_ns() + deadline_us * 1_000;
    maybe_hog(target_ns);
    // SAFETY: `ctx` is the executor's wake object, as installed.
    let rc = unsafe { plat::nros_platform_wake_park_until_us(ctx, deadline_us) };
    record(rc, target_ns);
    rc
}

unsafe extern "C" fn abs_park(ctx: *mut core::ffi::c_void, deadline_abs_us: u64) -> i8 {
    let target_ns = deadline_abs_us * 1_000;
    maybe_hog(target_ns);
    // SAFETY: as `rel_park`.
    let rc = unsafe { plat::nros_platform_wake_park_until_abs_us(ctx, deadline_abs_us) };
    if rc >= 0 {
        record(rc, target_ns);
    }
    rc
}

// ---- The timer -----------------------------------------------------------

static mut RELEASE_NS: [u64; RELEASES + WARMUP] = [0; RELEASES + WARMUP];
static RELEASE_N: AtomicU32 = AtomicU32::new(0);

fn on_timer() {
    let n = RELEASE_N.load(Ordering::Relaxed) as usize;
    if n < RELEASES + WARMUP {
        // SAFETY: only the executor's task writes, one callback at a time.
        unsafe { (*(&raw mut RELEASE_NS))[n] = now_ns() };
        RELEASE_N.store(n as u32 + 1, Ordering::Relaxed);
    }
}

fn report(mode: &str) {
    let n = (LATE_N.load(Ordering::Relaxed) as usize).min(512);
    // SAFETY: the phase is over; nothing writes now.
    let late = unsafe { &mut (&mut *(&raw mut LATE))[..n] };
    late.sort_unstable();
    let pick = |q: usize| if n == 0 { 0 } else { late[(n - 1) * q / 100] };
    println!(
        "PARK_TIMING mode={} parks={} hogged={} expired={} signalled={} early={} max_late_us={} p50_late_us={} p90_late_us={}",
        mode,
        PARKS.load(Ordering::Relaxed),
        HOGGED.load(Ordering::Relaxed),
        n,
        SIGNALLED.load(Ordering::Relaxed),
        EARLY.load(Ordering::Relaxed),
        pick(100),
        pick(50),
        pick(90)
    );

    // SAFETY: as above.
    let rel = unsafe { &(&*(&raw const RELEASE_NS))[WARMUP..] };
    let period_ns = PERIOD_US * 1_000;
    let phase = |i: usize| rel[i] as i64 - (i as u64 * period_ns) as i64;
    let min = (0..rel.len()).map(phase).min().unwrap_or(0);
    let max = (0..rel.len()).map(phase).max().unwrap_or(0);
    let cum = phase(rel.len() - 1) - phase(0);
    println!(
        "RELEASE_TIMING mode={} releases={} spread_us={} cum_phase_us={}",
        mode,
        rel.len(),
        (max - min) / 1_000,
        cum / 1_000
    );
}

fn reset() {
    for c in [&PARKS, &HOGGED, &SIGNALLED, &EARLY, &LATE_N, &RELEASE_N] {
        c.store(0, Ordering::Relaxed);
    }
}

#[unsafe(no_mangle)]
extern "C" fn main() -> ! {
    let _ = Mps2An385::run_bare(Config::from_toml(CONFIG), |config| {
        nros_rmw_zenoh::register().expect("register the zenoh backend");
        let exec_config = ExecutorConfig::new(config.base.zenoh_locator)
            .domain_id(config.base.domain_id)
            .node_name("park_timing");
        let mut executor = Executor::open(&exec_config)?;

        // SAFETY: probes; the static buffers below must hold what they ask.
        unsafe {
            assert!(plat::nros_platform_wake_storage_size() <= core::mem::size_of::<[u64; 8]>());
            assert!(plat::nros_platform_task_storage_size() <= core::mem::size_of::<[u64; 16]>());
            assert_eq!(plat::nros_platform_wake_init(hog_wake()), 0);
        }
        spawn((&raw mut HOG_TASK).cast(), b"hog\0", HOG_PRIORITY, hog_task);
        spawn(
            (&raw mut SPIN_TASK).cast(),
            b"spin\0",
            SPINNER_PRIORITY,
            spinner_task,
        );

        // SAFETY: the port's own granularity probe.
        let granularity = unsafe { plat::nros_platform_wake_park_granularity_us() };
        assert!(port_park::install_port_park(
            &mut executor,
            rel_park,
            granularity
        ));
        executor.register_timer(nros::TimerDuration::from_micros(PERIOD_US), on_timer)?;

        println!("PARK_TIMING_READY period_us={}", PERIOD_US);
        for (mode, abs) in [("rel", false), ("abs", true)] {
            if abs {
                assert!(port_park::install_port_park_abs(&mut executor, abs_park));
            }
            // Settle on the new park, then measure from a clean slate.
            for _ in 0..3 {
                let _ = executor.spin_once(core::time::Duration::from_millis(1000));
            }
            reset();
            while (RELEASE_N.load(Ordering::Relaxed) as usize) < RELEASES + WARMUP {
                let _ = executor.spin_once(core::time::Duration::from_millis(1000));
            }
            report(mode);
        }

        // SAFETY: the port's record, static storage.
        let caps = unsafe { &*plat::nros_platform_sched_caps() };
        println!(
            "SCHED_CAPS abi={} park_abs={} rounding={} granularity_us={} in_use={}",
            caps.abi,
            caps.park_abs,
            caps.park_rounding,
            caps.park_granularity_us,
            executor.park_abs_in_use() as u8
        );
        println!(
            "PARK_TIMING_DONE hog_runs={}",
            HOG_RUNS.load(Ordering::Relaxed)
        );
        exit(EXIT_SUCCESS);

        #[allow(unreachable_code)]
        Ok::<(), nros::NodeError>(())
    });
    unreachable!()
}

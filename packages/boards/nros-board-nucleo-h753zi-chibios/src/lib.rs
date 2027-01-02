//! ST Nucleo-H753ZI (STM32H743/H753, Cortex-M7F) on ChibiOS/RT, and its Renode
//! twin (Renode 1.17.0's `nucleo_h753zi` platform).
//!
//! ChibiOS's own startup calls the image's `main`, which hands control to
//! [`NucleoH753zi::run`]: that starts the HAL and the kernel (the main thread
//! is the kernel's from then on) and runs the image's body. The kernel config
//! is the board's (`config/chconf.h`), mirroring the options a host flight
//! firmware runs its ChibiOS with; the build refuses a config that drifts from
//! them.
//!
//! ChibiOS is fetched through the SDK index (`nros setup --source chibios`),
//! never committed, and an image linking it is an internal test result: it is
//! never published.

#![no_std]

use core::fmt;

unsafe extern "C" {
    // GitHub #7728 -- not built for a host-owned kernel (the external-kernel
    // build): the host started the HAL and the kernel, and the archive
    // defines no call into either.
    #[cfg(not(nros_chibios_host_kernel))]
    fn nros_chibios_board_init();
    #[cfg(not(nros_chibios_host_kernel))]
    fn nros_chibios_board_init_at(start: u32);
    fn nros_chibios_raw_ticks() -> u32;
    fn nros_chibios_console_write(buf: *const u8, len: usize);
    /// `chThdExit` on the calling thread (`nros-platform-chibios`).
    fn nros_platform_task_exit();
    fn nros_chibios_park() -> !;
}

/// The board.
pub struct NucleoH753zi;

impl NucleoH753zi {
    /// Start the HAL and the kernel, open the console, then run `body` on the
    /// kernel's main thread. When `body` returns, the main thread parks; the
    /// kernel keeps running whatever threads `body` left.
    pub fn run(body: impl FnOnce()) -> ! {
        // SAFETY: called once, from `main`, before anything touches the kernel.
        #[cfg(not(nros_chibios_host_kernel))]
        unsafe {
            nros_chibios_board_init()
        };
        body();
        // SAFETY: the kernel is running (above).
        unsafe { nros_chibios_park() }
    }

    /// [`NucleoH753zi::run`], with the kernel's system time starting at
    /// `start` ticks instead of 0, so an image can cross the 32-bit wrap
    /// (about 71 min at 1 MHz) seconds after boot. Test images only, and not
    /// in an external-kernel build, whose host owns the kernel's start.
    #[cfg(not(nros_chibios_host_kernel))]
    pub fn run_from_systime(start: u32, body: impl FnOnce()) -> ! {
        // SAFETY: called once, from `main`, before anything touches the kernel.
        unsafe { nros_chibios_board_init_at(start) };
        body();
        // SAFETY: the kernel is running (above).
        unsafe { nros_chibios_park() }
    }

    /// The kernel's 32-bit system time, in ticks (1 MHz).
    #[must_use]
    pub fn raw_ticks() -> u32 {
        // SAFETY: reads the system timer; valid once the kernel runs.
        unsafe { nros_chibios_raw_ticks() }
    }
}

/// The board console (USART3, the ST-LINK virtual COM port).
pub struct Console;

impl fmt::Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        // SAFETY: a valid buffer of `s.len()` bytes; the serial driver copies it.
        unsafe { nros_chibios_console_write(s.as_ptr(), s.len()) };
        Ok(())
    }
}

/// Write one line to the console.
pub fn console_line(args: fmt::Arguments<'_>) {
    use fmt::Write as _;
    let _ = Console.write_fmt(args);
    let _ = Console.write_str("\r\n");
}

/// A panic's ending on this board when the image brings its own (`panic =
/// "own"`, the board's default): report it on the console and stop the thread
/// that panicked. The host firmware's other threads, and its kernel, keep
/// running. A generated entry's `#[panic_handler]` calls this (the descriptor's
/// `own_panic_root_extra`); a hand-written one may too.
pub fn stop_thread_on_panic(info: &core::panic::PanicInfo<'_>) -> ! {
    console_line(format_args!("nros: panicked: {info}"));
    // SAFETY: the platform's thread exit takes no argument and ends only the
    // calling thread.
    unsafe { nros_platform_task_exit() };
    // `chThdExit` does not return; a port whose exit did would park here.
    loop {
        core::hint::spin_loop();
    }
}

// GitHub #7728 / #7640 -- the board trait set, so an image's `nros::main!`
// can run on this board. `BoardEntry::run` is the board-owns-main road (the
// image's `main` calls it); `StartStopBoardEntry` is the host-owns-main road,
// where a host firmware that already started the HAL and the kernel calls the
// image's `nros_app_start` / `nros_app_stop` from one of its threads.

pub mod levels;

// GitHub #7728 -- the priority map, as the port computes it, for the image's
// own compile-time check (`nros::main!` emits a const assertion per pair of
// sched tasks against these).
include!(concat!(env!("OUT_DIR"), "/chibios_ceiling.rs"));

/// ChibiOS's lowest thread priority (`LOWPRIO`).
pub const LOWPRIO: u8 = 1;

/// The ChibiOS priority a sched task of `band` (0..=255) runs at: the band
/// compressed linearly onto `LOWPRIO..=PRIORITY_CEILING`, as the port's
/// `nros_chibios_map_priority` does. A band outside 0..=255 is clamped.
#[must_use]
pub const fn chibios_priority(band: i64) -> u8 {
    let b = if band < 0 {
        0
    } else if band > 255 {
        255
    } else {
        band
    };
    let span = (PRIORITY_CEILING - LOWPRIO) as i64;
    (LOWPRIO as i64 + b * span / 255) as u8
}

impl nros_platform::BoardInit for NucleoH753zi {
    /// Start the HAL and the kernel and open the console. Only the
    /// board-owns-main road calls it; under a host firmware the host has.
    fn init_hardware() {
        // SAFETY: called once, from `main`, before anything touches the kernel.
        #[cfg(not(nros_chibios_host_kernel))]
        unsafe {
            nros_chibios_board_init()
        };
    }
}

impl nros_platform::BoardPrint for NucleoH753zi {
    fn println(args: fmt::Arguments<'_>) {
        console_line(args);
    }
}

impl nros_platform::BoardExit for NucleoH753zi {
    /// No process to leave: park the calling thread, as `run` does.
    fn exit_success() -> ! {
        // SAFETY: the kernel is running.
        unsafe { nros_chibios_park() }
    }
    fn exit_failure() -> ! {
        console_line(format_args!("nros: exit_failure"));
        // SAFETY: the kernel is running.
        unsafe { nros_chibios_park() }
    }
}

impl nros_platform::BoardEntry for NucleoH753zi {
    /// The board owns `main`: start the HAL and the kernel, then run the
    /// image's one sched task through the same level body the start/stop
    /// road uses, on a task of its own, and park `main`.
    fn run<F, E>(setup: F) -> Result<(), E>
    where
        F: FnOnce(&mut nros_platform::RuntimeCtx<'_>) -> Result<(), E>,
        E: core::fmt::Debug,
    {
        <Self as nros_platform::BoardInit>::init_hardware();
        let exec_cfg = nros::ExecutorConfig::resolve(
            nros::BootConfig::default().over_board_defaults("", 0, "nros_app"),
        );
        let exec = match nros::Executor::open(&exec_cfg) {
            Ok(e) => e,
            Err(err) => {
                console_line(format_args!("nros: Executor::open failed ({err:?})"));
                <Self as nros_platform::BoardExit>::exit_failure();
            }
        };
        let mut crt = nros::node_runtime::ExecutorNodeRuntime::from_executor(exec);
        {
            let mut ctx = nros_platform::RuntimeCtx::with_runtime(&mut crt);
            if let Err(e) = setup(&mut ctx) {
                console_line(format_args!("nros: application error: {e:?}"));
                return Err(e);
            }
        }
        loop {
            let budget = nros_platform::NodeDispatchRuntime::entry_spin_budget_ms(&crt);
            if let Err(err) = nros_platform::NodeDispatchRuntime::spin_once(&mut crt, budget) {
                console_line(format_args!("nros: spin_once error: {err:?}"));
                <Self as nros_platform::BoardExit>::exit_failure();
            }
        }
    }
}

impl nros_platform::StartStopBoardEntry for NucleoH753zi {
    type Running = levels::Running;

    fn start<F, E>(
        deploy: &nros_platform::DeployOverlay,
        sched_tasks: &'static [nros_platform::SchedTaskSpec<'static>],
        setup: F,
    ) -> Result<levels::Running, nros_platform::StartError<E>>
    where
        F: Fn(&mut nros_platform::RuntimeCtx<'_>) -> Result<(), E> + Send + Sync + 'static,
        E: core::fmt::Debug + Send + 'static,
    {
        levels::start::<Self, F, E>(deploy, sched_tasks, setup)
    }

    fn stop(running: levels::Running) {
        levels::stop(running);
    }
}

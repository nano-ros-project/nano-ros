//! The sched-task level runner and the start/stop entry body, over the
//! platform ABI alone.
//!
//! Every thread here is a `nros_platform_task_init` task, every lock the
//! port's recursive mutex, every wait its park, so nothing in this file names
//! ChibiOS: it is the body any board whose kernel is reached only through the
//! platform ABI can use, and lives in this board until a second one wants it.
//!
//! The shape is the Linux board's (`nros-board-linux`, `levels_lifecycle`):
//!
//! - each sched task is one LEVEL over the core's one executor
//!   ([`nros::levels::LevelCore`]);
//! - the least urgent level (the boot level) owns the session and runs on a
//!   thread of its own, which opens the executor, runs its own setup, then
//!   starts every other level one at a time, each only after the one before
//!   has set up, so no two setups overlap on the session;
//! - [`start`] returns once every level is up, and [`stop`] raises the stop
//!   flag, wakes every level, and joins the boot thread, which joins the
//!   other levels and closes the session on its way out.
//!
//! A host that owns `main` and the kernel calls these through the image's
//! `nros_app_start` / `nros_app_stop`; nothing here initialises the kernel.

extern crate alloc;

use alloc::{boxed::Box, vec::Vec};
use core::{
    cell::UnsafeCell,
    ffi::c_void,
    sync::atomic::{AtomicBool, AtomicU8, Ordering::SeqCst},
};

use nros::{levels::LevelCore, node_runtime::ExecutorNodeRuntime};
use nros_platform::{
    BoardPrint, DeployOverlay, RuntimeCtx, SchedTaskSpec, SchedTaskSpinGap, StartError,
};
use nros_platform_cffi::generated::{
    NROS_PLATFORM_PRIORITY_INHERIT, NROS_PLATFORM_PRIORITY_MAX, nros_platform_task_attr_t,
};

unsafe extern "C" {
    fn nros_platform_task_attr_init(attr: *mut nros_platform_task_attr_t);
    fn nros_platform_task_init(
        task: *mut c_void,
        attr: *mut c_void,
        entry: Option<unsafe extern "C" fn(*mut c_void) -> *mut c_void>,
        arg: *mut c_void,
    ) -> i8;
    fn nros_platform_task_join(task: *mut c_void) -> i8;
    fn nros_platform_task_storage_size() -> usize;
    fn nros_platform_sleep_ms(ms: usize);
    fn nros_platform_current_task_id() -> usize;
    fn nros_platform_mutex_rec_storage_size() -> usize;
    fn nros_platform_mutex_rec_init(m: *mut c_void) -> i8;
    fn nros_platform_mutex_rec_lock(m: *mut c_void) -> i8;
    fn nros_platform_mutex_rec_unlock(m: *mut c_void) -> i8;
    fn nros_platform_wake_park_until_us(w: *mut c_void, deadline_us: u64) -> i8;
    fn nros_platform_wake_park_granularity_us() -> u64;
}

/// The least urgent sched task: the boot level, which owns the session.
fn boot_index(sched_tasks: &[SchedTaskSpec<'_>]) -> usize {
    sched_tasks
        .iter()
        .enumerate()
        .min_by_key(|(_, t)| t.priority)
        .map_or(0, |(i, _)| i)
}

/// A sched task's priority in the ABI's normalised band. `0` (or less) states
/// none, so the task keeps its creator's.
fn band_priority(t: &SchedTaskSpec<'_>) -> i32 {
    if t.priority <= 0 {
        NROS_PLATFORM_PRIORITY_INHERIT
    } else {
        t.priority.min(i64::from(NROS_PLATFORM_PRIORITY_MAX)) as i32
    }
}

/// One platform task's opaque storage, kept until it is joined.
struct Task(Box<[u64]>);

impl Task {
    /// Spawn `entry(arg)` as a platform task with `t`'s stack and priority.
    fn spawn(
        t: &SchedTaskSpec<'_>,
        entry: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
        arg: *mut c_void,
    ) -> Result<Self, i8> {
        // SAFETY: a pure size query of the linked port.
        let words = unsafe { nros_platform_task_storage_size() }
            .div_ceil(8)
            .max(1);
        let mut storage: Box<[u64]> = alloc::vec![0u64; words].into_boxed_slice();
        let mut attr = core::mem::MaybeUninit::<nros_platform_task_attr_t>::uninit();
        // SAFETY: the port initialises every field.
        unsafe { nros_platform_task_attr_init(attr.as_mut_ptr()) };
        // SAFETY: initialised above.
        let mut attr = unsafe { attr.assume_init() };
        attr.stack_bytes = t.stack_bytes;
        attr.priority = band_priority(t);
        // SAFETY: `storage` is the port's task size, kept until the join;
        // `attr` lives across the call; `arg` is the entry's to own.
        let rc = unsafe {
            nros_platform_task_init(
                storage.as_mut_ptr().cast(),
                (&mut attr as *mut nros_platform_task_attr_t).cast(),
                Some(entry),
                arg,
            )
        };
        if rc == 0 { Ok(Self(storage)) } else { Err(rc) }
    }

    fn join(mut self) {
        // SAFETY: the storage `spawn` initialised, joined once (consumes self).
        let _ = unsafe { nros_platform_task_join(self.0.as_mut_ptr().cast()) };
    }
}

/// Install the port's microsecond park on `crt`'s executor. Advisory: a port
/// with no park keeps the millisecond wait.
fn install_park(crt: &mut ExecutorNodeRuntime) {
    // SAFETY: a pure query of the linked port.
    let granularity = unsafe { nros_platform_wake_park_granularity_us() };
    let _ = nros::port_park::install_port_park(
        crt.executor_mut(),
        nros_platform_wake_park_until_us,
        granularity,
    );
}

unsafe extern "C" {
    fn nros_chibios_priority_ceiling() -> u32;
    fn nros_chibios_mapped_priority(band: i32) -> u32;
    fn nros_chibios_stack_peak(used: *mut usize, size: *mut usize) -> i32;
}

// GitHub #8184.
/// Print how deep the calling level's stack went during its setup, which is
/// the level stack's peak, against the stack it was given: what a user sizes
/// `stack_bytes` from. Printed only where the kernel paints stacks
/// (`CH_DBG_FILL_THREADS`); otherwise there is nothing to read.
fn report_stack_peak<B: BoardPrint>(name: &str) {
    let (mut used, mut size) = (0usize, 0usize);
    // SAFETY: a read of the calling thread's own working area.
    if unsafe { nros_chibios_stack_peak(&mut used, &mut size) } == 0 {
        B::println(format_args!(
            "nros: sched task `{name}` stack peak {used} of {size} bytes"
        ));
    }
}

// GitHub #7728.
/// The boot report: the port's priority ceiling and the ChibiOS priority each
/// level runs at under it, so a host integrator reads off the console where
/// nano-ros sits among the host's own threads. A level at band `0` inherits
/// its starter's priority, capped at the ceiling.
fn report_priorities<B: BoardPrint>(sched_tasks: &[SchedTaskSpec<'_>]) {
    // SAFETY: both read constants of the compiled port.
    let ceiling = unsafe { nros_chibios_priority_ceiling() };
    B::println(format_args!("nros: chibios priority ceiling {ceiling}"));
    for t in sched_tasks {
        let band = band_priority(t);
        if band <= 0 {
            B::println(format_args!(
                "nros: level {} inherits its starter's priority (at most {ceiling})",
                t.name
            ));
        } else {
            // SAFETY: as above.
            let prio = unsafe { nros_chibios_mapped_priority(band) };
            B::println(format_args!(
                "nros: level {} priority {band} runs at chibios priority {prio}",
                t.name
            ));
        }
    }
}

/// What [`start`] waits on: the boot thread says how bring-up ended.
struct Handoff<E> {
    /// 0 coming up, 1 every level up, 2 failed.
    state: AtomicU8,
    core: UnsafeCell<Option<LevelCore>>,
    err: UnsafeCell<Option<StartError<E>>>,
}

// SAFETY: `core` and `err` are written by the boot thread before `state` is
// released to 1 or 2, and read by `start` only after it observes that.
unsafe impl<E: Send> Sync for Handoff<E> {}

const UP_PENDING: u8 = 0;
const UP_RUNNING: u8 = 1;
const UP_FAILED: u8 = 2;

/// The boot thread's argument.
struct BootCtx<B, F, E: 'static> {
    deploy: DeployOverlay,
    sched_tasks: &'static [SchedTaskSpec<'static>],
    setup: F,
    stop: &'static AtomicBool,
    up: &'static Handoff<E>,
    _board: core::marker::PhantomData<fn() -> B>,
}

/// A spawned level's argument.
struct LevelCtx<B, F: 'static> {
    core: LevelCore,
    sched_task: &'static SchedTaskSpec<'static>,
    level: u8,
    setup: &'static F,
    stop: &'static AtomicBool,
    /// 0 setting up, 1 set up, 2 failed.
    state: &'static AtomicU8,
    _board: core::marker::PhantomData<fn() -> B>,
}

/// A running image: what [`stop`] needs.
pub struct Running {
    stop: &'static AtomicBool,
    core: LevelCore,
    boot: Task,
}

// SAFETY: `boot` is task storage only the stopping thread touches (to join);
// the stop flag is atomic and `LevelCore` is `Send`.
unsafe impl Send for Running {}

/// Bring the image up on threads of its own and return once every level is
/// running. On `Err` nothing is left running and the session is closed.
pub fn start<B, F, E>(
    deploy: &DeployOverlay,
    sched_tasks: &'static [SchedTaskSpec<'static>],
    setup: F,
) -> Result<Running, StartError<E>>
where
    B: BoardPrint + 'static,
    F: Fn(&mut RuntimeCtx<'_>) -> Result<(), E> + Send + Sync + 'static,
    E: core::fmt::Debug + Send + 'static,
{
    let Some(boot_task) = sched_tasks.get(boot_index(sched_tasks)) else {
        B::println(format_args!("nros: no sched tasks: nothing to start"));
        return Err(StartError::Board("no sched tasks"));
    };
    report_priorities::<B>(sched_tasks);
    // One start per process (the entry's `RunningSlot`), so these live for
    // the image's life.
    let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let up: &'static Handoff<E> = Box::leak(Box::new(Handoff {
        state: AtomicU8::new(UP_PENDING),
        core: UnsafeCell::new(None),
        err: UnsafeCell::new(None),
    }));
    let ctx = Box::into_raw(Box::new(BootCtx::<B, F, E> {
        deploy: *deploy,
        sched_tasks,
        setup,
        stop,
        up,
        _board: core::marker::PhantomData,
    }));
    let boot = match Task::spawn(boot_task, boot_entry::<B, F, E>, ctx.cast()) {
        Ok(t) => t,
        Err(rc) => {
            // SAFETY: the task did not start, so the context is still ours.
            drop(unsafe { Box::from_raw(ctx) });
            B::println(format_args!(
                "nros: the boot level's task did not start ({rc})"
            ));
            return Err(StartError::Board("the boot level's task did not start"));
        }
    };
    loop {
        match up.state.load(SeqCst) {
            UP_RUNNING => {
                // SAFETY: written before the release to RUNNING.
                let core = unsafe { (*up.core.get()).take() };
                return match core {
                    Some(core) => Ok(Running { stop, core, boot }),
                    None => {
                        boot.join();
                        Err(StartError::Board("the boot level reported no core"))
                    }
                };
            }
            UP_FAILED => {
                boot.join();
                // SAFETY: written before the release to FAILED, and the boot
                // thread has ended (joined above).
                let err = unsafe { (*up.err.get()).take() };
                return Err(err.unwrap_or(StartError::Board("the boot level failed")));
            }
            // SAFETY: a plain sleep of the calling task.
            _ => unsafe { nros_platform_sleep_ms(1) },
        }
    }
}

/// Stop a running image: raise the stop flag, wake every level, and join the
/// boot thread, which joins the others and closes the session. Returns once
/// nothing of the image runs.
pub fn stop(running: Running) {
    running.stop.store(true, SeqCst);
    running.core.wake_all();
    running.boot.join();
}

unsafe extern "C" fn boot_entry<B, F, E>(arg: *mut c_void) -> *mut c_void
where
    B: BoardPrint + 'static,
    F: Fn(&mut RuntimeCtx<'_>) -> Result<(), E> + Send + Sync + 'static,
    E: core::fmt::Debug + Send + 'static,
{
    // SAFETY: `start` handed this task the box and keeps no copy.
    let ctx = unsafe { Box::from_raw(arg.cast::<BootCtx<B, F, E>>()) };
    let BootCtx {
        deploy,
        sched_tasks,
        setup,
        stop,
        up,
        ..
    } = *ctx;
    let setup: &'static F = Box::leak(Box::new(setup));
    if let Err(e) = lifecycle::<B, F, E>(&deploy, sched_tasks, setup, stop, up) {
        // SAFETY: `start` reads `err` only after observing FAILED.
        unsafe { *up.err.get() = Some(e) };
        up.state.store(UP_FAILED, SeqCst);
    }
    core::ptr::null_mut()
}

/// The boot level's whole life: open, set up, start the other levels, spin
/// until stopped, stop and join them, close.
fn lifecycle<B, F, E>(
    deploy: &DeployOverlay,
    sched_tasks: &'static [SchedTaskSpec<'static>],
    setup: &'static F,
    stop: &'static AtomicBool,
    up: &'static Handoff<E>,
) -> Result<(), StartError<E>>
where
    B: BoardPrint + 'static,
    F: Fn(&mut RuntimeCtx<'_>) -> Result<(), E> + Send + Sync + 'static,
    E: core::fmt::Debug + Send + 'static,
{
    let n = sched_tasks.len();
    if n > nros::MAX_LEVELS {
        B::println(format_args!(
            "nros: {n} sched tasks is past the {} levels a core holds",
            nros::MAX_LEVELS
        ));
        return Err(StartError::Board("more sched tasks than a core has levels"));
    }
    let baked = deploy
        .boot_config
        .map(nros::BootConfig::from_baked)
        .unwrap_or_default();
    let exec_cfg = nros::ExecutorConfig::resolve(baked.over_board_defaults(
        deploy.locator.unwrap_or(""),
        deploy.domain_id.unwrap_or(0),
        deploy.node_name.unwrap_or("nros_app"),
    ));
    let exec = match nros::Executor::open(&exec_cfg) {
        Ok(e) => e,
        Err(err) => {
            B::println(format_args!("nros: Executor::open failed ({err:?})"));
            return Err(StartError::Board("the RMW session did not open"));
        }
    };
    let mut boot_crt = ExecutorNodeRuntime::from_executor(exec);

    let level_of =
        |i: usize| nros::sched_task_level_by(n, i, false, |j| sched_tasks[j].priority).unwrap_or(0);
    let bi = boot_index(sched_tasks);
    let boot_task = &sched_tasks[bi];
    let _ = boot_crt.executor_mut().set_active_groups(boot_task.groups);
    install_park(&mut boot_crt);

    // The executor's lock, before a second thread can reach it: the port's
    // recursive priority-inheriting mutex and its task identity. One level
    // needs none. The mutex lives for the image.
    let mutex: *mut c_void = if n > 1 {
        // SAFETY: a pure size query of the linked port.
        let words = unsafe { nros_platform_mutex_rec_storage_size() }
            .div_ceil(8)
            .max(1);
        let m: &'static mut [u64] = Box::leak(alloc::vec![0u64; words].into_boxed_slice());
        let mp = m.as_mut_ptr().cast::<c_void>();
        // SAFETY: `words` writable words, leaked for the image.
        if unsafe { nros_platform_mutex_rec_init(mp) } != 0 {
            close::<B>(boot_crt);
            return Err(StartError::Board("the executor lock was not installed"));
        }
        mp
    } else {
        core::ptr::null_mut()
    };
    // SAFETY: no second thread can reach the runtime yet; the mutex was
    // initialised above (or is unused with one level); the port's task id
    // names the calling task.
    let core = match unsafe {
        LevelCore::new(
            boot_crt,
            u8::try_from(n).unwrap_or(u8::MAX),
            level_of(bi),
            mutex,
            nros_platform_mutex_rec_lock,
            nros_platform_mutex_rec_unlock,
            nros_platform_current_task_id,
        )
    } {
        Ok(c) => c,
        Err(e) => {
            B::println(format_args!("nros: the level runtime refused: {e:?}"));
            return Err(StartError::Board("the level runtime refused"));
        }
    };

    // The boot level's setup first.
    // SAFETY: the runtime reference lives inside the closure only.
    let rc = unsafe {
        core.with_runtime(|crt| {
            let mut ctx = RuntimeCtx::with_runtime(crt);
            setup(&mut ctx)
        })
    };
    if let Err(e) = rc {
        B::println(format_args!(
            "nros: boot sched task `{}` setup failed: {e:?}",
            boot_task.name
        ));
        // SAFETY: no other level was started.
        close::<B>(unsafe { core.into_runtime() });
        return Err(StartError::Setup(e));
    }
    report_stack_peak::<B>(boot_task.name);

    // Every other level, one at a time.
    let mut workers: Vec<Task> = Vec::new();
    let mut failed = false;
    for (i, sched_task) in sched_tasks.iter().enumerate() {
        if i == bi {
            continue;
        }
        let state: &'static AtomicU8 = Box::leak(Box::new(AtomicU8::new(0)));
        let lctx = Box::into_raw(Box::new(LevelCtx::<B, F> {
            core,
            sched_task,
            level: level_of(i),
            setup,
            stop,
            state,
            _board: core::marker::PhantomData,
        }));
        match Task::spawn(sched_task, level_entry::<B, F, E>, lctx.cast()) {
            Ok(t) => workers.push(t),
            Err(rc) => {
                // SAFETY: the task did not start, so the context is ours.
                drop(unsafe { Box::from_raw(lctx) });
                B::println(format_args!(
                    "nros: sched task `{}` did not start ({rc})",
                    sched_task.name
                ));
                failed = true;
                break;
            }
        }
        while state.load(SeqCst) == 0 {
            // SAFETY: a plain sleep of the calling task.
            unsafe { nros_platform_sleep_ms(1) };
        }
        if state.load(SeqCst) == 2 {
            failed = true;
            break;
        }
    }

    if !failed {
        B::println(format_args!(
            "nros: multi-level run — {n} level(s) over one executor"
        ));
        // SAFETY: the boot level's task, no runtime borrow live.
        unsafe { core.set_boot_cadence_us(boot_task.spin_period_us) };
        // SAFETY: as above.
        let budget = unsafe { core.entry_spin_budget() };
        let mut gap = SchedTaskSpinGap::new(boot_task.spin_period_us);
        // Every level is up: `start` returns now.
        // SAFETY: `start` reads `core` only after observing RUNNING.
        unsafe { *up.core.get() = Some(core) };
        up.state.store(UP_RUNNING, SeqCst);
        while !stop.load(SeqCst) {
            let iter = gap.mark();
            // SAFETY: this is the boot level's task.
            unsafe { core.spin_boot_once(budget) };
            gap.after_spin(iter);
        }
    }
    stop.store(true, SeqCst);
    core.wake_all();
    for w in workers {
        w.join();
    }
    // SAFETY: every other level's task was joined above.
    close::<B>(unsafe { core.into_runtime() });
    if failed {
        return Err(StartError::Board("a sched task failed to start"));
    }
    Ok(())
}

unsafe extern "C" fn level_entry<B, F, E>(arg: *mut c_void) -> *mut c_void
where
    B: BoardPrint + 'static,
    F: Fn(&mut RuntimeCtx<'_>) -> Result<(), E> + Send + Sync + 'static,
    E: core::fmt::Debug + Send + 'static,
{
    // SAFETY: the boot level handed this task the box and keeps no copy.
    let c = unsafe { Box::from_raw(arg.cast::<LevelCtx<B, F>>()) };
    // SAFETY: once, on this level's own task.
    let worker = match unsafe { c.core.open_level(c.level) } {
        Ok(w) => w,
        Err(e) => {
            B::println(format_args!(
                "nros: sched task `{}` did not open as level {}: {e:?}",
                c.sched_task.name, c.level
            ));
            c.state.store(2, SeqCst);
            return core::ptr::null_mut();
        }
    };
    // SAFETY: the runtime reference lives inside the closure.
    let rc = unsafe {
        c.core.with_runtime(|crt| {
            let _ = crt.executor_mut().set_active_groups(c.sched_task.groups);
            let mut ctx = RuntimeCtx::with_runtime(crt);
            (c.setup)(&mut ctx)
        })
    };
    if let Err(e) = rc {
        B::println(format_args!(
            "nros: sched task `{}` setup failed: {e:?}",
            c.sched_task.name
        ));
        c.state.store(2, SeqCst);
        return core::ptr::null_mut();
    }
    report_stack_peak::<B>(c.sched_task.name);
    c.state.store(1, SeqCst);
    // SAFETY: on this level's own task, no runtime borrow live.
    let budget = unsafe { c.core.entry_spin_budget() };
    let mut gap = SchedTaskSpinGap::new(c.sched_task.spin_period_us);
    while !c.stop.load(SeqCst) {
        let iter = gap.mark();
        // SAFETY: `worker` is this task's, from `open_level`.
        unsafe { c.core.spin_level_once(worker, budget) };
        gap.after_spin(iter);
    }
    core::ptr::null_mut()
}

/// Close the session through the runtime (owned components' shutdown first).
fn close<B: BoardPrint>(mut crt: ExecutorNodeRuntime) {
    if let Err(e) = crt.close() {
        B::println(format_args!("nros: closing the RMW session failed: {e:?}"));
    }
}

//! rclc's lifecycle API, `<rclc_lifecycle/rclc_lifecycle.h>`.
//!
//! A node becomes a managed node with `rclc_make_node_a_lifecycle_node`, and
//! its transition callbacks are `int (*)(void)` functions registered per id,
//! exactly as a stock rclc program writes them. A C component calls it from
//! its configure function on the node it is given.
//!
//! The machine itself is the node's own machine in the executor's lifecycle
//! table, the one a launch file's `<lifecycle_node>` also gives a node, and
//! its five services are served under the node's name as soon as it exists.
//! `rclc_lifecycle_init_*_server` therefore serve nothing new: they check that
//! the services they name are there, on the executor the caller names. The
//! exception is a node from `rclc_node_init_default`, which no executor has
//! bound: the first of them binds it to the executor it names, and that is
//! when its machine and services are made.
//!
//! The machine calls back through six trampolines whose context is the
//! caller's `rclc_lifecycle_node_t`, so that struct must stay at one address
//! for as long as the node can transition (upstream's
//! `rclc_lifecycle_service_context_t` points at it for the same reason).

#![cfg(feature = "rmw-cffi")]

use core::ffi::{c_int, c_void};

use nros_core::lifecycle::{apply_transition, can_transition};
use nros_node::{
    LifecycleState, LifecycleTransition, TransitionResult,
    lifecycle::{LifecycleCallbackSlot, LifecycleError},
};

use crate::{
    allocator::rcl_allocator_t,
    error::*,
    executor::{get_executor, rclc_executor_t},
    lifecycle::rcl_lifecycle_state_machine_t,
    node::rcl_node_t,
};

/// One past the highest key a callback can be registered under (upstream's
/// value: the highest transition id is 99).
pub const RCLC_LIFECYCLE_MAX_NUMBER_OF_STATES: usize = 100;

/// The key `rclc_lifecycle_register_callback` takes for an on-error callback:
/// `lifecycle_msgs/msg/State` `TRANSITION_STATE_ERRORPROCESSING`. No
/// transition id is 15, so it names the error-processing callback alone.
/// The on-shutdown callbacks are keyed by the three shutdown transition ids,
/// `RCLC_LIFECYCLE_TRANSITION_SHUTDOWN_{UNCONFIGURED,INACTIVE,ACTIVE}`.
pub const RCLC_LIFECYCLE_ON_ERROR_KEY: u32 = 15;

/// A lifecycle callback: `RCL_RET_OK` is success, anything else failure.
pub type rclc_lifecycle_transition_callback_t = Option<unsafe extern "C" fn() -> c_int>;

/// The callbacks of one lifecycle node, keyed by transition id (and
/// [`RCLC_LIFECYCLE_ON_ERROR_KEY`] for on-error).
#[repr(C)]
pub struct rclc_lifecycle_callback_map_t {
    /// Whether a callback is registered under each key.
    pub goal_states: [bool; RCLC_LIFECYCLE_MAX_NUMBER_OF_STATES],
    /// The callback registered under each key.
    pub fun_ptrs: [rclc_lifecycle_transition_callback_t; RCLC_LIFECYCLE_MAX_NUMBER_OF_STATES],
}

/// A lifecycle node: a node with its own state machine, its five services
/// and its callbacks.
#[repr(C)]
pub struct rclc_lifecycle_node_t {
    /// The node the lifecycle node was made from.
    pub node: *mut rcl_node_t,
    /// The state machine handle the caller passed; the machine itself is the
    /// node's own, in its executor.
    pub state_machine: *mut rcl_lifecycle_state_machine_t,
    /// The registered callbacks.
    pub callbacks: rclc_lifecycle_callback_map_t,
    /// Whether the node publishes its transitions.
    pub publish_transitions: bool,
    /// Internal: the state the node's machine is in, followed through every
    /// transition, since the machine cannot be read while it runs a callback.
    pub followed_state: u8,
    /// Internal: the result `rclc_lifecycle_change_state` already got from
    /// the callback, which ran before the machine was borrowed;
    /// [`NO_STAGED_RESULT`] when none is waiting.
    pub staged_result: u8,
}

/// `staged_result` when no result is waiting.
const NO_STAGED_RESULT: u8 = u8::MAX;

/// What `rclc_lifecycle_init_*_server` takes: the lifecycle node the services
/// belong to.
#[repr(C)]
pub struct rclc_lifecycle_service_context_t {
    /// The lifecycle node.
    pub lifecycle_node: *mut rclc_lifecycle_node_t,
}

/// A zero-initialized state machine, to pass to
/// `rclc_make_node_a_lifecycle_node`.
#[unsafe(no_mangle)]
pub extern "C" fn rcl_lifecycle_get_zero_initialized_state_machine() -> rcl_lifecycle_state_machine_t
{
    rcl_lifecycle_state_machine_t::default()
}

/// The executor `node` is bound to, and its id there (`RCL_RET_INVALID_ARGUMENT`
/// for NULL, `RCL_RET_NOT_INIT` for an unbound node).
unsafe fn bound(
    node: *const rcl_node_t,
) -> Result<(*mut rclc_executor_t, nros_node::executor::NodeId), rcl_ret_t> {
    unsafe { crate::lifecycle::service_backed::node_scope(node) }
}

fn refuse(call: &str, why: core::fmt::Arguments<'_>, code: rcl_ret_t) -> rcl_ret_t {
    nros_log::log_error!(nros_log::get_logger("nros-c"), "{}: {}", call, why);
    code
}

/// The callback key a transition runs, and the transition it is.
fn key_for(
    slot: LifecycleCallbackSlot,
    state: LifecycleState,
) -> Option<(u32, LifecycleTransition)> {
    let t = match slot {
        LifecycleCallbackSlot::Configure => LifecycleTransition::Configure,
        LifecycleCallbackSlot::Activate => LifecycleTransition::Activate,
        LifecycleCallbackSlot::Deactivate => LifecycleTransition::Deactivate,
        LifecycleCallbackSlot::Cleanup => LifecycleTransition::Cleanup,
        LifecycleCallbackSlot::Shutdown => match state {
            LifecycleState::Unconfigured => LifecycleTransition::ShutdownUnconfigured,
            LifecycleState::Inactive => LifecycleTransition::ShutdownInactive,
            LifecycleState::Active => LifecycleTransition::ShutdownActive,
            _ => return None,
        },
        LifecycleCallbackSlot::Error => {
            return Some((
                RCLC_LIFECYCLE_ON_ERROR_KEY,
                LifecycleTransition::ErrorRecovery,
            ));
        }
    };
    Some((t as u32, t))
}

/// The registered callback for `key`, run with no reference to the
/// lifecycle node live, so the callback may read it.
unsafe fn call(ln: *mut rclc_lifecycle_node_t, key: u32) -> TransitionResult {
    let k = key as usize;
    // SAFETY: `ln` is the caller's live lifecycle node; the copies end the
    // reads before the callback runs.
    let (registered, f) = unsafe { ((*ln).callbacks.goal_states[k], (*ln).callbacks.fun_ptrs[k]) };
    match f {
        Some(f) if registered => {
            if unsafe { f() } == RCL_RET_OK {
                TransitionResult::Success
            } else {
                TransitionResult::Failure
            }
        }
        _ => TransitionResult::Success,
    }
}

/// The machine's callback for `slot`: the result `rclc_lifecycle_change_state`
/// staged, or (a transition the executor drives, such as `~/change_state`)
/// the user's callback run here. Either way, the followed state moves.
unsafe fn run(ctx: *mut c_void, slot: LifecycleCallbackSlot) -> u8 {
    if ctx.is_null() {
        return TransitionResult::Success as u8;
    }
    let ln = ctx as *mut rclc_lifecycle_node_t;
    // SAFETY: the context is the caller's live lifecycle node.
    let (followed, staged) = unsafe { ((*ln).followed_state, (*ln).staged_result) };
    let state = LifecycleState::from_u8(followed).unwrap_or(LifecycleState::Unconfigured);
    let Some((key, transition)) = key_for(slot, state) else {
        return TransitionResult::Success as u8;
    };
    let result = if staged != NO_STAGED_RESULT {
        unsafe { (*ln).staged_result = NO_STAGED_RESULT };
        TransitionResult::from_u8(staged).unwrap_or(TransitionResult::Error)
    } else {
        unsafe { call(ln, key) }
    };
    unsafe { (*ln).followed_state = apply_transition(state, transition, result) as u8 };
    result as u8
}

unsafe extern "C" fn on_configure(ctx: *mut c_void) -> u8 {
    unsafe { run(ctx, LifecycleCallbackSlot::Configure) }
}
unsafe extern "C" fn on_activate(ctx: *mut c_void) -> u8 {
    unsafe { run(ctx, LifecycleCallbackSlot::Activate) }
}
unsafe extern "C" fn on_deactivate(ctx: *mut c_void) -> u8 {
    unsafe { run(ctx, LifecycleCallbackSlot::Deactivate) }
}
unsafe extern "C" fn on_cleanup(ctx: *mut c_void) -> u8 {
    unsafe { run(ctx, LifecycleCallbackSlot::Cleanup) }
}
unsafe extern "C" fn on_shutdown(ctx: *mut c_void) -> u8 {
    unsafe { run(ctx, LifecycleCallbackSlot::Shutdown) }
}
unsafe extern "C" fn on_error(ctx: *mut c_void) -> u8 {
    unsafe { run(ctx, LifecycleCallbackSlot::Error) }
}

/// Make `node` a lifecycle node: give it its own state machine and serve
/// its lifecycle services under its name (`/<node>/get_state` and so on).
///
/// A node bound to an executor (`rclc_executor_node_init`, or the node a
/// component's configure function is given) gets its machine and services at
/// once. A node from `rclc_node_init_default`, which no executor has bound
/// yet, gets them from the first `rclc_lifecycle_init_*_server`, which binds
/// it to the executor that call names, as rclc's own example orders the calls;
/// until then its state is unconfigured and it cannot transition. A node that
/// is not initialized is refused (`RCL_RET_NOT_INIT`). A node the launch file
/// already made a managed node keeps that machine, and this call attaches to
/// it. `enable_communication_interface = false` is
/// refused (`RCL_RET_UNSUPPORTED`): a node's machine and its services are one
/// thing here, so a machine without them cannot be made.
///
/// Every registered callback is cleared, so register them after this call.
/// `lifecycle_node` must stay at one address while the node can transition.
///
/// # Safety
/// Every non-NULL pointer must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_make_node_a_lifecycle_node(
    lifecycle_node: *mut rclc_lifecycle_node_t,
    node: *mut rcl_node_t,
    state_machine: *mut rcl_lifecycle_state_machine_t,
    allocator: *mut rcl_allocator_t,
    enable_communication_interface: bool,
) -> rcl_ret_t {
    const CALL: &str = "rclc_make_node_a_lifecycle_node";
    if lifecycle_node.is_null() || node.is_null() || allocator.is_null() {
        return RCL_RET_INVALID_ARGUMENT;
    }
    if !enable_communication_interface {
        return refuse(
            CALL,
            format_args!(
                "a lifecycle node without its services is not supported: its machine and its \
                 five services are made together; pass enable_communication_interface = true"
            ),
            RCL_RET_UNSUPPORTED,
        );
    }
    let ln = unsafe { &mut *lifecycle_node };
    ln.node = node;
    ln.state_machine = state_machine;
    ln.publish_transitions = enable_communication_interface;
    ln.callbacks.goal_states = [false; RCLC_LIFECYCLE_MAX_NUMBER_OF_STATES];
    ln.callbacks.fun_ptrs = [None; RCLC_LIFECYCLE_MAX_NUMBER_OF_STATES];
    ln.followed_state = LifecycleState::Unconfigured as u8;
    ln.staged_result = NO_STAGED_RESULT;
    match unsafe { bound(node) } {
        Ok((executor, id)) => unsafe { attach(CALL, lifecycle_node, executor, id) },
        // GitHub #8151 -- rclc's own order: the node comes from
        // `rclc_node_init_default` and meets its executor only at
        // `rclc_lifecycle_init_*_server`. Its machine and services wait for
        // that executor.
        Err(RCL_RET_NOT_INIT) if unsafe { is_legacy_node(node) } => {
            if crate::node::mark_lifecycle_pending(node) {
                RCL_RET_OK
            } else {
                refuse(
                    CALL,
                    format_args!(
                        "more lifecycle nodes wait for an executor than this build has node \
                         slots; bind them with rclc_lifecycle_init_*_server as they are made"
                    ),
                    RCL_RET_ERROR,
                )
            }
        }
        Err(RCL_RET_NOT_INIT) => refuse(
            CALL,
            format_args!(
                "the node is not initialized; create it with rclc_node_init_default or \
                 rclc_executor_node_init first"
            ),
            RCL_RET_NOT_INIT,
        ),
        Err(e) => e,
    }
}

/// Whether `node` was initialized on the legacy support path and is bound to
/// no executor yet.
unsafe fn is_legacy_node(node: *const rcl_node_t) -> bool {
    // SAFETY: non-null, the caller's live node.
    let n = unsafe { &*node };
    n.state == crate::node::rclc_node_state_t::RCLC_NODE_STATE_INITIALIZED && !n.is_executor_bound()
}

/// Whether `node` is a lifecycle node waiting for its executor.
unsafe fn pending(node: *const rcl_node_t) -> bool {
    // SAFETY: NULL or the caller's live node.
    crate::node::is_lifecycle_pending(node) && unsafe { is_legacy_node(node) }
}

/// Give the bound node `id` its machine and services in `executor` (or attach
/// to the machine a launch file already gave it), and route the machine's
/// callbacks to `lifecycle_node`.
unsafe fn attach(
    call: &str,
    lifecycle_node: *mut rclc_lifecycle_node_t,
    executor: *mut rclc_executor_t,
    id: nros_node::executor::NodeId,
) -> rcl_ret_t {
    let mut exec = unsafe { get_executor(&mut *executor) };
    if exec.lifecycle_state_machine_on(id).is_none() {
        if let Err(e) = exec.register_lifecycle_services_on(id) {
            return crate::support::report_node_refusal(
                call,
                format_args!("the lifecycle services"),
                e,
            );
        }
    }
    let Some(sm) = exec.lifecycle_state_machine_on_mut(id) else {
        return RCL_RET_ERROR;
    };
    // SAFETY: the caller's live lifecycle node.
    unsafe { (*lifecycle_node).followed_state = sm.state() as u8 };
    sm.set_context(lifecycle_node as *mut c_void);
    sm.register(LifecycleCallbackSlot::Configure, Some(on_configure));
    sm.register(LifecycleCallbackSlot::Activate, Some(on_activate));
    sm.register(LifecycleCallbackSlot::Deactivate, Some(on_deactivate));
    sm.register(LifecycleCallbackSlot::Cleanup, Some(on_cleanup));
    sm.register(LifecycleCallbackSlot::Shutdown, Some(on_shutdown));
    sm.register(LifecycleCallbackSlot::Error, Some(on_error));
    RCL_RET_OK
}

/// Run transition `transition_id` (a `lifecycle_msgs/msg/Transition` id) on
/// the node's machine, with its callback.
///
/// As upstream: `RCL_RET_OK` once the transition ran, including when its
/// callback refused it and the node stayed where it was;
/// `RCL_RET_ERROR` when the transition is not valid from the current state or
/// the node is not a lifecycle node; `RCL_RET_NOT_INIT` for a node still
/// waiting for its executor. `publish_update` is accepted; the node
/// publishes every transition on `~/transition_event`.
///
/// # Safety
/// `lifecycle_node` must be NULL or valid, and its callbacks callable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_lifecycle_change_state(
    lifecycle_node: *mut rclc_lifecycle_node_t,
    transition_id: core::ffi::c_uint,
    publish_update: bool,
) -> rcl_ret_t {
    let _ = publish_update;
    if lifecycle_node.is_null() {
        return RCL_RET_INVALID_ARGUMENT;
    }
    let node = unsafe { (*lifecycle_node).node };
    let (executor, id) = match unsafe { bound(node) } {
        Ok(v) => v,
        Err(_) if unsafe { pending(node) } => {
            return refuse(
                "rclc_lifecycle_change_state",
                format_args!(
                    "the node has no executor yet; call rclc_lifecycle_init_get_state_server \
                     (or another rclc_lifecycle_init_*_server) with its executor first"
                ),
                RCL_RET_NOT_INIT,
            );
        }
        Err(_) => return RCL_RET_ERROR,
    };
    let Some(t) = u8::try_from(transition_id)
        .ok()
        .and_then(LifecycleTransition::from_u8)
    else {
        return RCL_RET_ERROR;
    };
    // The user's callback runs with NO borrow of the executor or the
    // machine live: it may publish, or call any rclc function, on this
    // executor. The machine is borrowed twice, briefly: once to check the
    // transition and read the state it leaves, and once to apply the result
    // the callback already gave, which the trampoline hands back without
    // running user code.
    let state = {
        let exec = unsafe { get_executor(&mut *executor) };
        let Some(sm) = exec.lifecycle_state_machine_on(id) else {
            return RCL_RET_ERROR;
        };
        sm.state()
    };
    if state.is_terminal() || !can_transition(state, t) {
        return RCL_RET_ERROR;
    }
    let slot = match t {
        LifecycleTransition::Configure => LifecycleCallbackSlot::Configure,
        LifecycleTransition::Activate => LifecycleCallbackSlot::Activate,
        LifecycleTransition::Deactivate => LifecycleCallbackSlot::Deactivate,
        LifecycleTransition::Cleanup => LifecycleCallbackSlot::Cleanup,
        LifecycleTransition::ShutdownUnconfigured
        | LifecycleTransition::ShutdownInactive
        | LifecycleTransition::ShutdownActive => LifecycleCallbackSlot::Shutdown,
        LifecycleTransition::ErrorRecovery => LifecycleCallbackSlot::Error,
    };
    // The callback reads the same state the machine will start from.
    unsafe { (*lifecycle_node).followed_state = state as u8 };
    let Some((key, _)) = key_for(slot, state) else {
        return RCL_RET_ERROR;
    };
    // RFC-0128 D3: a node's publishers are active by the time `on_activate`
    // runs, so the machine opens the gate before its callback; ours runs
    // before the machine, so open it here, and the machine settles it after.
    if t == LifecycleTransition::Activate {
        let exec = unsafe { get_executor(&mut *executor) };
        if let Some(sm) = exec.lifecycle_state_machine_on(id) {
            sm.open_publish_gate_for_activate();
        }
    }
    let result = unsafe { call(lifecycle_node, key) };
    unsafe { (*lifecycle_node).staged_result = result as u8 };
    let outcome = {
        let mut exec = unsafe { get_executor(&mut *executor) };
        // SAFETY: the trampoline returns the staged result and runs no user
        // code, so nothing re-enters the executor under this borrow.
        exec.lifecycle_state_machine_on_mut(id)
            .map(|sm| unsafe { sm.trigger_transition(t) })
    };
    unsafe { (*lifecycle_node).staged_result = NO_STAGED_RESULT };
    match outcome {
        Some(Ok(_)) | Some(Err(LifecycleError::CallbackFailed { .. })) => RCL_RET_OK,
        _ => RCL_RET_ERROR,
    }
}

/// Register `cb` under `goal_state`: a transition id (1 configure, 2 cleanup,
/// 3 activate, 4 deactivate, 5/6/7 shutdown from unconfigured / inactive /
/// active), or [`RCLC_LIFECYCLE_ON_ERROR_KEY`] for on-error.
///
/// # Safety
/// `lifecycle_node` must be NULL or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_lifecycle_register_callback(
    lifecycle_node: *mut rclc_lifecycle_node_t,
    goal_state: core::ffi::c_uint,
    cb: Option<unsafe extern "C" fn() -> c_int>,
) -> rcl_ret_t {
    if lifecycle_node.is_null() || cb.is_none() {
        return RCL_RET_INVALID_ARGUMENT;
    }
    let k = goal_state as usize;
    if k >= RCLC_LIFECYCLE_MAX_NUMBER_OF_STATES {
        return RCL_RET_INVALID_ARGUMENT;
    }
    let ln = unsafe { &mut *lifecycle_node };
    ln.callbacks.goal_states[k] = true;
    ln.callbacks.fun_ptrs[k] = cb;
    RCL_RET_OK
}

/// Register the on-configure callback.
///
/// # Safety
/// `node` must be NULL or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_lifecycle_register_on_configure(
    node: *mut rclc_lifecycle_node_t,
    cb: Option<unsafe extern "C" fn() -> c_int>,
) -> rcl_ret_t {
    unsafe { rclc_lifecycle_register_callback(node, LifecycleTransition::Configure as u32, cb) }
}

/// Register the on-activate callback.
///
/// # Safety
/// `node` must be NULL or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_lifecycle_register_on_activate(
    node: *mut rclc_lifecycle_node_t,
    cb: Option<unsafe extern "C" fn() -> c_int>,
) -> rcl_ret_t {
    unsafe { rclc_lifecycle_register_callback(node, LifecycleTransition::Activate as u32, cb) }
}

/// Register the on-deactivate callback.
///
/// # Safety
/// `node` must be NULL or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_lifecycle_register_on_deactivate(
    node: *mut rclc_lifecycle_node_t,
    cb: Option<unsafe extern "C" fn() -> c_int>,
) -> rcl_ret_t {
    unsafe { rclc_lifecycle_register_callback(node, LifecycleTransition::Deactivate as u32, cb) }
}

/// Register the on-cleanup callback.
///
/// # Safety
/// `node` must be NULL or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_lifecycle_register_on_cleanup(
    node: *mut rclc_lifecycle_node_t,
    cb: Option<unsafe extern "C" fn() -> c_int>,
) -> rcl_ret_t {
    unsafe { rclc_lifecycle_register_callback(node, LifecycleTransition::Cleanup as u32, cb) }
}

/// Run the callback registered under `transition_id`, if any (`RCL_RET_OK`
/// when there is none), without changing the node's state.
///
/// # Safety
/// `lifecycle_node` must be NULL or valid, and its callbacks callable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_lifecycle_execute_callback(
    lifecycle_node: *mut rclc_lifecycle_node_t,
    transition_id: core::ffi::c_uint,
) -> rcl_ret_t {
    if lifecycle_node.is_null() {
        return RCL_RET_INVALID_ARGUMENT;
    }
    let k = transition_id as usize;
    if k >= RCLC_LIFECYCLE_MAX_NUMBER_OF_STATES {
        return RCL_RET_INVALID_ARGUMENT;
    }
    let ln = unsafe { &*lifecycle_node };
    match ln.callbacks.fun_ptrs[k] {
        Some(f) if ln.callbacks.goal_states[k] => unsafe { f() },
        _ => RCL_RET_OK,
    }
}

/// Detach the callbacks from the node's machine and clear them. The node
/// keeps its machine and its services for as long as its executor runs.
///
/// # Safety
/// Every non-NULL pointer must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_lifecycle_node_fini(
    node: *mut rclc_lifecycle_node_t,
    allocator: *mut rcl_allocator_t,
) -> rcl_ret_t {
    if node.is_null() || allocator.is_null() {
        return RCL_RET_INVALID_ARGUMENT;
    }
    let ln = unsafe { &mut *node };
    if !ln.node.is_null() {
        crate::node::clear_lifecycle_pending(ln.node);
    }
    if let Ok((executor, id)) = unsafe { bound(ln.node) } {
        let mut exec = unsafe { get_executor(&mut *executor) };
        if let Some(sm) = exec.lifecycle_state_machine_on_mut(id) {
            if sm.context() == node as *mut c_void {
                sm.clear_callbacks();
            }
        }
    }
    ln.callbacks.goal_states = [false; RCLC_LIFECYCLE_MAX_NUMBER_OF_STATES];
    ln.callbacks.fun_ptrs = [None; RCLC_LIFECYCLE_MAX_NUMBER_OF_STATES];
    RCL_RET_OK
}

/// The services exist once the node is a lifecycle node bound to an executor;
/// this checks that `context` names one whose node is bound to `executor`. A
/// lifecycle node still waiting for its executor is bound to `executor` here,
/// and gets its machine and services.
unsafe fn served(
    call: &str,
    context: *mut rclc_lifecycle_service_context_t,
    executor: *mut rclc_executor_t,
) -> rcl_ret_t {
    if context.is_null() || executor.is_null() {
        return RCL_RET_INVALID_ARGUMENT;
    }
    let ln = unsafe { (*context).lifecycle_node };
    if ln.is_null() {
        return RCL_RET_INVALID_ARGUMENT;
    }
    let node = unsafe { (*ln).node };
    if unsafe { pending(node) } {
        // GitHub #8151 -- the first server call binds the node to this
        // executor and gives it its machine and services; the later ones find
        // them.
        let rc = unsafe { crate::executor::bind_legacy_node(executor, node, call) };
        if rc != RCL_RET_OK {
            return rc;
        }
        let (bound_to, id) = match unsafe { bound(node) } {
            Ok(v) => v,
            Err(e) => return e,
        };
        let rc = unsafe { attach(call, ln, bound_to, id) };
        if rc != RCL_RET_OK {
            return rc;
        }
        crate::node::clear_lifecycle_pending(node);
    }
    let (bound_to, id) = match unsafe { bound(node) } {
        Ok(v) => v,
        Err(e) => return e,
    };
    if bound_to != executor {
        return refuse(
            call,
            format_args!(
                "the executor is not the one the node is bound to, which serves its services"
            ),
            RCL_RET_INVALID_ARGUMENT,
        );
    }
    let exec = unsafe { get_executor(&mut *executor) };
    if exec.lifecycle_state_machine_on(id).is_none() {
        return refuse(
            call,
            format_args!("the node is not a lifecycle node; call rclc_make_node_a_lifecycle_node"),
            RCL_RET_NOT_INIT,
        );
    }
    RCL_RET_OK
}

/// The node's `~/get_state` service. Served since the node became a
/// lifecycle node; this checks it is served by `executor`.
///
/// # Safety
/// Every non-NULL pointer must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_lifecycle_init_get_state_server(
    context: *mut rclc_lifecycle_service_context_t,
    executor: *mut rclc_executor_t,
) -> rcl_ret_t {
    unsafe { served("rclc_lifecycle_init_get_state_server", context, executor) }
}

/// The node's `~/get_available_states` service. Served since the node
/// became a lifecycle node; this checks it is served by `executor`.
///
/// # Safety
/// Every non-NULL pointer must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_lifecycle_init_get_available_states_server(
    context: *mut rclc_lifecycle_service_context_t,
    executor: *mut rclc_executor_t,
) -> rcl_ret_t {
    unsafe {
        served(
            "rclc_lifecycle_init_get_available_states_server",
            context,
            executor,
        )
    }
}

/// The node's `~/change_state` service. Served since the node became a
/// lifecycle node; this checks it is served by `executor`.
///
/// # Safety
/// Every non-NULL pointer must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_lifecycle_init_change_state_server(
    context: *mut rclc_lifecycle_service_context_t,
    executor: *mut rclc_executor_t,
) -> rcl_ret_t {
    unsafe { served("rclc_lifecycle_init_change_state_server", context, executor) }
}

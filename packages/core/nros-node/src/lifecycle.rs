//! Lifecycle node API (REP-2002)
//!
//! Provides managed lifecycle state machines for nros nodes.
//!
//! - [`LifecyclePollingNode`] — standalone state machine with plain function pointers (`no_std`)
//! - [`LifecyclePollingNodeCtx`] — standalone state machine with `unsafe fn(*mut c_void) -> TransitionResult`
//!   callbacks, for bridging the C FFI (`no_std`)

use core::ffi::c_void;
use nros_core::lifecycle::{
    LifecycleState, LifecycleTransition, TransitionResult, apply_transition, can_transition,
};

/// Error type for lifecycle transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleError {
    /// The requested transition is not valid from the current state.
    InvalidTransition {
        /// The state the node was in when the transition was attempted.
        from: LifecycleState,
        /// The transition that was requested.
        transition: LifecycleTransition,
    },
    /// The transition callback returned a non-success result.
    CallbackFailed {
        /// The transition that was attempted.
        transition: LifecycleTransition,
        /// The result returned by the callback.
        result: TransitionResult,
    },
    /// The node is in the Finalized state and cannot transition.
    NodeFinalized,
}

// ═══════════════════════════════════════════════════════════════════════════
// LIFECYCLE POLLING NODE (no_std — function pointers, no NodeHandle)
// ═══════════════════════════════════════════════════════════════════════════

/// Lifecycle callback function pointer (`no_std` compatible).
pub type LifecycleCallbackFn = fn() -> TransitionResult;

/// Standalone lifecycle state machine for `no_std` environments.
///
/// Uses function pointers instead of boxed closures. Does not wrap a
/// `NodeHandle` — the user manages the node separately.
///
/// # Example
///
/// ```ignore
/// fn on_configure() -> TransitionResult {
///     // Initialize hardware...
///     TransitionResult::Success
/// }
///
/// let mut lifecycle = LifecyclePollingNode::new();
/// lifecycle.register_on_configure(on_configure);
/// lifecycle.configure()?;
/// ```
pub struct LifecyclePollingNode {
    state: LifecycleState,
    on_configure: Option<LifecycleCallbackFn>,
    on_activate: Option<LifecycleCallbackFn>,
    on_deactivate: Option<LifecycleCallbackFn>,
    on_cleanup: Option<LifecycleCallbackFn>,
    on_shutdown: Option<LifecycleCallbackFn>,
    on_error: Option<LifecycleCallbackFn>,
}

impl LifecyclePollingNode {
    /// Create a new standalone lifecycle state machine.
    ///
    /// Starts in the `Unconfigured` state.
    pub const fn new() -> Self {
        Self {
            state: LifecycleState::Unconfigured,
            on_configure: None,
            on_activate: None,
            on_deactivate: None,
            on_cleanup: None,
            on_shutdown: None,
            on_error: None,
        }
    }

    /// Get the current lifecycle state.
    pub const fn state(&self) -> LifecycleState {
        self.state
    }

    /// Trigger a lifecycle transition.
    pub fn trigger_transition(
        &mut self,
        transition: LifecycleTransition,
    ) -> Result<LifecycleState, LifecycleError> {
        if self.state.is_terminal() {
            return Err(LifecycleError::NodeFinalized);
        }

        if !can_transition(self.state, transition) {
            return Err(LifecycleError::InvalidTransition {
                from: self.state,
                transition,
            });
        }

        let result = self.invoke_callback(transition);
        self.state = apply_transition(self.state, transition, result);

        // RFC-0128 D5 (GitHub #5881): an ERROR runs `on_error` at once, as
        // `LifecyclePollingNodeCtx::trigger_transition` does.
        if result == TransitionResult::Error && transition != LifecycleTransition::ErrorRecovery {
            let recovery = self.invoke_callback(LifecycleTransition::ErrorRecovery);
            self.state = apply_transition(
                LifecycleState::ErrorProcessing,
                LifecycleTransition::ErrorRecovery,
                recovery,
            );
        }

        if result == TransitionResult::Success {
            Ok(self.state)
        } else {
            Err(LifecycleError::CallbackFailed { transition, result })
        }
    }

    /// Convenience: configure (Unconfigured -> Inactive)
    pub fn configure(&mut self) -> Result<LifecycleState, LifecycleError> {
        self.trigger_transition(LifecycleTransition::Configure)
    }

    /// Convenience: activate (Inactive -> Active)
    pub fn activate(&mut self) -> Result<LifecycleState, LifecycleError> {
        self.trigger_transition(LifecycleTransition::Activate)
    }

    /// Convenience: deactivate (Active -> Inactive)
    pub fn deactivate(&mut self) -> Result<LifecycleState, LifecycleError> {
        self.trigger_transition(LifecycleTransition::Deactivate)
    }

    /// Convenience: cleanup (Inactive -> Unconfigured)
    pub fn cleanup(&mut self) -> Result<LifecycleState, LifecycleError> {
        self.trigger_transition(LifecycleTransition::Cleanup)
    }

    /// Convenience: shutdown from the current state.
    pub fn shutdown(&mut self) -> Result<LifecycleState, LifecycleError> {
        let transition = match self.state {
            LifecycleState::Unconfigured => LifecycleTransition::ShutdownUnconfigured,
            LifecycleState::Inactive => LifecycleTransition::ShutdownInactive,
            LifecycleState::Active => LifecycleTransition::ShutdownActive,
            LifecycleState::Finalized => return Err(LifecycleError::NodeFinalized),
            LifecycleState::ErrorProcessing => {
                return Err(LifecycleError::InvalidTransition {
                    from: self.state,
                    transition: LifecycleTransition::ShutdownUnconfigured,
                });
            }
        };
        self.trigger_transition(transition)
    }

    /// Convenience: configure then activate (stops on failure).
    pub fn bring_up(&mut self) -> Result<LifecycleState, LifecycleError> {
        self.configure()?;
        self.activate()
    }

    /// Register a callback for the `configure` transition.
    pub fn register_on_configure(&mut self, cb: LifecycleCallbackFn) {
        self.on_configure = Some(cb);
    }

    /// Register a callback for the `activate` transition.
    pub fn register_on_activate(&mut self, cb: LifecycleCallbackFn) {
        self.on_activate = Some(cb);
    }

    /// Register a callback for the `deactivate` transition.
    pub fn register_on_deactivate(&mut self, cb: LifecycleCallbackFn) {
        self.on_deactivate = Some(cb);
    }

    /// Register a callback for the `cleanup` transition.
    pub fn register_on_cleanup(&mut self, cb: LifecycleCallbackFn) {
        self.on_cleanup = Some(cb);
    }

    /// Register a callback for the `shutdown` transition.
    pub fn register_on_shutdown(&mut self, cb: LifecycleCallbackFn) {
        self.on_shutdown = Some(cb);
    }

    /// Register a callback for the `error` transition (error recovery).
    pub fn register_on_error(&mut self, cb: LifecycleCallbackFn) {
        self.on_error = Some(cb);
    }

    fn invoke_callback(&mut self, transition: LifecycleTransition) -> TransitionResult {
        let cb = match transition {
            LifecycleTransition::Configure => self.on_configure,
            LifecycleTransition::Activate => self.on_activate,
            LifecycleTransition::Deactivate => self.on_deactivate,
            LifecycleTransition::Cleanup => self.on_cleanup,
            LifecycleTransition::ShutdownUnconfigured
            | LifecycleTransition::ShutdownInactive
            | LifecycleTransition::ShutdownActive => self.on_shutdown,
            LifecycleTransition::ErrorRecovery => self.on_error,
        };

        match cb {
            Some(f) => f(),
            None => TransitionResult::Success,
        }
    }
}

impl Default for LifecyclePollingNode {
    fn default() -> Self {
        Self::new()
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// LIFECYCLE POLLING NODE WITH CONTEXT (no_std — C FFI compatible)
// ═══════════════════════════════════════════════════════════════════════════

/// Lifecycle callback taking a user context pointer (`no_std`, C FFI shape).
///
/// Returns a `u8` matching the C `RCLC_LIFECYCLE_RET_*` constants
/// (`0 = Success`, `1 = Failure`, `2 = Error`). Any unknown value is
/// coerced to [`TransitionResult::Error`] inside
/// [`LifecyclePollingNodeCtx::trigger_transition`].
pub type LifecycleCallbackFnCtx = unsafe extern "C" fn(ctx: *mut c_void) -> u8;

/// One transition this state machine has performed and not yet ANNOUNCED on
/// `~/transition_event` (REP-2002's communication interface).
///
/// Crate-visible: this is the MECHANISM between the state machine and the
/// executor that owns the publisher, not a surface a user drives. A node that
/// wants to know the state asks [`LifecyclePollingNodeCtx::state`]; a node
/// that wants to watch another node's transitions subscribes to the topic.
///
/// Recorded by [`LifecyclePollingNodeCtx::trigger_transition`] and drained by
/// the executor, which owns the publisher. Recording where the transition
/// HAPPENS rather than at each caller is the whole point: `ros2 lifecycle
/// set`, `rclc_executor_lifecycle_change_state`,
/// `nros_cpp_lifecycle_change_state`, `nros_cpp_lifecycle_register_node` and the
/// safe `LifecycleCallbacks` road all funnel through that one function, so a
/// new caller is announced without being told to announce.
#[cfg(feature = "lifecycle-services")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TransitionAnnouncement {
    /// The state the machine left.
    pub start_state: AnnouncedState,
    /// The state the machine entered.
    pub goal_state: AnnouncedState,
}

/// A state as `~/transition_event` names it: a primary state (or
/// `errorprocessing`), or the transition state a callback runs in.
///
/// rcl moves through the transition state (`configuring`, 10, and so on) and
/// publishes each move, so the topic names states [`LifecycleState`] has no
/// variant for.
#[cfg(feature = "lifecycle-services")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnnouncedState {
    /// A state the machine rests in, or `errorprocessing`.
    Primary(LifecycleState),
    /// The transition state of this transition, while its callback runs.
    /// Never `ErrorRecovery`: its transition state is `errorprocessing`
    /// itself, which is `Primary(ErrorProcessing)`.
    Transitioning(LifecycleTransition),
}

/// How many [`TransitionAnnouncement`]s a state machine holds between drains.
///
/// The drain is the executor's lifecycle step, so the bound is "the longest
/// burst a transition source can produce before the executor next spins".
/// Measured against the sources in this tree the longest is TWO transitions —
/// `nros_cpp_lifecycle_register_node(exec, ns, name, 2)` runs `configure` then
/// `activate` from `__nros_entry_setup`, before the spin loop starts — and
/// each transition is two records, as rcl publishes it (three when a callback
/// returns ERROR). Eight is that with headroom for a caller driving its own
/// sequence; beyond it a record is
/// dropped and COUNTED, never silently lost
/// ([`LifecyclePollingNodeCtx::take_dropped_announcements`]) — the posture the
/// zpico session's `reply_slot_refusals` already takes for the other bounded
/// table in this stack.
#[cfg(feature = "lifecycle-services")]
pub(crate) const TRANSITION_ANNOUNCEMENT_QUEUE: usize = 8;

// RFC-0128 D3 / phase-554 W6.
/// A managed node's publishers follow its state. One byte, read and written
/// with plain atomic loads and stores so it needs no compare-and-swap
/// (thumbv6m has none).
///
/// A node that is not managed stays `UNMANAGED` and its publishers always
/// send. Once its lifecycle machine exists the gate is `INACTIVE` until the
/// machine enters `active`.
pub struct PublishGate(core::sync::atomic::AtomicU8);

impl PublishGate {
    // Only the node table creates unmanaged gates, and it needs a backend.
    #[cfg_attr(not(any(has_rmw, test)), allow(dead_code))]
    const UNMANAGED: u8 = 0;
    const INACTIVE: u8 = 1;
    const ACTIVE: u8 = 2;

    // Only the node table creates unmanaged gates, and it needs a backend.
    #[cfg_attr(not(any(has_rmw, test)), allow(dead_code))]
    /// A gate for a node that is not managed: always open.
    pub(crate) const fn unmanaged() -> Self {
        Self(core::sync::atomic::AtomicU8::new(Self::UNMANAGED))
    }

    /// Open (`true`) or close the gate of a managed node.
    pub(crate) fn set_active(&self, active: bool) {
        let v = if active { Self::ACTIVE } else { Self::INACTIVE };
        self.0.store(v, core::sync::atomic::Ordering::Release);
    }

    /// Whether a publisher of this node may send now.
    pub fn is_open(&self) -> bool {
        self.0.load(core::sync::atomic::Ordering::Acquire) != Self::INACTIVE
    }
}

// RFC-0128 D3 / phase-554 W6.
/// A publisher's view of its node's
/// [`PublishGate`].
///
/// A managed node's publisher sends nothing while the node is not `active`:
/// `publish` returns success and the first dropped message logs once, as
/// rclcpp's `LifecyclePublisher` warns. A publisher created off a node (the
/// executor's own, or an internal one) carries no gate and always sends.
///
/// Public so the C and C++ publishers hold the same thing and drop and report
/// exactly as a Rust one does. Get one from `Executor::publisher_gate`.
pub struct PublisherGate {
    /// The node's gate, in the executor's node table, which is carved from
    /// the executor's backing and never moves. Read only while the executor
    /// is open, which is also the life of the RMW handle beside it.
    node: Option<core::ptr::NonNull<PublishGate>>,
    /// Set after the first dropped message has been reported. A plain load
    /// and store: one publisher is used from one context at a time.
    warned: core::sync::atomic::AtomicBool,
}

// SAFETY: the pointee is a `PublishGate`, which is an atomic byte; reading it
// from another thread is what it is for.
unsafe impl Send for PublisherGate {}
// SAFETY: as above; `warned` is atomic too.
unsafe impl Sync for PublisherGate {}

impl PublisherGate {
    /// A publisher that belongs to no node: always sends.
    pub const fn none() -> Self {
        Self {
            node: None,
            warned: core::sync::atomic::AtomicBool::new(false),
        }
    }

    /// A publisher of the node whose gate this is.
    #[cfg_attr(not(any(has_rmw, test)), allow(dead_code))]
    pub(crate) fn of(gate: core::ptr::NonNull<PublishGate>) -> Self {
        Self {
            node: Some(gate),
            warned: core::sync::atomic::AtomicBool::new(false),
        }
    }

    /// `true` when this message must be dropped because the node is not
    /// active. Reports the first drop on the log.
    pub fn drops(&self, topic: &str) -> bool {
        use core::sync::atomic::Ordering;
        let Some(gate) = self.node else {
            return false;
        };
        // SAFETY: see `node`.
        if unsafe { gate.as_ref() }.is_open() {
            return false;
        }
        if !self.warned.load(Ordering::Relaxed) {
            self.warned.store(true, Ordering::Relaxed);
            nros_log::log_warn!(
                nros_log::get_logger("nros_lifecycle"),
                "publishing on `{}` while its node is not active: the message is \
                 dropped, and so is every message until the node is activated",
                topic
            );
        }
        true
    }
}

/// Lifecycle state machine with `unsafe fn(*mut c_void) -> TransitionResult` callbacks.
///
/// Thin counterpart to [`LifecyclePollingNode`] for bridging the C FFI: each
/// callback slot stores a pointer to `extern "C"` user code plus a single
/// shared `*mut c_void` context that is passed on every invocation. The core
/// state machine logic comes from [`nros_core::lifecycle`], same as
/// `LifecyclePollingNode`.
pub struct LifecyclePollingNodeCtx {
    state: LifecycleState,
    on_configure: Option<LifecycleCallbackFnCtx>,
    on_activate: Option<LifecycleCallbackFnCtx>,
    on_deactivate: Option<LifecycleCallbackFnCtx>,
    on_cleanup: Option<LifecycleCallbackFnCtx>,
    on_shutdown: Option<LifecycleCallbackFnCtx>,
    on_error: Option<LifecycleCallbackFnCtx>,
    context: *mut c_void,
    // GitHub #8152.
    /// Where the callbacks' owner keeps the executor pointer it reaches the
    /// executor through, if it keeps one ([`Self::set_owner_slot`]).
    owner_slot: Option<core::ptr::NonNull<*mut c_void>>,
    /// The transition whose callback is running ([`Self::transition_in_progress`]).
    in_transition: Option<LifecycleTransition>,
    /// Transitions performed and not yet announced on `~/transition_event`.
    ///
    /// Behind `lifecycle-services` with everything else in this mechanism: the
    /// drain is the executor's publisher, so an image that registers no
    /// lifecycle services has nowhere to announce TO, and recording into a
    /// queue nobody reads is bytes and a clock read per transition bought for
    /// nothing.
    #[cfg(feature = "lifecycle-services")]
    announcements: heapless::Deque<TransitionAnnouncement, TRANSITION_ANNOUNCEMENT_QUEUE>,
    /// How many announcements the queue above had to drop. Saturating: the
    /// number is a signal, and a wrap would turn it into a lie.
    #[cfg(feature = "lifecycle-services")]
    announcements_dropped: u32,
    // RFC-0128 D3 / phase-554 W6.
    /// The publish gate of the node this
    /// machine is served on, in the executor's node table (carved, so it never
    /// moves). `None` for a standalone machine with no node.
    publish_gate: Option<core::ptr::NonNull<PublishGate>>,
}

// `*mut c_void` is `!Sync` + `!Send`; that's the correct posture for a
// state machine owned by one task. No auto-impl needed.

impl LifecyclePollingNodeCtx {
    /// Create a new standalone lifecycle state machine. Starts in `Unconfigured`.
    pub const fn new() -> Self {
        Self {
            state: LifecycleState::Unconfigured,
            on_configure: None,
            on_activate: None,
            on_deactivate: None,
            on_cleanup: None,
            on_shutdown: None,
            on_error: None,
            context: core::ptr::null_mut(),
            owner_slot: None,
            in_transition: None,
            #[cfg(feature = "lifecycle-services")]
            announcements: heapless::Deque::new(),
            #[cfg(feature = "lifecycle-services")]
            announcements_dropped: 0,
            publish_gate: None,
        }
    }

    /// Make `gate` follow this machine: open while the machine is `active`,
    /// closed otherwise. Called once, when the executor creates the machine
    /// for a node; from then on every transition writes it. Only the
    /// executor's node machines call it, and those need `lifecycle-services`
    /// and a backend (the `lifecycle_services` module's own condition).
    #[cfg_attr(
        not(all(feature = "lifecycle-services", any(has_rmw, test))),
        allow(dead_code)
    )]
    pub(crate) fn bind_publish_gate(&mut self, gate: core::ptr::NonNull<PublishGate>) {
        self.publish_gate = Some(gate);
        self.sync_publish_gate();
    }

    fn set_publish_gate(&self, active: bool) {
        if let Some(g) = self.publish_gate {
            // SAFETY: see `publish_gate`; the executor that owns this machine
            // owns the node table too.
            unsafe { g.as_ref() }.set_active(active);
        }
    }

    /// Open the node's publishers ahead of an `activate` whose callback the
    /// caller runs itself, before the machine is borrowed for the transition
    /// (rclc's C road): a publisher made active by the time `on_activate`
    /// runs, as the machine does for its own callback. The transition
    /// settles the gate after, so a refused activate closes it again.
    pub fn open_publish_gate_for_activate(&self) {
        self.set_publish_gate(true);
    }

    fn sync_publish_gate(&self) {
        self.set_publish_gate(self.state == LifecycleState::Active);
    }

    /// Get the current lifecycle state.
    pub const fn state(&self) -> LifecycleState {
        self.state
    }

    /// Take the oldest unannounced transition, if any.
    ///
    /// The executor calls this until it returns `None` and publishes each one
    /// on `~/transition_event`. A state machine nobody drains fills its queue
    /// and counts the overflow; it never blocks a transition.
    #[cfg(all(feature = "lifecycle-services", any(has_rmw, test)))]
    pub(crate) fn take_announcement(&mut self) -> Option<TransitionAnnouncement> {
        self.announcements.pop_front()
    }

    /// Whether [`Self::take_announcement`] has one to give.
    #[cfg(all(feature = "lifecycle-services", any(has_rmw, test)))]
    pub(crate) fn has_announcement(&self) -> bool {
        !self.announcements.is_empty()
    }

    /// How many announcements have been dropped since this was last called —
    /// and reset the counter.
    ///
    /// Read-and-clear rather than read, so a drainer reports a burst once
    /// instead of once per spin for the rest of the image's life.
    #[cfg(all(feature = "lifecycle-services", any(has_rmw, test)))]
    pub(crate) fn take_dropped_announcements(&mut self) -> u32 {
        core::mem::replace(&mut self.announcements_dropped, 0)
    }

    /// Record one move of the machine for the executor to announce.
    ///
    /// rcl's `TransitionEvent` carries `start_state` and `goal_state` only:
    /// `rcl_lifecycle_com_interface_publish_notification` sets those two and
    /// publishes, so `timestamp` and `transition` go out zeroed. The record
    /// holds what rcl fills in and nothing else.
    #[cfg(feature = "lifecycle-services")]
    fn record_announcement(&mut self, start_state: AnnouncedState, goal_state: AnnouncedState) {
        let record = TransitionAnnouncement {
            start_state,
            goal_state,
        };
        if self.announcements.push_back(record).is_err() {
            self.announcements_dropped = self.announcements_dropped.saturating_add(1);
        }
    }

    /// Put the machine in `state` without a transition, for tests of what a
    /// state reports.
    // Only the lifecycle services' tests read a state no transition leaves.
    #[cfg(all(test, feature = "lifecycle-services"))]
    pub(crate) fn set_state_for_test(&mut self, state: LifecycleState) {
        self.state = state;
        self.sync_publish_gate();
    }

    /// The transition whose callback is running, if one is.
    ///
    /// While `on_configure` runs this is `Configure`, and the node is in the
    /// transition state `configuring`, as rclcpp's `get_current_state()`
    /// reports it. [`Self::state`] still answers the state the transition
    /// started from. While an automatic `on_error` runs this is `None` and
    /// [`Self::state`] is `ErrorProcessing`, which is that callback's
    /// transition state.
    pub const fn transition_in_progress(&self) -> Option<LifecycleTransition> {
        self.in_transition
    }

    /// Set the user context pointer passed to every callback.
    pub fn set_context(&mut self, ctx: *mut c_void) {
        self.context = ctx;
    }

    /// Get the user context pointer.
    pub fn context(&self) -> *mut c_void {
        self.context
    }

    /// Name the place where the callbacks' owner keeps the pointer it reaches
    /// the executor through.
    ///
    /// A callback that reaches the executor through a pointer it stored at
    /// registration reaches it through a STALE one: the executor has been
    /// borrowed afresh since, so a write through the stored pointer is
    /// undefined behaviour while the driver's own borrow is live. An executor
    /// that runs a transition through [`PendingTransition::run_for`] writes its
    /// current pointer here first, so the callback reaches the executor
    /// through the same pointer that drives it.
    pub fn set_owner_slot(&mut self, slot: Option<core::ptr::NonNull<*mut c_void>>) {
        self.owner_slot = slot;
    }

    /// Register / clear the callback for a given transition slot.
    pub fn register(&mut self, slot: LifecycleCallbackSlot, cb: Option<LifecycleCallbackFnCtx>) {
        match slot {
            LifecycleCallbackSlot::Configure => self.on_configure = cb,
            LifecycleCallbackSlot::Activate => self.on_activate = cb,
            LifecycleCallbackSlot::Deactivate => self.on_deactivate = cb,
            LifecycleCallbackSlot::Cleanup => self.on_cleanup = cb,
            LifecycleCallbackSlot::Shutdown => self.on_shutdown = cb,
            LifecycleCallbackSlot::Error => self.on_error = cb,
        }
    }

    /// Clear every registered callback. Used on fini.
    pub fn clear_callbacks(&mut self) {
        self.on_configure = None;
        self.on_activate = None;
        self.on_deactivate = None;
        self.on_cleanup = None;
        self.on_shutdown = None;
        self.on_error = None;
        self.context = core::ptr::null_mut();
        self.owner_slot = None;
    }

    /// Force the state to `Finalized`. Used on fini.
    pub fn finalize(&mut self) {
        self.state = LifecycleState::Finalized;
        self.sync_publish_gate();
    }

    /// Trigger a lifecycle transition.
    ///
    /// A callback that reaches this machine through its context, to read
    /// [`Self::transition_in_progress`] or [`Self::state`], must be triggered
    /// through [`Self::trigger_transition_raw`] instead: this method holds
    /// `&mut self` for the whole call, so the callback may not touch the
    /// machine.
    ///
    /// # Safety
    /// The registered callback (if any) is called via a raw `unsafe fn` pointer
    /// with the stored `*mut c_void` context. The caller must guarantee that
    /// any registered callback / context pair remains valid, and that no
    /// callback this transition runs reaches this machine.
    pub unsafe fn trigger_transition(
        &mut self,
        transition: LifecycleTransition,
    ) -> Result<LifecycleState, LifecycleError> {
        // SAFETY: `self` is live and unique; the callbacks are the caller's
        // contract.
        unsafe { Self::trigger_transition_raw(self, transition) }
    }

    /// Trigger a lifecycle transition on the machine at `this`, holding no
    /// reference to it while a callback runs.
    ///
    /// Each step before and after a callback borrows the machine only for
    /// that step, so a callback may read the machine through a pointer that
    /// shares `this`'s provenance (its context, typically), as rclcpp's
    /// `get_current_state()` may be called from inside `on_configure`. It is
    /// [`Self::begin_transition`], [`PendingTransition::run`] and
    /// [`Self::finish_transition`] in a row; a machine reached through a
    /// larger owner (an executor) drives those halves itself, so that it can
    /// hold no reference to the OWNER across the callback either.
    ///
    /// # Safety
    /// `this` points to a live machine that nothing else borrows for the
    /// call, except reads by the callbacks through pointers derived from the
    /// same place as `this`. The registered callback / context pairs are
    /// valid, and a callback does not WRITE the machine.
    pub unsafe fn trigger_transition_raw(
        this: *mut Self,
        transition: LifecycleTransition,
    ) -> Result<LifecycleState, LifecycleError> {
        // Every borrow of the machine below ends before a callback runs: a
        // reference held across the call would let the compiler assume the
        // callback cannot see `in_transition`, and drop its store (GitHub
        // #5881's review found exactly that under the release profile).
        // SAFETY: live and not otherwise borrowed, by the contract.
        let pending = unsafe { &mut *this }.begin_transition(transition)?;
        // SAFETY: the caller's contract, on the slot this transition selects.
        let result = unsafe { pending.run() };
        // SAFETY: as above; the callback has returned.
        match unsafe { &mut *this }.finish_transition(pending, result) {
            TransitionStep::Done(outcome) => outcome,
            TransitionStep::Recover(recovery) => {
                // SAFETY: as above, on the error slot.
                let result = unsafe { recovery.run() };
                // SAFETY: as above; `on_error` has returned.
                unsafe { &mut *this }.finish_recovery(recovery, result)
            }
        }
    }

    /// The first half of a transition: check it may run, move into its
    /// transition state, and hand back the callback to run.
    ///
    /// The caller runs [`PendingTransition::run`] with no reference to this
    /// machine (or to whatever owns it) live, then calls
    /// [`Self::finish_transition`] on the same machine. Nothing else may
    /// begin a transition on it in between; [`Self::transition_in_progress`]
    /// says one is running.
    pub fn begin_transition(
        &mut self,
        transition: LifecycleTransition,
    ) -> Result<PendingTransition, LifecycleError> {
        if self.state.is_terminal() {
            return Err(LifecycleError::NodeFinalized);
        }
        if self.in_transition.is_some() || !can_transition(self.state, transition) {
            return Err(LifecycleError::InvalidTransition {
                from: self.state,
                transition,
            });
        }
        let cb = match transition {
            LifecycleTransition::Configure => self.on_configure,
            LifecycleTransition::Activate => self.on_activate,
            LifecycleTransition::Deactivate => self.on_deactivate,
            LifecycleTransition::Cleanup => self.on_cleanup,
            LifecycleTransition::ShutdownUnconfigured
            | LifecycleTransition::ShutdownInactive
            | LifecycleTransition::ShutdownActive => self.on_shutdown,
            LifecycleTransition::ErrorRecovery => self.on_error,
        };

        // RFC-0128 D3: the publishers are active by the time `on_activate`
        // runs, as rclcpp's base `on_activate` activates them first, so a
        // publish inside the callback goes out. `finish_transition` closes
        // them again if activation did not land in `active`.
        if transition == LifecycleTransition::Activate {
            self.set_publish_gate(true);
        }

        // REP-2002's communication interface is the five services PLUS a
        // `~/transition_event` publisher, and this is the ONE place a
        // transition happens (issue 1587). Each move is recorded as rcl
        // publishes it: into the transition state, then out of it with the
        // callback's result, FAILURE and ERROR included. A REJECTED
        // transition publishes nothing, because none ran: the two early
        // returns above are before this point, as they are in rcl.
        let start_state = self.state;
        // An explicit error recovery starts IN its transition state,
        // `errorprocessing`, so it has no move into one.
        if transition != LifecycleTransition::ErrorRecovery {
            self.in_transition = Some(transition);
            #[cfg(feature = "lifecycle-services")]
            self.record_announcement(
                AnnouncedState::Primary(start_state),
                AnnouncedState::Transitioning(transition),
            );
        }
        Ok(PendingTransition {
            transition,
            start_state,
            cb,
            context: self.context,
            owner_slot: self.owner_slot,
        })
    }

    /// The second half of a transition: land it with its callback's result.
    ///
    /// A callback returning ERROR moves the node to `errorprocessing` and
    /// asks for `on_error` at once ([`TransitionStep::Recover`]), as rclcpp's
    /// `change_state` does, so `errorprocessing` is never a state a node
    /// rests in.
    pub fn finish_transition(
        &mut self,
        pending: PendingTransition,
        result: TransitionResult,
    ) -> TransitionStep {
        let PendingTransition {
            transition,
            start_state,
            ..
        } = pending;
        self.in_transition = None;
        self.state = apply_transition(start_state, transition, result);
        self.sync_publish_gate();
        #[cfg(feature = "lifecycle-services")]
        self.record_announcement(
            if transition == LifecycleTransition::ErrorRecovery {
                AnnouncedState::Primary(start_state)
            } else {
                AnnouncedState::Transitioning(transition)
            },
            AnnouncedState::Primary(self.state),
        );
        // RFC-0128 D5 (GitHub #5881).
        if result == TransitionResult::Error && transition != LifecycleTransition::ErrorRecovery {
            return TransitionStep::Recover(PendingRecovery {
                transition,
                result,
                cb: self.on_error,
                context: self.context,
                owner_slot: self.owner_slot,
            });
        }
        TransitionStep::Done(if result == TransitionResult::Success {
            Ok(self.state)
        } else {
            Err(LifecycleError::CallbackFailed { transition, result })
        })
    }

    /// Land the automatic `on_error` that [`Self::finish_transition`] asked
    /// for. Its SUCCESS lands in `unconfigured`, and its FAILURE or ERROR in
    /// `finalized` (rcl's table). The transition still reports the original
    /// ERROR, as rclcpp's `change_state` does.
    pub fn finish_recovery(
        &mut self,
        recovery: PendingRecovery,
        result: TransitionResult,
    ) -> Result<LifecycleState, LifecycleError> {
        self.state = apply_transition(
            LifecycleState::ErrorProcessing,
            LifecycleTransition::ErrorRecovery,
            result,
        );
        self.sync_publish_gate();
        #[cfg(feature = "lifecycle-services")]
        self.record_announcement(
            AnnouncedState::Primary(LifecycleState::ErrorProcessing),
            AnnouncedState::Primary(self.state),
        );
        Err(LifecycleError::CallbackFailed {
            transition: recovery.transition,
            result: recovery.result,
        })
    }
}

/// A transition [`LifecyclePollingNodeCtx::begin_transition`] started: the
/// callback to run, and what [`LifecyclePollingNodeCtx::finish_transition`]
/// needs to land it.
#[derive(Debug)]
#[must_use = "a begun transition leaves its machine in a transition state until it is finished"]
pub struct PendingTransition {
    transition: LifecycleTransition,
    start_state: LifecycleState,
    cb: Option<LifecycleCallbackFnCtx>,
    context: *mut c_void,
    owner_slot: Option<core::ptr::NonNull<*mut c_void>>,
}

impl PendingTransition {
    /// The transition this is.
    pub fn transition(&self) -> LifecycleTransition {
        self.transition
    }

    /// Run the transition's callback. An empty slot succeeds, as rclcpp's
    /// base callbacks do.
    ///
    /// # Safety
    /// The registered callback and its context are valid, and no reference to
    /// the machine (or to anything that owns it) is live across the call.
    pub unsafe fn run(&self) -> TransitionResult {
        // SAFETY: the caller's contract.
        unsafe { run_callback(self.cb, self.context) }
    }

    /// [`Self::run`] for the executor at `owner`, which drives it: the
    /// machine's owner slot ([`LifecyclePollingNodeCtx::set_owner_slot`])
    /// gets `owner` first, so the callback reaches the executor through the
    /// driver's own pointer.
    ///
    /// # Safety
    /// As [`Self::run`]; `owner` is the pointer the caller drives the
    /// executor through, and the owner slot is live and writable.
    pub unsafe fn run_for(&self, owner: *mut c_void) -> TransitionResult {
        // SAFETY: the caller's contract.
        unsafe { run_owned(self.owner_slot, owner, self.cb, self.context) }
    }
}

/// The automatic `on_error` a transition whose callback returned ERROR asks
/// for.
#[derive(Debug)]
#[must_use = "a node in errorprocessing must run on_error"]
pub struct PendingRecovery {
    transition: LifecycleTransition,
    result: TransitionResult,
    cb: Option<LifecycleCallbackFnCtx>,
    context: *mut c_void,
    owner_slot: Option<core::ptr::NonNull<*mut c_void>>,
}

impl PendingRecovery {
    /// Run `on_error`. An empty slot succeeds, as rclcpp's base `on_error`
    /// does.
    ///
    /// # Safety
    /// As [`PendingTransition::run`].
    pub unsafe fn run(&self) -> TransitionResult {
        // SAFETY: the caller's contract.
        unsafe { run_callback(self.cb, self.context) }
    }

    /// `on_error` for the executor at `owner`; see
    /// [`PendingTransition::run_for`].
    ///
    /// # Safety
    /// As [`PendingTransition::run_for`].
    pub unsafe fn run_for(&self, owner: *mut c_void) -> TransitionResult {
        // SAFETY: the caller's contract.
        unsafe { run_owned(self.owner_slot, owner, self.cb, self.context) }
    }
}

/// Write `owner` into the owner slot, then run the callback.
///
/// # Safety
/// As [`PendingTransition::run_for`].
unsafe fn run_owned(
    slot: Option<core::ptr::NonNull<*mut c_void>>,
    owner: *mut c_void,
    cb: Option<LifecycleCallbackFnCtx>,
    context: *mut c_void,
) -> TransitionResult {
    if let Some(slot) = slot {
        // SAFETY: live and writable, by the caller's contract.
        unsafe { slot.as_ptr().write(owner) };
    }
    // SAFETY: the caller's contract.
    unsafe { run_callback(cb, context) }
}

/// What [`LifecyclePollingNodeCtx::finish_transition`] leaves to do.
#[derive(Debug)]
#[must_use]
pub enum TransitionStep {
    /// The transition is landed; its outcome.
    Done(Result<LifecycleState, LifecycleError>),
    /// Its callback returned ERROR: run `on_error`, then
    /// [`LifecyclePollingNodeCtx::finish_recovery`].
    Recover(PendingRecovery),
}

/// Run one callback slot. An empty slot succeeds, as rclcpp's base
/// callbacks (`on_error` included) return SUCCESS.
///
/// # Safety
/// The registered callback and its context are valid.
unsafe fn run_callback(
    cb: Option<LifecycleCallbackFnCtx>,
    context: *mut c_void,
) -> TransitionResult {
    match cb {
        Some(f) => {
            // SAFETY: the caller guarantees the registered callback and its
            // context are valid.
            let raw = unsafe { f(context) };
            TransitionResult::from_u8(raw).unwrap_or(TransitionResult::Error)
        }
        None => TransitionResult::Success,
    }
}

impl Default for LifecyclePollingNodeCtx {
    fn default() -> Self {
        Self::new()
    }
}

/// Which transition callback slot to register in [`LifecyclePollingNodeCtx::register`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleCallbackSlot {
    /// `Unconfigured -> Inactive`
    Configure,
    /// `Inactive -> Active`
    Activate,
    /// `Active -> Inactive`
    Deactivate,
    /// `Inactive -> Unconfigured`
    Cleanup,
    /// any state -> `Finalized`
    Shutdown,
    /// `ErrorProcessing -> Unconfigured`
    Error,
}

// ═══════════════════════════════════════════════════════════════════════════
// SAFE LIFECYCLE-CALLBACK TRAIT (issue 0335 / phase-317)
// ═══════════════════════════════════════════════════════════════════════════

/// Safe lifecycle-callback surface, symmetric with the C++ `nros::LifecycleNode`
/// (rclcpp `LifecycleNodeInterface`). Implement the transitions you need; the
/// rest default to `Success`, `on_error` included, matching rclcpp's
/// non-pure-virtual defaults. Register the node with
/// `Executor::register_lifecycle_node`,
/// which binds the five REP-2002 services and wires each transition here — no
/// `unsafe` in user code.
///
/// # Example
/// ```ignore
/// struct MyNode { configured: bool }
/// impl LifecycleCallbacks for MyNode {
///     fn on_configure(&mut self) -> TransitionResult {
///         self.configured = true;
///         TransitionResult::Success
///     }
/// }
/// executor.register_lifecycle_node(&mut my_node)?;
/// ```
///
/// Unlike rclcpp's `on_*(const State& previous)`, the callbacks take no
/// `previous` argument: the FFI callback boundary ([`LifecycleCallbackFnCtx`])
/// carries only the user context, and the [`LifecyclePollingNode`] fn-pointer
/// API is likewise state-less. Read the current state via
/// `Executor::lifecycle_state_machine`
/// `.state()` if a transition needs it.
pub trait LifecycleCallbacks {
    /// `Unconfigured -> Inactive`. Default: `Success`.
    // GitHub #8152.
    /// Where this node keeps the executor pointer its callbacks reach the
    /// executor through, if it keeps one. The executor writes the pointer
    /// it drives the transition through here before each callback, so a
    /// callback never reaches the executor through a stale pointer; see
    /// [`LifecyclePollingNodeCtx::set_owner_slot`]. The default keeps none.
    fn executor_slot(&mut self) -> Option<core::ptr::NonNull<*mut c_void>> {
        None
    }

    fn on_configure(&mut self) -> TransitionResult {
        TransitionResult::Success
    }
    /// `Inactive -> Active`. Default: `Success`.
    fn on_activate(&mut self) -> TransitionResult {
        TransitionResult::Success
    }
    /// `Active -> Inactive`. Default: `Success`.
    fn on_deactivate(&mut self) -> TransitionResult {
        TransitionResult::Success
    }
    /// `Inactive -> Unconfigured`. Default: `Success`.
    fn on_cleanup(&mut self) -> TransitionResult {
        TransitionResult::Success
    }
    /// any state `-> Finalized`. Default: `Success`.
    fn on_shutdown(&mut self) -> TransitionResult {
        TransitionResult::Success
    }
    /// Runs when another callback returns `Error`; its `Success` lands in
    /// `Unconfigured`, anything else in `Finalized`. Default: `Success`, as
    /// rclcpp's base `on_error` returns.
    fn on_error(&mut self) -> TransitionResult {
        TransitionResult::Success
    }
}

/// Monomorphized `extern "C"` trampolines that recover `&mut T` from the FFI
/// context pointer and dispatch to the [`LifecycleCallbacks`] method. rustc
/// emits one per `T`, so there is no closure box — `no_std`-safe. Registered by
/// `Executor::register_lifecycle_node`;
/// not meant to be called directly.
pub mod trampolines {
    use super::{LifecycleCallbacks, TransitionResult};
    use core::ffi::c_void;

    macro_rules! trampoline {
        ($name:ident, $method:ident) => {
            /// # Safety
            /// `ctx` must be a `*mut T` that outlives the registration and is not
            /// aliased for the duration of the call (the executor spins
            /// single-threaded, so no concurrent `&mut T` exists).
            pub unsafe extern "C" fn $name<T: LifecycleCallbacks>(ctx: *mut c_void) -> u8 {
                if ctx.is_null() {
                    return TransitionResult::Error as u8;
                }
                // SAFETY: caller (`register_lifecycle_node`) set `ctx` to a live
                // `&mut T`; the spin loop invokes this synchronously, so the
                // reference is unique for the call.
                let node = unsafe { &mut *(ctx as *mut T) };
                node.$method() as u8
            }
        };
    }

    trampoline!(on_configure, on_configure);
    trampoline!(on_activate, on_activate);
    trampoline!(on_deactivate, on_deactivate);
    trampoline!(on_cleanup, on_cleanup);
    trampoline!(on_shutdown, on_shutdown);
    trampoline!(on_error, on_error);
}

#[cfg(test)]
mod tests {
    use super::*;

    // ═══════════════════════════════════════════════════════════════════════
    // Transition announcements (issue 1587)
    // ═══════════════════════════════════════════════════════════════════════

    #[cfg(feature = "lifecycle-services")]
    #[test]
    fn every_executed_transition_is_recorded_once() {
        let mut sm = LifecyclePollingNodeCtx::new();
        // SAFETY: no callbacks registered, so no FFI pointer is invoked.
        unsafe { sm.trigger_transition(LifecycleTransition::Configure) }.expect("configure");

        // As rcl publishes it: into the transition state, then out of it.
        let into = sm.take_announcement().expect("the move into configuring");
        assert_eq!(
            into.start_state,
            AnnouncedState::Primary(LifecycleState::Unconfigured)
        );
        assert_eq!(
            into.goal_state,
            AnnouncedState::Transitioning(LifecycleTransition::Configure)
        );
        let out = sm.take_announcement().expect("the move out of configuring");
        assert_eq!(
            out.start_state,
            AnnouncedState::Transitioning(LifecycleTransition::Configure)
        );
        assert_eq!(
            out.goal_state,
            AnnouncedState::Primary(LifecycleState::Inactive)
        );
        assert!(
            sm.take_announcement().is_none(),
            "one transition, two records"
        );
        assert_eq!(sm.take_dropped_announcements(), 0);
    }

    #[cfg(feature = "lifecycle-services")]
    #[test]
    fn an_error_is_three_records_ending_where_on_error_lands() {
        unsafe extern "C" fn error(_ctx: *mut c_void) -> u8 {
            TransitionResult::Error as u8
        }
        let mut sm = LifecyclePollingNodeCtx::new();
        sm.register(LifecycleCallbackSlot::Configure, Some(error));
        // SAFETY: `error` touches nothing.
        let _ = unsafe { sm.trigger_transition(LifecycleTransition::Configure) };
        let mut records = std::vec::Vec::new();
        while let Some(ev) = sm.take_announcement() {
            records.push((ev.start_state, ev.goal_state));
        }
        use AnnouncedState::{Primary, Transitioning};
        assert_eq!(
            records,
            [
                (
                    Primary(LifecycleState::Unconfigured),
                    Transitioning(LifecycleTransition::Configure)
                ),
                (
                    Transitioning(LifecycleTransition::Configure),
                    Primary(LifecycleState::ErrorProcessing)
                ),
                (
                    Primary(LifecycleState::ErrorProcessing),
                    Primary(LifecycleState::Unconfigured)
                ),
            ]
        );
    }

    #[cfg(feature = "lifecycle-services")]
    #[test]
    fn a_rejected_transition_records_nothing() {
        let mut sm = LifecyclePollingNodeCtx::new();
        // Activate is illegal from Unconfigured: no callback runs and no
        // state changes, so there is nothing to announce.
        // SAFETY: no callbacks registered.
        assert!(unsafe { sm.trigger_transition(LifecycleTransition::Activate) }.is_err());
        assert!(sm.take_announcement().is_none());
        assert_eq!(sm.take_dropped_announcements(), 0);
    }

    #[cfg(feature = "lifecycle-services")]
    #[test]
    fn an_undrained_queue_counts_its_losses_instead_of_hiding_them() {
        let mut sm = LifecyclePollingNodeCtx::new();
        // Configure/Cleanup cycles indefinitely between Unconfigured and
        // Inactive, so this drives more transitions than the queue holds
        // without ever draining it. Each one is two records.
        let runs = TRANSITION_ANNOUNCEMENT_QUEUE / 2 + 3;
        for i in 0..runs {
            let t = if i % 2 == 0 {
                LifecycleTransition::Configure
            } else {
                LifecycleTransition::Cleanup
            };
            // SAFETY: no callbacks registered.
            unsafe { sm.trigger_transition(t) }.expect("legal transition");
        }
        let mut drained = 0;
        while sm.take_announcement().is_some() {
            drained += 1;
        }
        assert_eq!(drained, TRANSITION_ANNOUNCEMENT_QUEUE);
        assert_eq!(
            sm.take_dropped_announcements() as usize,
            2 * runs - TRANSITION_ANNOUNCEMENT_QUEUE,
            "the overflow is COUNTED — a bounded table that discards silently is \
             the defect the zpico reply slots already answered"
        );
        assert_eq!(
            sm.take_dropped_announcements(),
            0,
            "read-and-clear: a burst is reported once, not every spin thereafter"
        );
    }

    // ═══════════════════════════════════════════════════════════════════════
    // Safe LifecycleCallbacks trait (issue 0335 / phase-317)
    // ═══════════════════════════════════════════════════════════════════════

    struct DemoNode {
        configured: bool,
    }
    impl LifecycleCallbacks for DemoNode {
        fn on_configure(&mut self) -> TransitionResult {
            self.configured = true;
            TransitionResult::Success
        }
        fn on_error(&mut self) -> TransitionResult {
            TransitionResult::Error
        }
        // on_activate / on_deactivate / on_cleanup / on_shutdown use the defaults.
    }

    #[test]
    fn trampoline_dispatches_to_trait_impl_and_defaults() {
        let mut n = DemoNode { configured: false };
        let ctx = &mut n as *mut DemoNode as *mut c_void;

        // Overridden method runs and mutates through the recovered &mut.
        let rc = unsafe { trampolines::on_configure::<DemoNode>(ctx) };
        assert_eq!(rc, TransitionResult::Success as u8);
        assert!(n.configured);

        // Defaulted method returns Success without an override.
        let rc = unsafe { trampolines::on_activate::<DemoNode>(&mut n as *mut _ as *mut c_void) };
        assert_eq!(rc, TransitionResult::Success as u8);

        // Overridden on_error returns Error.
        let rc = unsafe { trampolines::on_error::<DemoNode>(&mut n as *mut _ as *mut c_void) };
        assert_eq!(rc, TransitionResult::Error as u8);

        // Null ctx is Error, never a deref.
        let rc = unsafe { trampolines::on_configure::<DemoNode>(core::ptr::null_mut()) };
        assert_eq!(rc, TransitionResult::Error as u8);
    }

    #[test]
    fn ctx_state_machine_drives_trait_through_a_transition() {
        // The seam `register_lifecycle_node` builds on: set_context + register a
        // monomorphized trampoline, then a transition dispatches to the trait.
        let mut n = DemoNode { configured: false };
        let mut sm = LifecyclePollingNodeCtx::new();
        sm.set_context(&mut n as *mut DemoNode as *mut c_void);
        sm.register(
            LifecycleCallbackSlot::Configure,
            Some(trampolines::on_configure::<DemoNode>),
        );

        // SAFETY: `n` outlives `sm`; the transition runs synchronously here.
        let new_state =
            unsafe { sm.trigger_transition(LifecycleTransition::Configure) }.expect("configure");

        assert!(n.configured, "the trait's on_configure ran");
        assert_eq!(new_state, LifecycleState::Inactive);
    }

    #[test]
    fn raw_extern_c_callbacks_drive_the_ctx_state_machine() {
        // Issue 0335 — the raw-FFI shape the `linux/rust/lifecycle-node` example
        // used to demonstrate (a user hand-writing `extern "C"` callbacks against
        // the C-parity seam). Relocated here as automated coverage so the example
        // can show the safe `LifecycleCallbacks` trait instead of an FFI test.
        unsafe extern "C" fn cb_success(_ctx: *mut c_void) -> u8 {
            TransitionResult::Success as u8
        }
        let mut sm = LifecyclePollingNodeCtx::new();
        sm.register(LifecycleCallbackSlot::Configure, Some(cb_success));
        sm.register(LifecycleCallbackSlot::Activate, Some(cb_success));

        // SAFETY: the callbacks ignore the (null) context.
        let s =
            unsafe { sm.trigger_transition(LifecycleTransition::Configure) }.expect("configure");
        assert_eq!(s, LifecycleState::Inactive);
        let s = unsafe { sm.trigger_transition(LifecycleTransition::Activate) }.expect("activate");
        assert_eq!(s, LifecycleState::Active);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // LifecyclePollingNode tests (no_std, always available)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_polling_node_initial_state() {
        let node = LifecyclePollingNode::new();
        assert_eq!(node.state(), LifecycleState::Unconfigured);
    }

    #[test]
    fn test_polling_node_default() {
        let node = LifecyclePollingNode::default();
        assert_eq!(node.state(), LifecycleState::Unconfigured);
    }

    #[test]
    fn test_polling_node_happy_path() {
        let mut node = LifecyclePollingNode::new();

        assert_eq!(node.configure().unwrap(), LifecycleState::Inactive);
        assert_eq!(node.activate().unwrap(), LifecycleState::Active);
        assert_eq!(node.deactivate().unwrap(), LifecycleState::Inactive);
        assert_eq!(node.shutdown().unwrap(), LifecycleState::Finalized);
    }

    #[test]
    fn test_polling_node_cleanup_cycle() {
        let mut node = LifecyclePollingNode::new();

        node.configure().unwrap();
        assert_eq!(node.cleanup().unwrap(), LifecycleState::Unconfigured);

        // Can configure again
        assert_eq!(node.configure().unwrap(), LifecycleState::Inactive);
    }

    #[test]
    fn test_polling_node_invalid_transition() {
        let mut node = LifecyclePollingNode::new();

        let err = node.activate().unwrap_err();
        assert_eq!(
            err,
            LifecycleError::InvalidTransition {
                from: LifecycleState::Unconfigured,
                transition: LifecycleTransition::Activate,
            }
        );
    }

    #[test]
    fn test_polling_node_finalized_rejection() {
        let mut node = LifecyclePollingNode::new();
        node.shutdown().unwrap();

        assert_eq!(node.configure().unwrap_err(), LifecycleError::NodeFinalized);
        assert_eq!(node.shutdown().unwrap_err(), LifecycleError::NodeFinalized);
    }

    fn on_configure_success() -> TransitionResult {
        TransitionResult::Success
    }

    fn on_configure_failure() -> TransitionResult {
        TransitionResult::Failure
    }

    fn on_configure_error() -> TransitionResult {
        TransitionResult::Error
    }

    #[test]
    fn test_polling_node_callback_success() {
        let mut node = LifecyclePollingNode::new();
        node.register_on_configure(on_configure_success);

        assert_eq!(node.configure().unwrap(), LifecycleState::Inactive);
    }

    #[test]
    fn test_polling_node_callback_failure_rollback() {
        let mut node = LifecyclePollingNode::new();
        node.register_on_configure(on_configure_failure);

        let err = node.configure().unwrap_err();
        assert_eq!(
            err,
            LifecycleError::CallbackFailed {
                transition: LifecycleTransition::Configure,
                result: TransitionResult::Failure,
            }
        );
        // State rolled back to Unconfigured
        assert_eq!(node.state(), LifecycleState::Unconfigured);
    }

    #[test]
    fn test_polling_node_callback_error() {
        let mut node = LifecyclePollingNode::new();
        node.register_on_configure(on_configure_error);

        let err = node.configure().unwrap_err();
        assert_eq!(
            err,
            LifecycleError::CallbackFailed {
                transition: LifecycleTransition::Configure,
                result: TransitionResult::Error,
            }
        );
        // `on_error` ran at once (the default succeeds), so the node never
        // rests in ErrorProcessing.
        assert_eq!(node.state(), LifecycleState::Unconfigured);
    }

    fn on_error_failure() -> TransitionResult {
        TransitionResult::Failure
    }

    #[test]
    fn test_polling_node_error_runs_on_error_and_its_result_decides() {
        // on_error SUCCESS: back to Unconfigured, ready to configure again.
        let mut node = LifecyclePollingNode::new();
        node.register_on_configure(on_configure_error);
        node.register_on_error(on_configure_success);
        assert!(node.configure().is_err());
        assert_eq!(node.state(), LifecycleState::Unconfigured);

        // on_error FAILURE: Finalized, as rcl's TRANSITION_ON_ERROR_FAILURE.
        let mut node = LifecyclePollingNode::new();
        node.register_on_configure(on_configure_error);
        node.register_on_error(on_error_failure);
        assert!(node.configure().is_err());
        assert_eq!(node.state(), LifecycleState::Finalized);
    }

    #[test]
    fn test_polling_node_bring_up() {
        let mut node = LifecyclePollingNode::new();
        assert_eq!(node.bring_up().unwrap(), LifecycleState::Active);
    }

    #[test]
    fn test_polling_node_bring_up_stops_on_configure_failure() {
        let mut node = LifecyclePollingNode::new();
        node.register_on_configure(on_configure_failure);

        let err = node.bring_up().unwrap_err();
        assert_eq!(
            err,
            LifecycleError::CallbackFailed {
                transition: LifecycleTransition::Configure,
                result: TransitionResult::Failure,
            }
        );
        // State is still Unconfigured, activate was never attempted
        assert_eq!(node.state(), LifecycleState::Unconfigured);
    }

    #[test]
    fn test_polling_node_shutdown_from_each_state() {
        // From Unconfigured
        let mut node = LifecyclePollingNode::new();
        assert_eq!(node.shutdown().unwrap(), LifecycleState::Finalized);

        // From Inactive
        let mut node = LifecyclePollingNode::new();
        node.configure().unwrap();
        assert_eq!(node.shutdown().unwrap(), LifecycleState::Finalized);

        // From Active
        let mut node = LifecyclePollingNode::new();
        node.bring_up().unwrap();
        assert_eq!(node.shutdown().unwrap(), LifecycleState::Finalized);
    }

    #[test]
    fn test_polling_node_no_callback_defaults_success() {
        // Without any callbacks registered, transitions should succeed
        let mut node = LifecyclePollingNode::new();
        assert_eq!(node.configure().unwrap(), LifecycleState::Inactive);
        assert_eq!(node.activate().unwrap(), LifecycleState::Active);
        assert_eq!(node.deactivate().unwrap(), LifecycleState::Inactive);
        assert_eq!(node.cleanup().unwrap(), LifecycleState::Unconfigured);
        assert_eq!(node.shutdown().unwrap(), LifecycleState::Finalized);
    }

    fn on_shutdown_success() -> TransitionResult {
        TransitionResult::Success
    }

    #[test]
    fn test_polling_node_shutdown_callback_invoked() {
        let mut node = LifecyclePollingNode::new();
        node.register_on_shutdown(on_shutdown_success);

        // Shutdown from Unconfigured should invoke the shutdown callback
        assert_eq!(node.shutdown().unwrap(), LifecycleState::Finalized);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // LifecyclePollingNodeCtx tests (C FFI shape)
    // ═══════════════════════════════════════════════════════════════════════

    unsafe extern "C" fn ctx_cb_success(_: *mut c_void) -> u8 {
        TransitionResult::Success as u8
    }
    unsafe extern "C" fn ctx_cb_failure(_: *mut c_void) -> u8 {
        TransitionResult::Failure as u8
    }
    unsafe extern "C" fn ctx_cb_error(_: *mut c_void) -> u8 {
        TransitionResult::Error as u8
    }

    #[test]
    fn test_ctx_node_happy_path() {
        unsafe {
            let mut node = LifecyclePollingNodeCtx::new();
            node.register(LifecycleCallbackSlot::Configure, Some(ctx_cb_success));
            node.register(LifecycleCallbackSlot::Activate, Some(ctx_cb_success));
            node.register(LifecycleCallbackSlot::Deactivate, Some(ctx_cb_success));
            node.register(LifecycleCallbackSlot::Shutdown, Some(ctx_cb_success));

            assert_eq!(
                node.trigger_transition(LifecycleTransition::Configure)
                    .unwrap(),
                LifecycleState::Inactive
            );
            assert_eq!(
                node.trigger_transition(LifecycleTransition::Activate)
                    .unwrap(),
                LifecycleState::Active
            );
            assert_eq!(
                node.trigger_transition(LifecycleTransition::Deactivate)
                    .unwrap(),
                LifecycleState::Inactive
            );
            assert_eq!(
                node.trigger_transition(LifecycleTransition::ShutdownInactive)
                    .unwrap(),
                LifecycleState::Finalized
            );
        }
    }

    #[test]
    fn test_ctx_node_invalid_transition() {
        unsafe {
            let mut node = LifecyclePollingNodeCtx::new();
            let err = node
                .trigger_transition(LifecycleTransition::Activate)
                .unwrap_err();
            assert_eq!(
                err,
                LifecycleError::InvalidTransition {
                    from: LifecycleState::Unconfigured,
                    transition: LifecycleTransition::Activate,
                }
            );
            assert_eq!(node.state(), LifecycleState::Unconfigured);
        }
    }

    #[test]
    fn test_ctx_node_callback_failure_rolls_back() {
        unsafe {
            let mut node = LifecyclePollingNodeCtx::new();
            node.register(LifecycleCallbackSlot::Configure, Some(ctx_cb_failure));
            assert!(
                node.trigger_transition(LifecycleTransition::Configure)
                    .is_err()
            );
            assert_eq!(node.state(), LifecycleState::Unconfigured);
        }
    }

    #[test]
    fn test_ctx_node_callback_error_runs_on_error() {
        unsafe {
            // No on_error registered: the default succeeds.
            let mut node = LifecyclePollingNodeCtx::new();
            node.register(LifecycleCallbackSlot::Configure, Some(ctx_cb_error));
            let err = node
                .trigger_transition(LifecycleTransition::Configure)
                .unwrap_err();
            assert_eq!(
                err,
                LifecycleError::CallbackFailed {
                    transition: LifecycleTransition::Configure,
                    result: TransitionResult::Error,
                },
                "the transition reports the original ERROR, as rclcpp does"
            );
            assert_eq!(node.state(), LifecycleState::Unconfigured);

            // on_error itself errors: Finalized.
            let mut node = LifecyclePollingNodeCtx::new();
            node.register(LifecycleCallbackSlot::Activate, Some(ctx_cb_error));
            node.register(LifecycleCallbackSlot::Error, Some(ctx_cb_error));
            node.trigger_transition(LifecycleTransition::Configure)
                .unwrap();
            assert!(
                node.trigger_transition(LifecycleTransition::Activate)
                    .is_err()
            );
            assert_eq!(node.state(), LifecycleState::Finalized);
        }
    }

    #[test]
    fn a_callback_sees_its_transition_in_progress() {
        use core::sync::atomic::{AtomicU8, Ordering};
        static SEEN: AtomicU8 = AtomicU8::new(0);
        unsafe extern "C" fn look(ctx: *mut c_void) -> u8 {
            // SAFETY: the test passes its machine as the context.
            let sm = unsafe { &*(ctx as *const LifecyclePollingNodeCtx) };
            let seen = match sm.transition_in_progress() {
                Some(LifecycleTransition::Configure) => 1,
                Some(_) => 2,
                None => 3,
            };
            SEEN.store(seen, Ordering::Relaxed);
            TransitionResult::Success as u8
        }
        let mut node = LifecyclePollingNodeCtx::new();
        node.register(LifecycleCallbackSlot::Configure, Some(look));
        let sm: *mut LifecyclePollingNodeCtx = &mut node;
        // SAFETY: `sm` is the only path to the machine until it returns, and
        // `look` reads it through the context, which is `sm`.
        unsafe {
            (*sm).set_context(sm as *mut c_void);
            LifecyclePollingNodeCtx::trigger_transition_raw(sm, LifecycleTransition::Configure)
        }
        .unwrap();
        assert_eq!(SEEN.load(Ordering::Relaxed), 1, "inside on_configure");
        assert_eq!(node.transition_in_progress(), None, "after it");
    }

    #[test]
    fn test_ctx_node_finalized_rejects() {
        unsafe {
            let mut node = LifecyclePollingNodeCtx::new();
            node.finalize();
            let err = node
                .trigger_transition(LifecycleTransition::Configure)
                .unwrap_err();
            assert_eq!(err, LifecycleError::NodeFinalized);
        }
    }

    #[test]
    fn test_ctx_node_context_passed() {
        use core::sync::atomic::{AtomicU32, Ordering};
        static SEEN: AtomicU32 = AtomicU32::new(0);
        unsafe extern "C" fn cb_record(ctx: *mut c_void) -> u8 {
            SEEN.store(ctx as usize as u32, Ordering::Relaxed);
            TransitionResult::Success as u8
        }

        unsafe {
            let mut node = LifecyclePollingNodeCtx::new();
            node.set_context(0xBEEFu32 as usize as *mut c_void);
            node.register(LifecycleCallbackSlot::Configure, Some(cb_record));
            let _ = node.trigger_transition(LifecycleTransition::Configure);
            assert_eq!(SEEN.load(Ordering::Relaxed), 0xBEEF);
        }
    }

    #[test]
    fn test_ctx_node_clear_callbacks_resets() {
        unsafe {
            let mut node = LifecyclePollingNodeCtx::new();
            node.set_context(core::ptr::dangling_mut::<c_void>());
            node.register(LifecycleCallbackSlot::Configure, Some(ctx_cb_success));
            node.clear_callbacks();
            assert!(node.context().is_null());
            // With no callback, transition still succeeds (default = Success).
            assert_eq!(
                node.trigger_transition(LifecycleTransition::Configure)
                    .unwrap(),
                LifecycleState::Inactive
            );
        }
    }
}

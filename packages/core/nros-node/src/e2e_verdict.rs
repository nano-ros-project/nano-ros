//! Paths released by E2E verdicts: the image-wide sink that copies each
//! verdict on a companion frame into the bounded queue of every path that
//! listens to its topic, and the executor dispatch that hands each queued
//! verdict to the path's callback.
//!
//! A contract declares such a path on a node:
//!
//! ```yaml
//! paths:
//!   report:
//!     trigger: { event: { e2e_verdict: { topics: [/cmd], depth: 8 } } }
//! ```
//!
//! and the generated entry installs one [`VerdictPath`] per path
//! ([`install_e2e_verdict_table`]) before any subscription is created. That
//! claims the process's one fault hook ([`nros_rmw::companion::claim_fault_hook`]):
//! a hand-installed hook would take the verdicts away from the paths, so
//! [`set_fault_hook`](nros_rmw::companion::set_fault_hook) is refused from then
//! on.
//!
//! Each verdict for a listed topic is copied into the path's queue on the
//! thread that took the frame, which never runs the path's callback: the
//! executor does, from a guard condition the path's queue triggers
//! ([`Executor::register_e2e_verdict_queue`]), so the receive path stays as
//! short as it was.
//!
//! **Overflow.** When the queue is full the new verdict is dropped and
//! counted, and the next delivered verdict carries the count
//! ([`VerdictEvent::dropped`]): the verdicts lost since the previous delivery.
//! Dropping the newest keeps the first fault of a burst, and the receive path
//! never blocks. The gap also shows as a jump in [`VerdictEvent::reported`].
//!
//! Two checking subscriptions on one topic deliver two verdicts per bad frame,
//! each with its own counters: nothing is deduplicated.
//!
//! [`Executor::register_e2e_verdict_queue`]: crate::executor::Executor::register_e2e_verdict_queue
// GitHub #7776 (ros-contract v0.3.70): the verdict is a declared input of the
// reporter's path, not a hook the application wires to a callback by hand.

use core::{
    cell::UnsafeCell,
    mem::MaybeUninit,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering},
};

use nros_rmw::companion::{CompanionFault, REPORT_TOPIC_BYTES, Verdict};

use crate::executor::GuardCondition;
#[cfg(any(has_rmw, test))]
use crate::executor::{HandleId, NodeError};

/// One verdict, as a path's callback receives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerdictEvent {
    topic: heapless::String<REPORT_TOPIC_BYTES>,
    /// The Data ID the reporting subscription expects.
    pub data_id: u16,
    /// What was wrong with the frame.
    pub verdict: Verdict,
    /// Frames the reporting subscription has refused so far.
    pub refused: u32,
    /// Frames the reporting subscription has reported so far, refused or
    /// judged, this one included.
    pub reported: u32,
    /// Verdicts this path's queue dropped since the previous delivery,
    /// because it was full.
    pub dropped: u32,
}

impl VerdictEvent {
    /// The original topic the frame was on (cut at
    /// [`REPORT_TOPIC_BYTES`], as every report is).
    #[must_use]
    pub fn topic(&self) -> &str {
        self.topic.as_str()
    }

    fn of(fault: &CompanionFault<'_>) -> Self {
        let mut topic = heapless::String::new();
        for c in fault.topic.chars() {
            if topic.push(c).is_err() {
                break;
            }
        }
        Self {
            topic,
            data_id: fault.data_id,
            verdict: fault.verdict,
            refused: fault.refused,
            reported: fault.reported,
            dropped: 0,
        }
    }
}

/// Tries a producer makes for the queue's lock before it counts its verdict
/// as dropped. The lock is held only to copy one verdict in or out, so it is
/// contended only by another thread doing the same; bounded, so the receive
/// path never waits on a holder that was preempted.
const LOCK_TRIES: u32 = 64;

/// A path's verdict queue, as the sink and the executor reach it.
pub trait VerdictQueueDyn: Sync {
    /// Copy `fault` in, or count it as dropped when the queue is full; then
    /// wake the path's dispatch. Never blocks. Whether it was queued.
    fn offer(&self, fault: &CompanionFault<'_>) -> bool;
    /// The oldest queued verdict, carrying the drops since the previous one
    /// taken.
    fn take(&self) -> Option<VerdictEvent>;
    /// The queue's depth: the contract's `depth`.
    fn depth(&self) -> usize;
    /// Bind the guard condition [`offer`](Self::offer) triggers. Once only.
    ///
    /// # Errors
    ///
    /// `Err(trigger)` when one is bound already.
    fn arm(&self, trigger: GuardCondition<'static>) -> Result<(), GuardCondition<'static>>;
    /// Whether a guard condition is bound.
    fn armed(&self) -> bool;
}

/// One slot of a verdict queue.
pub type VerdictSlot = UnsafeCell<MaybeUninit<VerdictEvent>>;

/// A verdict queue's state, apart from its slots: the same for a queue of a
/// fixed depth ([`VerdictQueue`]) and one over caller storage
/// ([`SliceVerdictQueue`]).
struct QueueState {
    lock: AtomicBool,
    head: UnsafeCell<usize>,
    len: UnsafeCell<usize>,
    dropped: AtomicU32,
    armed: AtomicBool,
    trigger: UnsafeCell<Option<GuardCondition<'static>>>,
}

impl QueueState {
    const fn new() -> Self {
        Self {
            lock: AtomicBool::new(false),
            head: UnsafeCell::new(0),
            len: UnsafeCell::new(0),
            dropped: AtomicU32::new(0),
            armed: AtomicBool::new(false),
            trigger: UnsafeCell::new(None),
        }
    }

    fn try_lock(&self) -> bool {
        for _ in 0..LOCK_TRIES {
            if self
                .lock
                .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return true;
            }
            core::hint::spin_loop();
        }
        false
    }

    fn unlock(&self) {
        self.lock.store(false, Ordering::Release);
    }

    fn wake(&self) {
        if self.armed.load(Ordering::Acquire) {
            // SAFETY: written once before `armed` was published.
            if let Some(g) = unsafe { &*self.trigger.get() } {
                g.trigger();
            }
        }
    }

    fn offer(&self, slots: &[VerdictSlot], fault: &CompanionFault<'_>) -> bool {
        let n = slots.len();
        let queued = if self.try_lock() {
            // SAFETY: the lock is held.
            let (head, len) = unsafe { (*self.head.get(), &mut *self.len.get()) };
            let queued = *len < n;
            if queued {
                // SAFETY: the lock is held, and slot `head + len` is free.
                unsafe { (*slots[(head + *len) % n].get()).write(VerdictEvent::of(fault)) };
                *len += 1;
            }
            self.unlock();
            queued
        } else {
            false
        };
        if !queued {
            self.dropped.fetch_add(1, Ordering::AcqRel);
        }
        self.wake();
        queued
    }

    fn take(&self, slots: &[VerdictSlot]) -> Option<VerdictEvent> {
        if !self.try_lock() {
            // A producer holds it: the verdict it is adding triggers the guard
            // again, so this pass loses nothing by leaving it.
            return None;
        }
        // SAFETY: the lock is held.
        let (head, len) = unsafe { (&mut *self.head.get(), &mut *self.len.get()) };
        let ev = (*len > 0).then(|| {
            // SAFETY: the lock is held; the `len` slots from `head` are
            // initialised.
            let ev = unsafe { (*slots[*head].get()).assume_init_read() };
            *head = (*head + 1) % slots.len();
            *len -= 1;
            ev
        });
        self.unlock();
        ev.map(|mut ev| {
            ev.dropped = self.dropped.swap(0, Ordering::AcqRel);
            ev
        })
    }

    fn arm(&self, trigger: GuardCondition<'static>) -> Result<(), GuardCondition<'static>> {
        if !self.try_lock() {
            return Err(trigger);
        }
        if self.armed.load(Ordering::Acquire) {
            self.unlock();
            return Err(trigger);
        }
        // SAFETY: not armed yet, so nothing reads `trigger`; the lock keeps a
        // second `arm` out.
        unsafe { *self.trigger.get() = Some(trigger) };
        self.armed.store(true, Ordering::Release);
        // SAFETY: the lock is held.
        let pending = unsafe { *self.len.get() } > 0;
        self.unlock();
        if pending {
            // Verdicts that came before the path's callback was registered.
            self.wake();
        }
        Ok(())
    }
}

/// A bounded verdict queue of depth `N`, the contract's `depth`: a `static`
/// in the generated entry, one per path.
pub struct VerdictQueue<const N: usize> {
    state: QueueState,
    slots: [VerdictSlot; N],
}

// SAFETY: `head`, `len` and the slots are read and written only while `lock`
// is held; `trigger` is written once, before `armed` is published (Release),
// and read only after `armed` is seen (Acquire); `GuardCondition` is `Sync`.
unsafe impl<const N: usize> Sync for VerdictQueue<N> {}

impl<const N: usize> Default for VerdictQueue<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> VerdictQueue<N> {
    /// An empty queue.
    #[must_use]
    pub const fn new() -> Self {
        const { assert!(N >= 1, "an E2E verdict queue holds at least one verdict") };
        Self {
            state: QueueState::new(),
            slots: [const { UnsafeCell::new(MaybeUninit::uninit()) }; N],
        }
    }
}

impl<const N: usize> VerdictQueueDyn for VerdictQueue<N> {
    fn offer(&self, fault: &CompanionFault<'_>) -> bool {
        self.state.offer(&self.slots, fault)
    }
    fn take(&self) -> Option<VerdictEvent> {
        self.state.take(&self.slots)
    }
    fn depth(&self) -> usize {
        N
    }
    fn arm(&self, trigger: GuardCondition<'static>) -> Result<(), GuardCondition<'static>> {
        self.state.arm(trigger)
    }
    fn armed(&self) -> bool {
        self.state.armed.load(Ordering::Acquire)
    }
}

/// A verdict queue over slots the caller provides: what a C or C++ entry
/// builds in its own static storage, whose depth is a run-time number.
pub struct SliceVerdictQueue {
    state: QueueState,
    slots: &'static [VerdictSlot],
}

// SAFETY: as `VerdictQueue`.
unsafe impl Sync for SliceVerdictQueue {}

impl SliceVerdictQueue {
    /// An empty queue over `slots`, whose length is its depth (at least 1).
    /// `None` for no slot.
    #[must_use]
    pub fn new(slots: &'static [VerdictSlot]) -> Option<Self> {
        (!slots.is_empty()).then(|| Self {
            state: QueueState::new(),
            slots,
        })
    }
}

impl VerdictQueueDyn for SliceVerdictQueue {
    fn offer(&self, fault: &CompanionFault<'_>) -> bool {
        self.state.offer(self.slots, fault)
    }
    fn take(&self) -> Option<VerdictEvent> {
        self.state.take(self.slots)
    }
    fn depth(&self) -> usize {
        self.slots.len()
    }
    fn arm(&self, trigger: GuardCondition<'static>) -> Result<(), GuardCondition<'static>> {
        self.state.arm(trigger)
    }
    fn armed(&self) -> bool {
        self.state.armed.load(Ordering::Acquire)
    }
}

/// One path released by E2E verdicts.
pub struct VerdictPath {
    /// The path's node, fully qualified (`/ns/node`).
    pub node_fqn: &'static str,
    /// The path's name on the node: the callback that runs it.
    pub path: &'static str,
    /// The topics whose verdicts release it, fully resolved (the contract's
    /// `all` resolved by the build).
    pub topics: &'static [&'static str],
    /// Its queue, of the contract's `depth`.
    pub queue: &'static dyn VerdictQueueDyn,
}

impl VerdictPath {
    fn listens_to(&self, topic: &str) -> bool {
        self.topics.contains(&topic)
    }
}

/// The image's paths released by E2E verdicts.
pub struct VerdictTable {
    /// One row per path.
    pub paths: &'static [VerdictPath],
}

static TABLE: AtomicPtr<VerdictTable> = AtomicPtr::new(core::ptr::null_mut());

/// Copy `fault` into the queue of every path in `paths` that listens to its
/// topic. What the installed sink does; a function of its own so a test
/// reaches it without claiming the process's hook.
pub fn deliver(paths: &[VerdictPath], fault: &CompanionFault<'_>) {
    for p in paths.iter().filter(|p| p.listens_to(fault.topic)) {
        p.queue.offer(fault);
    }
}

fn sink(fault: &CompanionFault<'_>) {
    let p = TABLE.load(Ordering::Acquire);
    if !p.is_null() {
        // SAFETY: only `install_e2e_verdict_table` stores here, and only a
        // `'static` reference.
        deliver(unsafe { &*p }.paths, fault);
    }
}

/// Install `table` and claim the process's fault hook for its sink, for good:
/// [`set_fault_hook`](nros_rmw::companion::set_fault_hook) is refused from then
/// on. Call it before creating any subscription, so no verdict is missed and a
/// plain subscription on a topic a subscriber requires sees the sink
/// installed.
pub fn install_e2e_verdict_table(table: &'static VerdictTable) {
    TABLE.store(
        table as *const VerdictTable as *mut VerdictTable,
        Ordering::Release,
    );
    nros_rmw::companion::claim_fault_hook(sink);
}

/// The installed row for path `path` of node `node_fqn`, if any.
#[must_use]
pub fn verdict_path(node_fqn: &str, path: &str) -> Option<&'static VerdictPath> {
    let p = TABLE.load(Ordering::Acquire);
    if p.is_null() {
        return None;
    }
    // SAFETY: as in `sink`.
    unsafe { &*p }
        .paths
        .iter()
        .find(|r| r.node_fqn == node_fqn && r.path == path)
}

/// The installed paths of node `node_fqn`.
pub fn verdict_paths_of(node_fqn: &str) -> impl Iterator<Item = &'static VerdictPath> + '_ {
    let p = TABLE.load(Ordering::Acquire);
    let paths: &'static [VerdictPath] = if p.is_null() {
        &[]
    } else {
        // SAFETY: as in `sink`.
        unsafe { &*p }.paths
    };
    paths.iter().filter(move |r| r.node_fqn == node_fqn)
}

// Only where an executor has a session (a backend, or the test mock).
#[cfg(any(has_rmw, test))]
impl crate::executor::Executor<'static> {
    /// Dispatch the verdicts `queue` receives to `callback`, on this
    /// executor, one call per verdict in arrival order, never on the thread
    /// that took the frame: a guard condition on `node` that the queue
    /// triggers, drained when the executor runs it.
    ///
    /// # Errors
    ///
    /// [`TransportError::InvalidArgument`](nros_rmw::TransportError::InvalidArgument)
    /// when the queue already dispatches somewhere; otherwise as
    /// [`register_guard_condition_on`](Self::register_guard_condition_on).
    pub fn register_e2e_verdict_queue<F>(
        &mut self,
        node: Option<crate::executor::NodeId>,
        queue: &'static dyn VerdictQueueDyn,
        mut callback: F,
    ) -> Result<HandleId, NodeError>
    where
        F: FnMut(&VerdictEvent) + 'static,
    {
        if queue.armed() {
            return Err(NodeError::Transport(
                nros_rmw::TransportError::InvalidArgument,
            ));
        }
        let (handle, guard) = self.register_guard_condition_on(node, move || {
            while let Some(ev) = queue.take() {
                callback(&ev);
            }
        })?;
        queue
            .arm(guard)
            .map_err(|_| NodeError::Transport(nros_rmw::TransportError::InvalidArgument))?;
        Ok(handle)
    }

    /// Dispatch the verdicts of `node`'s path `path` (the installed table's
    /// row, [`install_e2e_verdict_table`]) to `callback`, as
    /// [`register_e2e_verdict_queue`](Self::register_e2e_verdict_queue) does.
    /// `Ok(None)` when the table names no such path.
    ///
    /// # Errors
    ///
    /// As [`register_e2e_verdict_queue`](Self::register_e2e_verdict_queue).
    pub fn arm_e2e_verdict_path<F>(
        &mut self,
        node: crate::executor::NodeId,
        path: &str,
        callback: F,
    ) -> Result<Option<HandleId>, NodeError>
    where
        F: FnMut(&VerdictEvent) + 'static,
    {
        let Some(row) = self
            .node_fqn(node)
            .and_then(|fqn| verdict_path(fqn.as_str(), path))
        else {
            return Ok(None);
        };
        self.register_e2e_verdict_queue(Some(node), row.queue, callback)
            .map(Some)
    }

    /// `node`'s fully qualified name, `/ns/name`: the key the image's
    /// tables name a node by.
    pub fn node_fqn(&self, node: crate::executor::NodeId) -> Option<heapless::String<160>> {
        let (name, ns, _) = self.entity_identity(Some(node)).ok()?;
        let mut fqn = heapless::String::<160>::new();
        core::fmt::write(
            &mut fqn,
            format_args!("{}/{}", ns.trim_end_matches('/'), name),
        )
        .ok()?;
        Some(fqn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nros_rmw::companion::{FrameFault, Judged};

    fn fault(topic: &str, reported: u32) -> CompanionFault<'_> {
        CompanionFault {
            topic,
            data_id: 0x0107,
            verdict: Verdict::Refused(FrameFault::CrcMismatch),
            refused: reported,
            reported,
        }
    }

    #[test]
    fn a_verdict_for_a_listed_topic_reaches_the_queue_with_its_payload() {
        static Q: VerdictQueue<4> = VerdictQueue::new();
        static OTHER: VerdictQueue<4> = VerdictQueue::new();
        let paths = [
            VerdictPath {
                node_fqn: "/n",
                path: "report",
                topics: &["/cmd", "/state"],
                queue: &Q,
            },
            VerdictPath {
                node_fqn: "/n",
                path: "elsewhere",
                topics: &["/other"],
                queue: &OTHER,
            },
        ];
        let judged = Verdict::Judged(Judged {
            lost: 3,
            repeated: false,
            late: true,
            age_ms: Some(40),
            publisher_changed: false,
            withheld: false,
        });
        deliver(&paths, &fault("/cmd", 1));
        deliver(
            &paths,
            &CompanionFault {
                verdict: judged,
                ..fault("/state", 2)
            },
        );
        deliver(&paths, &fault("/unlisted", 3));
        let a = Q.take().expect("the first verdict");
        assert_eq!(
            (a.topic(), a.data_id, a.verdict, a.reported, a.dropped),
            (
                "/cmd",
                0x0107,
                Verdict::Refused(FrameFault::CrcMismatch),
                1,
                0
            )
        );
        let b = Q.take().expect("the second verdict");
        assert_eq!((b.topic(), b.verdict, b.reported), ("/state", judged, 2));
        assert_eq!(Q.take(), None, "an unlisted topic reaches no path");
        assert_eq!(OTHER.take(), None, "nor a path that does not list it");
    }

    #[test]
    fn a_full_queue_drops_the_newest_and_the_next_delivery_counts_them() {
        static Q: VerdictQueue<2> = VerdictQueue::new();
        let paths = [VerdictPath {
            node_fqn: "/n",
            path: "report",
            topics: &["/cmd"],
            queue: &Q,
        }];
        for reported in 1..=5 {
            deliver(&paths, &fault("/cmd", reported));
        }
        let first = Q.take().unwrap();
        assert_eq!(
            (first.reported, first.dropped),
            (1, 3),
            "the first of the burst is kept; the three past the depth are counted"
        );
        let second = Q.take().unwrap();
        assert_eq!((second.reported, second.dropped), (2, 0), "counted once");
        assert_eq!(Q.take(), None);
        deliver(&paths, &fault("/cmd", 6));
        assert_eq!(Q.take().map(|e| (e.reported, e.dropped)), Some((6, 0)));
        assert_eq!(Q.depth(), 2);
    }
}

//! E2E companion frames for C and C++ nodes: which topics are received as
//! companion frames, and the function told about every frame that is not
//! valid.
//!
//! A stock ROS 2 publisher protected by the companion library sends each
//! message of a protected topic again as a frame on `/si/e2e` plus the topic
//! name. A callback subscription on a topic listed here receives those frames
//! instead, checks each one and delivers the original message to the
//! unchanged callback; a validated callback also gets the verdict. A frame
//! that is not valid is never dropped silently: one that cannot be delivered
//! (cut, corrupted, or carrying another Data ID) and one whose message is
//! repeated, late, after a loss or from another publisher are each passed to
//! the fault callback once, on the thread that took it, in arrival order. A
//! plain callback is not handed a repeated or late message.
//!
//! Requires the `safety-e2e` capability (`NROS_SAFETY_E2E=ON`). A polling
//! subscription on a listed topic is received the same way, as a plain
//! subscription, and refused only when its buffer cannot hold a frame or the
//! image denies plain subscriptions on the topic.
// GitHub #7352 (the C/C++ half of #7325); polling narrowed by GitHub #8215.

use core::{
    ffi::{CStr, c_char, c_void},
    sync::atomic::{AtomicPtr, AtomicUsize, Ordering},
};

#[cfg(feature = "safety-e2e")]
use crate::error::RCLC_RET_REJECTED;
use crate::error::{RCL_RET_INVALID_ARGUMENT, RCL_RET_OK, RCL_RET_UNSUPPORTED, rcl_ret_t};

/// One topic received as E2E companion frames.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct rclc_e2e_companion_topic_t {
    /// The original topic, fully resolved (`"/planning/trajectory"`), NUL
    /// terminated.
    pub topic: *const c_char,
    /// The Data ID its frames carry.
    pub data_id: u16,
    /// What a plain subscription on this topic gets (one registered without
    /// the `_validated` form, so never told about a refused frame):
    /// `RCLC_E2E_COMPANION_PLAIN_WARN` (0, a row that leaves it out),
    /// `RCLC_E2E_COMPANION_PLAIN_DENY`, `RCLC_E2E_COMPANION_PLAIN_ALLOW` or
    /// `RCLC_E2E_COMPANION_PLAIN_DENY_WITHOUT_SINK`.
    /// A generated entry sets it from the image's lint level (NROS-0067).
    pub plain: u8,
    /// `1` when every subscriber of the image on the topic takes only some
    /// frames (its contract declares it `sampled`), so a frame one skipped is
    /// not a loss; `0`, a row that leaves it out, keeps the gap check. It
    /// sits in what was the row's padding, so a row written before it reads
    /// as `0`.
    // GitHub #8334.
    pub sampled: u8,
}

// GitHub #8334 -- `sampled` took a byte of the row's padding: the row is
// still two pointers wide on every target, so a table built before it, whose
// initialiser leaves it out, keeps its layout and reads `sampled` as 0.
const _: () = assert!(
    core::mem::size_of::<rclc_e2e_companion_topic_t>() == 2 * core::mem::size_of::<*const c_char>()
);

/// A plain subscription on the topic is created, and a warning is logged
/// once.
pub const RCLC_E2E_COMPANION_PLAIN_WARN: u8 = 0;
/// A plain subscription on the topic is refused (`RCLC_RET_REJECTED`).
pub const RCLC_E2E_COMPANION_PLAIN_DENY: u8 = 1;
/// A plain subscription on the topic is created, with nothing logged.
pub const RCLC_E2E_COMPANION_PLAIN_ALLOW: u8 = 2;
/// A plain subscription on the topic is created only if the fault callback
/// (`rclc_e2e_companion_set_fault_callback`) is installed by then, so every
/// sample withheld from it is reported; refused otherwise. What a topic a
/// subscriber requires gets.
pub const RCLC_E2E_COMPANION_PLAIN_DENY_WITHOUT_SINK: u8 = 3;

/// Why a companion frame could not be delivered.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum rclc_e2e_companion_fault_kind_t {
    /// Shorter than the frame header, or not a companion frame at all.
    RCLC_E2E_COMPANION_SHORT_HEADER = 1,
    /// The payload is not as long as the header declares: cut, or padded.
    RCLC_E2E_COMPANION_LENGTH_MISMATCH = 2,
    /// The CRC does not match: corrupted in transit.
    RCLC_E2E_COMPANION_CRC_MISMATCH = 3,
    /// An intact frame carrying another Data ID.
    RCLC_E2E_COMPANION_WRONG_DATA_ID = 4,
    /// A frame that carried a message whose verdict is not valid: see
    /// `lost`, `repeated`, `late`, `age_ms`, `publisher_changed` and
    /// `withheld`.
    RCLC_E2E_COMPANION_JUDGED = 5,
}

/// A companion frame that was not valid: refused (no message delivered), or
/// judged (`RCLC_E2E_COMPANION_JUDGED`: a message whose verdict is not valid).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct rclc_e2e_companion_fault_t {
    /// The original topic (not the companion topic), NUL terminated. Valid
    /// only during the callback.
    pub topic: *const c_char,
    /// Why the frame was refused, or `RCLC_E2E_COMPANION_JUDGED`.
    pub kind: rclc_e2e_companion_fault_kind_t,
    /// `RCLC_E2E_COMPANION_LENGTH_MISMATCH`: the payload bytes the header declares; else 0.
    pub declared: u32,
    /// `RCLC_E2E_COMPANION_SHORT_HEADER` and `RCLC_E2E_COMPANION_LENGTH_MISMATCH`: the bytes received; else 0.
    pub received: u32,
    /// `RCLC_E2E_COMPANION_WRONG_DATA_ID`: the Data ID the frame carries; else 0.
    pub carried: u16,
    /// `RCLC_E2E_COMPANION_WRONG_DATA_ID`: the Data ID the subscription expects; else 0.
    pub expected: u16,
    /// Frames this subscription has refused so far, this one included when
    /// it is refused.
    pub refused: u32,
    /// The Data ID the subscription expects (every kind).
    pub data_id: u16,
    /// `RCLC_E2E_COMPANION_JUDGED`: the frame was repeated or reordered.
    pub repeated: bool,
    /// `RCLC_E2E_COMPANION_JUDGED`: older than the subscription's latency
    /// bound, or of unknown age under one.
    pub late: bool,
    /// `RCLC_E2E_COMPANION_JUDGED`: the first frame of another publisher.
    pub publisher_changed: bool,
    /// `RCLC_E2E_COMPANION_JUDGED`: the message was NOT delivered, because
    /// the subscription is a plain one and the frame is repeated or late.
    pub withheld: bool,
    /// `RCLC_E2E_COMPANION_JUDGED`: frames lost just before this one
    /// (saturated); else 0.
    pub lost: u32,
    /// `RCLC_E2E_COMPANION_JUDGED`: the frame's age in ms, or
    /// `RCLC_E2E_COMPANION_AGE_UNKNOWN`; else 0.
    pub age_ms: u32,
    /// Frames this subscription has reported so far, refused or judged, this
    /// one included.
    pub reported: u32,
}

/// `age_ms` of a judged frame whose age cannot be judged.
pub const RCLC_E2E_COMPANION_AGE_UNKNOWN: u32 = u32::MAX;

/// The function told about every companion frame that is not valid.
/// `fault` is valid only during the call; `context` is what was registered.
pub type rclc_e2e_companion_fault_callback_t =
    Option<unsafe extern "C" fn(fault: *const rclc_e2e_companion_fault_t, context: *mut c_void)>;

/// One E2E verdict, as the callback of a path released by E2E verdicts
/// receives it (`trigger: { event: { e2e_verdict: { topics, depth } } }`):
/// the frame's fault, and the verdicts the path's queue dropped since the
/// previous delivery because it was full.
// GitHub #7776.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct rclc_e2e_verdict_t {
    /// The frame that was not valid, as the fault callback would see it.
    /// Its topic is valid only during the callback.
    pub fault: rclc_e2e_companion_fault_t,
    /// Verdicts this path's queue dropped since the previous delivery,
    /// because it held `depth` already. The gap also shows as a jump in
    /// `fault.reported`.
    pub dropped: u32,
}

/// The callback of a path released by E2E verdicts: called by the executor,
/// once per verdict on one of the path's topics, in arrival order. `verdict`
/// is valid only during the call; `context` is what was registered.
pub type rclc_e2e_verdict_callback_t =
    Option<unsafe extern "C" fn(verdict: *const rclc_e2e_verdict_t, context: *mut c_void)>;

static TOPICS: AtomicPtr<rclc_e2e_companion_topic_t> = AtomicPtr::new(core::ptr::null_mut());
static COUNT: AtomicUsize = AtomicUsize::new(0);

/// The table's rows, as the lookup reads them.
fn rows() -> &'static [rclc_e2e_companion_topic_t] {
    let p = TOPICS.load(Ordering::Acquire);
    let n = COUNT.load(Ordering::Acquire);
    if p.is_null() || n == 0 {
        return &[];
    }
    // SAFETY: `rclc_e2e_companion_set_table` stores a caller array it has
    // checked, which the caller keeps for the life of the process.
    unsafe { core::slice::from_raw_parts(p, n) }
}

/// The lookup `nros_node::companion` asks: the registered row whose topic is
/// `topic`.
fn lookup(topic: &str) -> Option<nros_node::companion::CompanionRow> {
    rows()
        .iter()
        // SAFETY: every row's `topic` was checked non-NULL and NUL terminated
        // at registration.
        .find(|r| unsafe { CStr::from_ptr(r.topic) }.to_bytes() == topic.as_bytes())
        .map(|r| nros_node::companion::CompanionRow {
            data_id: r.data_id,
            plain: nros_node::companion::PlainSubscription::from_u8(r.plain),
            sampled: r.sampled != 0,
        })
}

/// Set the topics this image receives as E2E companion frames: `count` rows
/// of `topics`, each a fully resolved topic, the Data ID its frames carry and
/// what a plain subscription on it gets. `count == 0` clears the table.
///
/// The array and its strings are not copied: keep them for the life of the
/// process (a `static` array of string literals). Call it before creating
/// any subscription; one created earlier is not affected.
///
/// Returns `RCL_RET_INVALID_ARGUMENT` for a NULL array with rows, or a row
/// whose topic is NULL or not absolute (`/...`), whose `plain` is not one of
/// the four `RCLC_E2E_COMPANION_PLAIN_*` values or whose `sampled` is not 0 or
/// 1, and `RCL_RET_UNSUPPORTED`
/// without the `safety-e2e` capability.
///
/// ```c
/// static const rclc_e2e_companion_topic_t topics[] = {
///     {"/planning/scenario_planning/trajectory", 0x0101},
/// };
/// rclc_e2e_companion_set_table(topics, 1);
/// ```
///
/// # Safety
/// `topics` must point to `count` rows, each `topic` a NUL-terminated string,
/// all valid for the rest of the process.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_e2e_companion_set_table(
    topics: *const rclc_e2e_companion_topic_t,
    count: usize,
) -> rcl_ret_t {
    if !nros_node::companion::ENABLED {
        return RCL_RET_UNSUPPORTED;
    }
    if count == 0 {
        nros_node::companion::set_companion_lookup(None);
        COUNT.store(0, Ordering::Release);
        TOPICS.store(core::ptr::null_mut(), Ordering::Release);
        return RCL_RET_OK;
    }
    if topics.is_null() {
        return RCL_RET_INVALID_ARGUMENT;
    }
    // SAFETY: the caller states `topics` holds `count` rows.
    let given = unsafe { core::slice::from_raw_parts(topics, count) };
    for row in given {
        if row.topic.is_null() {
            return RCL_RET_INVALID_ARGUMENT;
        }
        // SAFETY: non-NULL, and the caller states it is NUL terminated.
        let name = unsafe { CStr::from_ptr(row.topic) }.to_bytes();
        if name.first() != Some(&b'/') || core::str::from_utf8(name).is_err() {
            return RCL_RET_INVALID_ARGUMENT;
        }
        if row.plain > RCLC_E2E_COMPANION_PLAIN_DENY_WITHOUT_SINK || row.sampled > 1 {
            return RCL_RET_INVALID_ARGUMENT;
        }
    }
    COUNT.store(0, Ordering::Release);
    TOPICS.store(topics as *mut rclc_e2e_companion_topic_t, Ordering::Release);
    COUNT.store(count, Ordering::Release);
    nros_node::companion::set_companion_lookup(Some(lookup));
    RCL_RET_OK
}

static CALLBACK: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
static CONTEXT: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());

/// Topic bytes a fault carries to C, NUL included; a longer topic is cut.
const TOPIC_COPY: usize = 257;

/// `f` as C reads it, its topic copied into `name`, which must outlive the
/// result.
#[cfg(feature = "safety-e2e")]
fn c_fault(
    topic: &str,
    data_id: u16,
    verdict: nros_rmw::companion::Verdict,
    refused: u32,
    reported: u32,
    name: &mut [u8; TOPIC_COPY],
) -> rclc_e2e_companion_fault_t {
    use nros_rmw::companion::{FrameFault, Verdict};
    use rclc_e2e_companion_fault_kind_t::*;
    let n = topic.len().min(TOPIC_COPY - 1);
    name[..n].copy_from_slice(&topic.as_bytes()[..n]);
    name[n] = 0;
    let sat = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    let mut fault = rclc_e2e_companion_fault_t {
        topic: name.as_ptr() as *const c_char,
        kind: RCLC_E2E_COMPANION_JUDGED,
        declared: 0,
        received: 0,
        carried: 0,
        expected: 0,
        refused,
        data_id,
        repeated: false,
        late: false,
        publisher_changed: false,
        withheld: false,
        lost: 0,
        age_ms: 0,
        reported,
    };
    match verdict {
        Verdict::Refused(FrameFault::ShortHeader { received }) => {
            fault.kind = RCLC_E2E_COMPANION_SHORT_HEADER;
            fault.received = sat(received);
        }
        Verdict::Refused(FrameFault::LengthMismatch { declared, received }) => {
            fault.kind = RCLC_E2E_COMPANION_LENGTH_MISMATCH;
            fault.declared = declared;
            fault.received = sat(received);
        }
        Verdict::Refused(FrameFault::CrcMismatch) => {
            fault.kind = RCLC_E2E_COMPANION_CRC_MISMATCH;
        }
        Verdict::Refused(FrameFault::WrongDataId { carried, expected }) => {
            fault.kind = RCLC_E2E_COMPANION_WRONG_DATA_ID;
            fault.carried = carried;
            fault.expected = expected;
        }
        Verdict::Judged(j) => {
            fault.repeated = j.repeated;
            fault.late = j.late;
            fault.publisher_changed = j.publisher_changed;
            fault.withheld = j.withheld;
            fault.lost = u32::try_from(j.lost).unwrap_or(u32::MAX);
            fault.age_ms = j.age_ms.unwrap_or(RCLC_E2E_COMPANION_AGE_UNKNOWN);
        }
    }
    fault
}

#[cfg(feature = "safety-e2e")]
fn bridge(f: &nros_rmw::companion::CompanionFault<'_>) {
    let cb = CALLBACK.load(Ordering::Acquire);
    if cb.is_null() {
        return;
    }
    // SAFETY: only `rclc_e2e_companion_set_fault_callback` stores here, and
    // only a non-NULL callback of this type.
    let cb: unsafe extern "C" fn(*const rclc_e2e_companion_fault_t, *mut c_void) =
        unsafe { core::mem::transmute(cb) };
    let mut name = [0u8; TOPIC_COPY];
    let fault = c_fault(
        f.topic, f.data_id, f.verdict, f.refused, f.reported, &mut name,
    );
    // SAFETY: `fault` and its topic live until the call returns; `context` is
    // what the caller registered.
    unsafe { cb(&fault, CONTEXT.load(Ordering::Acquire)) };
}

/// Set the function told about every companion frame that is not valid
/// (with `context` passed back), or clear it with NULL: each refused frame,
/// and each frame whose message has a verdict that is not valid
/// (`RCLC_E2E_COMPANION_JUDGED`), once. It runs inside the subscription's
/// take, on the executor's thread, so frames are reported in arrival order
/// between the messages delivered around them. Every report is also logged
/// (the first, then every 64th) whether or not a callback is set.
///
/// Returns `RCL_RET_UNSUPPORTED` without the `safety-e2e` capability, and
/// `RCLC_RET_REJECTED` (logged, naming why) in an image whose contract
/// declares a path released by E2E verdicts (`trigger: { event: {
/// e2e_verdict } }`): its generated sink owns the one hook, and that path
/// receives every verdict for its topics
/// (`rclc_node_add_e2e_verdict_callback`).
///
/// # Safety
/// `callback`, when non-NULL, must be safe to call with any `context` it was
/// registered with, from the executor's thread, until it is replaced.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_e2e_companion_set_fault_callback(
    callback: rclc_e2e_companion_fault_callback_t,
    context: *mut c_void,
) -> rcl_ret_t {
    #[cfg(feature = "safety-e2e")]
    {
        // GitHub #7776 -- the image's verdict sink owns the hook.
        if nros_rmw::companion::fault_hook_claimed() {
            nros_log::log_error!(
                nros_log::get_logger("nros_c"),
                "rclc_e2e_companion_set_fault_callback refused: {}",
                nros_rmw::companion::FaultHookClaimed
            );
            return RCLC_RET_REJECTED;
        }
        CONTEXT.store(context, Ordering::Release);
        match callback {
            Some(cb) => {
                CALLBACK.store(cb as *mut (), Ordering::Release);
                // Not claimed (checked above), so this cannot be refused.
                let _ = nros_rmw::companion::set_fault_hook(Some(bridge));
            }
            None => {
                let _ = nros_rmw::companion::set_fault_hook(None);
                CALLBACK.store(core::ptr::null_mut(), Ordering::Release);
            }
        }
        RCL_RET_OK
    }
    #[cfg(not(feature = "safety-e2e"))]
    {
        let _ = (callback, context, TOPIC_COPY, &CALLBACK, &CONTEXT);
        RCL_RET_UNSUPPORTED
    }
}

/// One path released by E2E verdicts, as a generated C or C++ entry states
/// it: the path's node and name, the topics whose verdicts release it and
/// its queue depth, from the contract's
/// `trigger: { event: { e2e_verdict: { topics, depth } } }`.
// GitHub #7776.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct rclc_e2e_verdict_path_t {
    /// The path's node, fully qualified (`"/safety/fault_reporter"`), NUL
    /// terminated.
    pub node_fqn: *const c_char,
    /// The path's name on the node (`"report"`): the name its callback is
    /// registered under (`rclc_node_add_e2e_verdict_callback`).
    pub path: *const c_char,
    /// `topic_count` fully resolved topic names, each NUL terminated.
    pub topics: *const *const c_char,
    /// How many topics, at least 1.
    pub topic_count: u32,
    /// The queue depth, at least 1.
    pub depth: u32,
}

/// Bytes of `rclc_e2e_verdict_set_table` storage the table itself takes.
pub const RCLC_E2E_VERDICT_TABLE_BYTES: usize = 64;
/// Bytes of storage each path takes, beside its slots and topics.
pub const RCLC_E2E_VERDICT_PATH_BYTES: usize = 256;
/// Bytes of storage each verdict slot takes: a path takes `depth` of them.
pub const RCLC_E2E_VERDICT_SLOT_BYTES: usize = 256;
/// Bytes of storage each listed topic takes.
pub const RCLC_E2E_VERDICT_TOPIC_BYTES: usize = 16;

#[cfg(feature = "safety-e2e")]
mod verdict_layout {
    use core::mem::{align_of, size_of};
    use nros_node::e2e_verdict::{SliceVerdictQueue, VerdictPath, VerdictSlot, VerdictTable};
    const PATH: usize = size_of::<VerdictPath>().next_multiple_of(8)
        + size_of::<SliceVerdictQueue>().next_multiple_of(8);
    // Every bound below is what the carve in `rclc_e2e_verdict_set_table`
    // takes, each chunk rounded up to 8 bytes.
    const _: () = {
        assert!(
            size_of::<VerdictTable>().next_multiple_of(8) <= super::RCLC_E2E_VERDICT_TABLE_BYTES
        );
        assert!(PATH <= super::RCLC_E2E_VERDICT_PATH_BYTES);
        assert!(super::RCLC_E2E_VERDICT_SLOT_BYTES.is_multiple_of(8));
        assert!(super::RCLC_E2E_VERDICT_TOPIC_BYTES.is_multiple_of(8));
        assert!(size_of::<VerdictSlot>() <= super::RCLC_E2E_VERDICT_SLOT_BYTES);
        assert!(size_of::<&str>() <= super::RCLC_E2E_VERDICT_TOPIC_BYTES);
        assert!(align_of::<VerdictSlot>() <= 8);
        assert!(align_of::<VerdictPath>() <= 8);
        assert!(align_of::<SliceVerdictQueue>() <= 8);
    };
}

/// Install the image's paths released by E2E verdicts: `count` rows of
/// `paths`, each with a queue carved from `storage` (`storage_bytes` bytes,
/// 8-byte aligned, at least `RCLC_E2E_VERDICT_TABLE_BYTES` plus, per path,
/// `RCLC_E2E_VERDICT_PATH_BYTES + depth * RCLC_E2E_VERDICT_SLOT_BYTES +
/// topic_count * RCLC_E2E_VERDICT_TOPIC_BYTES`). It claims the image's one
/// fault hook for the sink that queues each verdict for its paths, so
/// `rclc_e2e_companion_set_fault_callback` is refused from then on. What a
/// generated entry calls, before any subscription is created.
///
/// Returns `RCL_RET_INVALID_ARGUMENT` for a NULL array with rows, a row whose
/// strings are NULL or not UTF-8, a topic that is not absolute, a depth or a
/// topic count of 0, or storage too small; `RCLC_RET_REJECTED` when a table
/// is installed already (the claim is for good); `RCL_RET_UNSUPPORTED`
/// without the `safety-e2e` capability.
///
/// # Safety
/// `paths` must point to `count` rows whose strings and topic arrays, and
/// `storage`, stay valid and untouched for the rest of the process.
// GitHub #7776.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_e2e_verdict_set_table(
    paths: *const rclc_e2e_verdict_path_t,
    count: usize,
    storage: *mut u64,
    storage_bytes: usize,
) -> rcl_ret_t {
    #[cfg(feature = "safety-e2e")]
    {
        use core::{cell::UnsafeCell, mem::MaybeUninit};
        use nros_node::e2e_verdict::{SliceVerdictQueue, VerdictPath, VerdictSlot, VerdictTable};

        // SAFETY (all `from_ptr`/`from_raw_parts` below): the caller states
        // every pointer is valid for the life of the process.
        unsafe fn text(p: *const c_char) -> Option<&'static str> {
            if p.is_null() {
                return None;
            }
            unsafe { CStr::from_ptr(p) }.to_str().ok()
        }
        if count == 0 {
            return RCL_RET_OK;
        }
        if paths.is_null() || storage.is_null() {
            return RCL_RET_INVALID_ARGUMENT;
        }
        if nros_rmw::companion::fault_hook_claimed() {
            return RCLC_RET_REJECTED;
        }
        let rows = unsafe { core::slice::from_raw_parts(paths, count) };
        let mut need = RCLC_E2E_VERDICT_TABLE_BYTES;
        for r in rows {
            let (Some(_), Some(_)) = (unsafe { text(r.node_fqn) }, unsafe { text(r.path) }) else {
                return RCL_RET_INVALID_ARGUMENT;
            };
            if r.depth == 0 || r.topic_count == 0 || r.topics.is_null() {
                return RCL_RET_INVALID_ARGUMENT;
            }
            let topics = unsafe { core::slice::from_raw_parts(r.topics, r.topic_count as usize) };
            if topics
                .iter()
                .any(|t| !unsafe { text(*t) }.is_some_and(|t| t.starts_with('/')))
            {
                return RCL_RET_INVALID_ARGUMENT;
            }
            need += RCLC_E2E_VERDICT_PATH_BYTES
                + r.depth as usize * RCLC_E2E_VERDICT_SLOT_BYTES
                + r.topic_count as usize * RCLC_E2E_VERDICT_TOPIC_BYTES;
        }
        if storage_bytes < need {
            return RCL_RET_INVALID_ARGUMENT;
        }
        // Carve, in order: the table, the paths' array, then per path its
        // queue, slots and topic names, each at its real size rounded up to
        // 8 bytes; the budget above, from the constants, bounds the sum
        // (`verdict_layout`).
        use core::mem::size_of;
        let base = storage as *mut u8;
        let mut at = 0usize;
        let mut carve = |bytes: usize| {
            // SAFETY: the chunks sum to at most `need` <= `storage_bytes`.
            let p = unsafe { base.add(at) };
            at += bytes.next_multiple_of(8);
            p
        };
        let table = carve(size_of::<VerdictTable>()) as *mut VerdictTable;
        let paths_arr = carve(count * size_of::<VerdictPath>()) as *mut VerdictPath;
        for (i, r) in rows.iter().enumerate() {
            let depth = r.depth as usize;
            let n_topics = r.topic_count as usize;
            let queue = carve(size_of::<SliceVerdictQueue>()) as *mut SliceVerdictQueue;
            let slots = carve(depth * size_of::<VerdictSlot>()) as *mut VerdictSlot;
            let names = carve(n_topics * size_of::<&str>()) as *mut &'static str;
            // SAFETY: each chunk is this path's alone, 8-byte aligned and large
            // enough; written once here, then only read (the slots through the
            // queue's lock).
            unsafe {
                for d in 0..depth {
                    slots.add(d).write(UnsafeCell::new(MaybeUninit::uninit()));
                }
                let topics = core::slice::from_raw_parts(r.topics, n_topics);
                for (k, t) in topics.iter().enumerate() {
                    names.add(k).write(text(*t).unwrap_or(""));
                }
                let Some(q) = SliceVerdictQueue::new(core::slice::from_raw_parts(slots, depth))
                else {
                    return RCL_RET_INVALID_ARGUMENT;
                };
                queue.write(q);
                paths_arr.add(i).write(VerdictPath {
                    node_fqn: text(r.node_fqn).unwrap_or(""),
                    path: text(r.path).unwrap_or(""),
                    topics: core::slice::from_raw_parts(names, n_topics),
                    queue: &*queue,
                });
            }
        }
        unsafe {
            table.write(VerdictTable {
                paths: core::slice::from_raw_parts(paths_arr, count),
            });
            nros_node::e2e_verdict::install_e2e_verdict_table(&*table);
        }
        RCL_RET_OK
    }
    #[cfg(not(feature = "safety-e2e"))]
    {
        let _ = (paths, count, storage, storage_bytes);
        RCL_RET_UNSUPPORTED
    }
}

/// Run `callback` (with `context`) for every E2E verdict that releases
/// `node`'s path `path`: a path the image's contract declares with
/// `trigger: { event: { e2e_verdict: { topics, depth } } }`, whose queue the
/// generated entry installed. The executor calls it, never the thread that
/// took the frame, once per verdict in arrival order; a verdict that came
/// before this call is delivered at the next spin.
///
/// # Returns
/// * `RCL_RET_OK` -- registered.
/// * `RCL_RET_INVALID_ARGUMENT` -- `node`, `path` or `callback` is NULL, or
///   `path` is not UTF-8.
/// * `RCL_RET_NOT_INIT` -- `node` is not bound to a live executor.
/// * `RCLC_RET_REJECTED` -- the image installs no such path for this node, or
///   it already has a callback (logged, naming the path).
/// * `RCL_RET_UNSUPPORTED` -- without the `safety-e2e` capability.
///
/// # Safety
/// `node` must point to a valid `rcl_node_t`; `path` to a NUL-terminated
/// string; `callback` must be safe to call with `context` from the
/// executor's thread for the executor's lifetime.
// GitHub #7776.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_node_add_e2e_verdict_callback(
    node: *mut crate::node::rcl_node_t,
    path: *const c_char,
    callback: rclc_e2e_verdict_callback_t,
    context: *mut c_void,
) -> rcl_ret_t {
    #[cfg(feature = "safety-e2e")]
    {
        let Some(cb) = callback else {
            return RCL_RET_INVALID_ARGUMENT;
        };
        if node.is_null() || path.is_null() {
            return RCL_RET_INVALID_ARGUMENT;
        }
        // SAFETY: non-NULL, and the caller states it is NUL terminated.
        let Ok(path) = (unsafe { CStr::from_ptr(path) }).to_str() else {
            return RCL_RET_INVALID_ARGUMENT;
        };
        // SAFETY: the caller states `node` is valid.
        let node_ref = unsafe { &*node };
        if !node_ref.is_executor_bound() {
            return crate::error::RCL_RET_NOT_INIT;
        }
        // SAFETY: a bound node's executor pointer is its live executor.
        let executor =
            unsafe { &mut *(node_ref.executor as *mut crate::executor::rclc_executor_t) };
        if executor.state != crate::executor::rclc_executor_state_t::RCLC_EXECUTOR_STATE_INITIALIZED
        {
            return crate::error::RCL_RET_NOT_INIT;
        }
        let node_id = nros_node::executor::NodeId::from_raw(node_ref.node_id);
        // SAFETY: the executor is initialised.
        let mut rust_exec = unsafe { crate::executor::get_executor(executor) };
        let context = context as usize;
        let deliver = move |ev: &nros_node::e2e_verdict::VerdictEvent| {
            let mut name = [0u8; TOPIC_COPY];
            let verdict = rclc_e2e_verdict_t {
                fault: c_fault(
                    ev.topic(),
                    ev.data_id,
                    ev.verdict,
                    ev.refused,
                    ev.reported,
                    &mut name,
                ),
                dropped: ev.dropped,
            };
            // SAFETY: `verdict` and its topic live until the call returns;
            // the caller states `cb` is safe to call with its context.
            unsafe { cb(&verdict, context as *mut c_void) };
        };
        match rust_exec.arm_e2e_verdict_path(node_id, path, deliver) {
            Ok(Some(_)) => RCL_RET_OK,
            Ok(None) => {
                nros_log::log_error!(
                    nros_log::get_logger("nros_c"),
                    "rclc_node_add_e2e_verdict_callback refused: the image installs no path \
                     '{}' released by E2E verdicts on this node (its contract declares none, \
                     or the entry did not install the table)",
                    path
                );
                RCLC_RET_REJECTED
            }
            Err(_) => {
                nros_log::log_error!(
                    nros_log::get_logger("nros_c"),
                    "rclc_node_add_e2e_verdict_callback refused: path '{}' already has a \
                     callback, or the executor's handle table is full",
                    path
                );
                RCLC_RET_REJECTED
            }
        }
    }
    #[cfg(not(feature = "safety-e2e"))]
    {
        let _ = (node, path, callback, context);
        RCL_RET_UNSUPPORTED
    }
}

/// Mark this image's time base valid or invalid, for every E2E age check.
///
/// A clock that reads a plausible date can still be wrong: not yet
/// synchronised, or just stepped. While the time base is invalid, every
/// message age is unknown, so a subscription with a latency bound reads each
/// message as late: reported, never passed. That covers companion frames and
/// nano-ros's own frames. Call it again with `true` once the time base is
/// trusted. Valid by default.
///
/// Returns `RCL_RET_UNSUPPORTED` without the `safety-e2e` capability.
// GitHub #7720.
#[unsafe(no_mangle)]
pub extern "C" fn rclc_e2e_set_time_base_valid(valid: bool) -> rcl_ret_t {
    #[cfg(feature = "safety-e2e")]
    {
        nros_rmw::set_time_base_valid(valid);
        RCL_RET_OK
    }
    #[cfg(not(feature = "safety-e2e"))]
    {
        let _ = valid;
        RCL_RET_UNSUPPORTED
    }
}

#[cfg(all(test, feature = "safety-e2e"))]
mod tests {
    extern crate std;
    use super::*;
    use nros_rmw::companion::{CompanionFault, FrameFault, Judged, Verdict, report_fault};
    use std::{
        string::{String, ToString},
        vec,
        vec::Vec,
    };

    // GitHub #7720.
    #[test]
    fn the_time_base_setter_reaches_the_age_check() {
        assert_eq!(rclc_e2e_set_time_base_valid(false), RCL_RET_OK);
        assert!(!nros_rmw::time_base_valid());
        let now = nros_rmw::FRESHNESS_STAMP_FLOOR_NS + 86_400_000_000_000;
        assert_eq!(nros_rmw::frame_age_ms(now - 5_000_000, now), None);
        assert_eq!(rclc_e2e_set_time_base_valid(true), RCL_RET_OK);
        assert_eq!(nros_rmw::frame_age_ms(now - 5_000_000, now), Some(5));
    }

    #[test]
    fn the_table_is_checked_installed_and_cleared() {
        // Kept for the rest of the test process, as the C contract asks.
        let rows: &'static [rclc_e2e_companion_topic_t] =
            std::boxed::Box::leak(std::boxed::Box::new([rclc_e2e_companion_topic_t {
                topic: c"/c_companion/trajectory".as_ptr(),
                data_id: 0x0101,
                plain: RCLC_E2E_COMPANION_PLAIN_DENY,
                sampled: 1,
            }]));
        let relative: &'static [rclc_e2e_companion_topic_t] =
            std::boxed::Box::leak(std::boxed::Box::new([rclc_e2e_companion_topic_t {
                topic: c"relative".as_ptr(),
                data_id: 1,
                plain: RCLC_E2E_COMPANION_PLAIN_WARN,
                sampled: 0,
            }]));
        // GitHub #7556 follow-up -- a plain level no constant names.
        let unknown_level: &'static [rclc_e2e_companion_topic_t] =
            std::boxed::Box::leak(std::boxed::Box::new([rclc_e2e_companion_topic_t {
                topic: c"/c_companion/trajectory".as_ptr(),
                data_id: 1,
                plain: RCLC_E2E_COMPANION_PLAIN_DENY_WITHOUT_SINK + 1,
                sampled: 0,
            }]));
        // GitHub #8334 -- a sampled value that is neither 0 nor 1.
        let unknown_sampled: &'static [rclc_e2e_companion_topic_t] =
            std::boxed::Box::leak(std::boxed::Box::new([rclc_e2e_companion_topic_t {
                topic: c"/c_companion/trajectory".as_ptr(),
                data_id: 1,
                plain: RCLC_E2E_COMPANION_PLAIN_WARN,
                sampled: 2,
            }]));
        unsafe {
            assert_eq!(
                rclc_e2e_companion_set_table(core::ptr::null(), 1),
                RCL_RET_INVALID_ARGUMENT
            );
            assert_eq!(
                rclc_e2e_companion_set_table(relative.as_ptr(), 1),
                RCL_RET_INVALID_ARGUMENT,
                "a relative topic matches nothing, so it is refused"
            );
            assert_eq!(
                rclc_e2e_companion_set_table(unknown_level.as_ptr(), 1),
                RCL_RET_INVALID_ARGUMENT,
                "a plain level outside the three is refused"
            );
            assert_eq!(
                rclc_e2e_companion_set_table(unknown_sampled.as_ptr(), 1),
                RCL_RET_INVALID_ARGUMENT,
                "a sampled value other than 0 or 1 is refused"
            );
            assert_eq!(rclc_e2e_companion_set_table(rows.as_ptr(), 1), RCL_RET_OK);
        }
        assert_eq!(
            nros_node::companion::companion_row("/c_companion/trajectory"),
            Some(nros_node::companion::CompanionRow {
                data_id: 0x0101,
                plain: nros_node::companion::PlainSubscription::Deny,
                sampled: true,
            }),
            "the row's plain level and sampled flag reach the executor"
        );
        assert_eq!(
            nros_node::companion::companion_data_id("/c_companion/other"),
            None
        );
        assert_eq!(
            unsafe { rclc_e2e_companion_set_table(core::ptr::null(), 0) },
            RCL_RET_OK
        );
        assert_eq!(
            nros_node::companion::companion_data_id("/c_companion/trajectory"),
            None,
            "count 0 clears the table"
        );
    }

    /// (topic, kind, carried, expected, refused, context, data_id,
    /// (repeated, late, withheld), lost, age_ms, reported) per call.
    type Seen = (
        String,
        u32,
        u16,
        u16,
        u32,
        usize,
        u16,
        (bool, bool, bool),
        u32,
        u32,
        u32,
    );
    static SEEN: std::sync::Mutex<Vec<Seen>> = std::sync::Mutex::new(Vec::new());

    unsafe extern "C" fn record(fault: *const rclc_e2e_companion_fault_t, context: *mut c_void) {
        let f = unsafe { &*fault };
        let topic = unsafe { CStr::from_ptr(f.topic) }
            .to_str()
            .unwrap()
            .to_string();
        SEEN.lock().unwrap().push((
            topic,
            f.kind as u32,
            f.carried,
            f.expected,
            f.refused,
            context as usize,
            f.data_id,
            (f.repeated, f.late, f.withheld),
            f.lost,
            f.age_ms,
            f.reported,
        ));
    }

    #[test]
    fn every_report_reaches_the_c_callback_with_its_verdict_and_context() {
        let ctx = 0x5eed_usize as *mut c_void;
        assert_eq!(
            unsafe { rclc_e2e_companion_set_fault_callback(Some(record), ctx) },
            RCL_RET_OK
        );
        report_fault(&CompanionFault {
            topic: "/c_companion/gear_cmd",
            data_id: 0x0107,
            verdict: Verdict::Refused(FrameFault::WrongDataId {
                carried: 0xFEFE,
                expected: 0x0107,
            }),
            refused: 3,
            reported: 3,
        });
        // GitHub #7719 -- a judged frame: late of unknown age, withheld.
        report_fault(&CompanionFault {
            topic: "/c_companion/gear_cmd",
            data_id: 0x0107,
            verdict: Verdict::Judged(Judged {
                lost: 2,
                repeated: false,
                late: true,
                age_ms: None,
                publisher_changed: false,
                withheld: true,
            }),
            refused: 3,
            reported: 4,
        });
        assert_eq!(
            unsafe { rclc_e2e_companion_set_fault_callback(None, core::ptr::null_mut()) },
            RCL_RET_OK
        );
        report_fault(&CompanionFault {
            topic: "/c_companion/gear_cmd",
            data_id: 0x0107,
            verdict: Verdict::Refused(FrameFault::CrcMismatch),
            refused: 4,
            reported: 5,
        });
        assert_eq!(
            *SEEN.lock().unwrap(),
            vec![
                (
                    "/c_companion/gear_cmd".to_string(),
                    rclc_e2e_companion_fault_kind_t::RCLC_E2E_COMPANION_WRONG_DATA_ID as u32,
                    0xFEFE,
                    0x0107,
                    3,
                    0x5eed,
                    0x0107,
                    (false, false, false),
                    0,
                    0,
                    3,
                ),
                (
                    "/c_companion/gear_cmd".to_string(),
                    rclc_e2e_companion_fault_kind_t::RCLC_E2E_COMPANION_JUDGED as u32,
                    0,
                    0,
                    3,
                    0x5eed,
                    0x0107,
                    (false, true, true),
                    2,
                    RCLC_E2E_COMPANION_AGE_UNKNOWN,
                    4,
                ),
            ],
            "one call per report, with the reason, the Data IDs, the verdict, the counts and \
             the context; none once cleared"
        );
    }
}

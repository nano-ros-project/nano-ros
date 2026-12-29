// GitHub #7888.
//! The publish staging slots on the C/C++ level road: the
//! scheduler installs the overflow slot and the executor lock that guards
//! it when it opens more than one level, and each level records its own
//! thread when it is opened (or adopted) on it.

extern crate std;

use std::{boxed::Box, vec};

use core::ffi::c_void;

use crate::{
    nros_cpp_level_open, nros_cpp_scheduler_backing_size, nros_cpp_scheduler_open,
    tests_in_callback_refusal::{locked_executor, locked_executor_on},
    tests_wait_lock::{VTABLE_BASE, thread_id},
};
use nros_node::executor::tx_slots::POOL;

#[test]
fn a_cpp_level_records_its_own_thread_and_the_scheduler_installs_the_overflow_slot() {
    let image = locked_executor(c"cpp_tx_slots");
    let handle = image.handle;

    let bytes = nros_cpp_scheduler_backing_size(2);
    let words: &'static mut [u64] = Box::leak(vec![0u64; bytes.div_ceil(8)].into_boxed_slice());
    // SAFETY: a live executor handle and a backing of the size asked for.
    let sched = unsafe { nros_cpp_scheduler_open(0, 2, handle, words.as_mut_ptr().cast(), bytes) };
    assert!(
        !sched.is_null(),
        "the scheduler opens over a locked executor"
    );
    assert!(
        POOL.overflow_ready(),
        "a two-level scheduler reserves the overflow slot under its lock"
    );

    // Level 0 on this thread, level 1 on its own.
    // SAFETY: the scheduler handle above.
    let rc = unsafe { nros_cpp_level_open(sched, 0, core::ptr::null(), 0) };
    assert!(
        rc == crate::NROS_CPP_RET_OK || rc == crate::NROS_CPP_RET_BAD_SEQUENCE,
        "level 0 open: {rc}"
    );
    // SAFETY: the test's own thread-id function.
    let here = unsafe { thread_id() };

    let sched_addr = sched as usize;
    let there = std::thread::spawn(move || {
        let sched = sched_addr as *mut c_void;
        // SAFETY: as above; the level is opened on the thread it runs on.
        let rc = unsafe { nros_cpp_level_open(sched, 1, core::ptr::null(), 0) };
        assert!(
            rc == crate::NROS_CPP_RET_OK || rc == crate::NROS_CPP_RET_BAD_SEQUENCE,
            "level 1 open: {rc}"
        );
        // SAFETY: as above.
        unsafe { thread_id() }
    })
    .join()
    .expect("level 1's thread");

    assert_ne!(here, there);
    assert_eq!(POOL.level_of(here), Some(0), "level 0's thread is recorded");
    assert_eq!(
        POOL.level_of(there),
        Some(1),
        "level 1's thread is recorded"
    );
}

// ------------------------------------------------- the typed publish's slot

use core::{
    mem::MaybeUninit,
    sync::atomic::{AtomicUsize, Ordering},
};

use crate::{
    nros_cpp_node_create_ex, nros_cpp_node_options_t, nros_cpp_node_t, nros_cpp_qos_t,
    publisher::{
        CppPublisher, nros_cpp_publish_staged, nros_cpp_publisher_create_with_options,
        nros_cpp_publisher_options_t,
    },
};

/// The capacity the last `serialize` call was given.
static LAST_CAP: AtomicUsize = AtomicUsize::new(0);
/// Publishes the stub backend received.
static PUBLISHED: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" fn ok_node(
    _: *mut nros_rmw_cffi::rmw_session_t,
    _: *const core::ffi::c_char,
    _: *const core::ffi::c_char,
    _: *mut nros_rmw_cffi::NrosRmwNode,
) -> nros_rmw_cffi::NrosRmwRet {
    nros_rmw_cffi::NROS_RMW_RET_OK
}
unsafe extern "C" fn ok_publisher(
    _: *const nros_rmw_cffi::NrosRmwNode,
    _: *const nros_rmw_cffi::generated::rmw_message_type_support_t,
    _: *const core::ffi::c_char,
    _: u32,
    _: *const nros_rmw_cffi::NrosRmwQos,
    _: *const nros_rmw_cffi::rmw_publisher_options_t,
    out: *mut nros_rmw_cffi::NrosRmwPublisher,
) -> nros_rmw_cffi::NrosRmwRet {
    // A backend that made a publisher says so with non-null state.
    // SAFETY: the runtime's out-parameter.
    unsafe { (*out).backend_data = core::ptr::dangling_mut::<c_void>() };
    nros_rmw_cffi::NROS_RMW_RET_OK
}
unsafe extern "C" fn counting_publish(
    _: *const nros_rmw_cffi::NrosRmwPublisher,
    _: nros_rmw_cffi::generated::rmw_byte_span_t,
) -> nros_rmw_cffi::NrosRmwRet {
    PUBLISHED.fetch_add(1, Ordering::Relaxed);
    nros_rmw_cffi::NROS_RMW_RET_OK
}

/// The wait-lock stub, plus nodes and publishers that open and a publish that
/// counts.
static TX_VTABLE: nros_rmw_cffi::NrosRmwVtable = nros_rmw_cffi::NrosRmwVtable {
    create_node: Some(ok_node),
    create_publisher: Some(ok_publisher),
    publish: Some(counting_publish),
    ..VTABLE_BASE
};

/// A codec for a message of `*msg` bytes: fails when the buffer is shorter.
unsafe extern "C" fn serialize_n(
    msg: *const c_void,
    buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
) -> i32 {
    // SAFETY: the tests pass a `usize`.
    let want = unsafe { *msg.cast::<usize>() };
    LAST_CAP.store(cap, Ordering::Relaxed);
    if cap < want {
        return -1;
    }
    // SAFETY: `buf` is `cap >= want` writable bytes; `out_len` is live.
    unsafe {
        core::ptr::write_bytes(buf, 0, want);
        *out_len = want;
    }
    0
}

fn qos() -> nros_cpp_qos_t {
    nros_cpp_qos_t {
        reliability: crate::nros_cpp_qos_reliability_t::NROS_CPP_QOS_RELIABLE,
        durability: crate::nros_cpp_qos_durability_t::NROS_CPP_QOS_VOLATILE,
        history: crate::nros_cpp_qos_history_t::NROS_CPP_QOS_KEEP_LAST,
        liveliness_kind: crate::nros_cpp_qos_liveliness_t::NROS_CPP_QOS_LIVELINESS_NONE,
        depth: 1,
        deadline_ms: 0,
        lifespan_ms: 0,
        liveliness_lease_ms: 0,
        avoid_ros_namespace_conventions: 0,
        tx_express: 0,
    }
}

/// A one-level image's publisher on the stub backend, with (`staged`) or
/// without a slot of `bound` bytes.
fn publisher(
    exec: *mut c_void,
    topic: &core::ffi::CStr,
    staged: bool,
    bound: usize,
) -> *mut c_void {
    let opts = nros_cpp_node_options_t::default();
    let node: &'static mut MaybeUninit<nros_cpp_node_t> =
        Box::leak(Box::new(MaybeUninit::uninit()));
    // SAFETY: a live executor handle and a node out-slot.
    let rc = unsafe { nros_cpp_node_create_ex(exec, c"slots".as_ptr(), &opts, node.as_mut_ptr()) };
    assert_eq!(rc, crate::NROS_CPP_RET_OK, "node");
    let storage: &'static mut MaybeUninit<CppPublisher> =
        Box::leak(Box::new(MaybeUninit::uninit()));
    let options = nros_cpp_publisher_options_t {
        staged: u8::from(staged),
        serialized_size_max: bound,
        ..Default::default()
    };
    // SAFETY: the node above and a `CppPublisher`-sized storage.
    let rc = unsafe {
        nros_cpp_publisher_create_with_options(
            node.as_ptr(),
            topic.as_ptr(),
            c"std_msgs::msg::dds_::Int32_".as_ptr(),
            c"".as_ptr(),
            qos(),
            &options,
            storage.as_mut_ptr().cast(),
        )
    };
    assert_eq!(rc, crate::NROS_CPP_RET_OK, "publisher");
    storage.as_mut_ptr().cast()
}

fn publish(storage: *mut c_void, len: usize, needed: usize) -> i32 {
    // SAFETY: a created publisher's storage; `serialize_n` reads a `usize`.
    unsafe {
        nros_cpp_publish_staged(
            storage,
            needed,
            0,
            Some(serialize_n),
            core::ptr::addr_of!(len).cast(),
        )
    }
}

/// A publish that was staged and handed to the stub backend.
const REACHED_BACKEND: i32 = crate::NROS_CPP_RET_OK;

#[test]
fn a_typed_cpp_publish_stages_in_its_slot_and_falls_back_to_the_heap_past_it() {
    let image = locked_executor_on(c"cpp_tx_typed", "cpp_tx_stub", &TX_VTABLE);
    let exec = image.handle;
    let staged = publisher(exec, c"/slot", true, 32);

    // Fits the 32 B slot: staged there, handed to the backend.
    let before = PUBLISHED.load(Ordering::Relaxed);
    assert_eq!(publish(staged, 16, 32), REACHED_BACKEND);
    assert_eq!(PUBLISHED.load(Ordering::Relaxed), before + 1);
    assert_eq!(
        LAST_CAP.load(Ordering::Relaxed),
        32,
        "serialised in the slot"
    );

    // Past the slot, on an image that allows the heap: serialised in a
    // buffer of what the generated code said it needs.
    assert_eq!(publish(staged, 200, 256), REACHED_BACKEND);
    assert_eq!(
        LAST_CAP.load(Ordering::Relaxed),
        256,
        "serialised on the heap"
    );

    // A failure a larger buffer would not mend is not retried there.
    assert_eq!(publish(staged, 200, 32), crate::NROS_CPP_RET_ERROR);
}

#[test]
fn a_safety_image_refuses_a_typed_cpp_publish_past_its_slot() {
    let image = locked_executor_on(c"cpp_tx_safety", "cpp_tx_stub", &TX_VTABLE);
    let exec = image.handle;
    let staged = publisher(exec, c"/slot", true, 32);
    POOL.deny_undeclared_after_start();
    assert_eq!(
        publish(staged, 16, 32),
        REACHED_BACKEND,
        "within the slot it publishes"
    );
    assert_eq!(
        publish(staged, 200, 256),
        crate::NROS_CPP_RET_FULL,
        "past the slot it is refused, never put on the heap"
    );
}

#[test]
fn a_cpp_publisher_without_a_slot_is_refused_a_typed_publish_on_a_one_level_image() {
    let image = locked_executor_on(c"cpp_tx_noslot", "cpp_tx_stub", &TX_VTABLE);
    let exec = image.handle;
    let plain = publisher(exec, c"/plain", false, 0);
    let before = PUBLISHED.load(Ordering::Relaxed);
    let rc = publish(plain, 16, 32);
    assert_ne!(
        rc,
        crate::NROS_CPP_RET_OK,
        "a publisher with no slot published"
    );
    assert_eq!(
        PUBLISHED.load(Ordering::Relaxed),
        before,
        "it reached the backend"
    );
}

//! A C or C++ entry's E2E verdict table: checked, carved from the entry's own
//! storage, and installed as the image's verdict sink, after which every
//! verdict for a listed topic reaches the path's queue and a hand-set fault
//! callback is refused.
// GitHub #7776. Its own binary: the sink claims the process's hook for good.

use core::ffi::{c_char, c_void};

use nros_c::{
    RCL_RET_INVALID_ARGUMENT, RCL_RET_OK, RCLC_E2E_VERDICT_PATH_BYTES, RCLC_E2E_VERDICT_SLOT_BYTES,
    RCLC_E2E_VERDICT_TABLE_BYTES, RCLC_E2E_VERDICT_TOPIC_BYTES, RCLC_RET_REJECTED,
    rclc_e2e_companion_fault_t, rclc_e2e_companion_set_fault_callback, rclc_e2e_verdict_path_t,
    rclc_e2e_verdict_set_table,
};
use nros_rmw::companion::{CompanionFault, FrameFault, Verdict, report_fault};

struct Topics([*const c_char; 2]);
// SAFETY: pointers to string literals.
unsafe impl Sync for Topics {}
static TOPICS: Topics = Topics([c"/control/command".as_ptr(), c"/control/state".as_ptr()]);

const DEPTH: u32 = 3;
const BYTES: usize = RCLC_E2E_VERDICT_TABLE_BYTES
    + RCLC_E2E_VERDICT_PATH_BYTES
    + DEPTH as usize * RCLC_E2E_VERDICT_SLOT_BYTES
    + 2 * RCLC_E2E_VERDICT_TOPIC_BYTES;

unsafe extern "C" fn hand(_: *const rclc_e2e_companion_fault_t, _: *mut c_void) {}

fn row(depth: u32, topic_count: u32) -> rclc_e2e_verdict_path_t {
    rclc_e2e_verdict_path_t {
        node_fqn: c"/safety/fault_reporter".as_ptr(),
        path: c"report".as_ptr(),
        topics: TOPICS.0.as_ptr(),
        topic_count,
        depth,
    }
}

#[test]
fn a_verdict_table_is_checked_carved_and_owns_the_hook() {
    let storage: &'static mut [u64] = Box::leak(vec![0u64; BYTES / 8].into_boxed_slice());
    let p = storage.as_mut_ptr();
    let rows: &'static [rclc_e2e_verdict_path_t] = Box::leak(Box::new([row(DEPTH, 2)]));
    unsafe {
        let bad = [row(0, 2)];
        assert_eq!(
            rclc_e2e_verdict_set_table(bad.as_ptr(), 1, p, BYTES),
            RCL_RET_INVALID_ARGUMENT,
            "a depth of 0"
        );
        let bad = [row(DEPTH, 0)];
        assert_eq!(
            rclc_e2e_verdict_set_table(bad.as_ptr(), 1, p, BYTES),
            RCL_RET_INVALID_ARGUMENT,
            "no topic"
        );
        assert_eq!(
            rclc_e2e_verdict_set_table(rows.as_ptr(), 1, p, BYTES - 8),
            RCL_RET_INVALID_ARGUMENT,
            "storage one word short of the stated budget"
        );
        assert_eq!(
            rclc_e2e_companion_set_fault_callback(Some(hand), core::ptr::null_mut()),
            RCL_RET_OK,
            "before the table, a hand-set callback is accepted"
        );
        assert_eq!(
            rclc_e2e_verdict_set_table(rows.as_ptr(), 1, p, BYTES),
            RCL_RET_OK
        );
        assert_eq!(
            rclc_e2e_verdict_set_table(rows.as_ptr(), 1, p, BYTES),
            RCLC_RET_REJECTED,
            "installed once"
        );
        assert_eq!(
            rclc_e2e_companion_set_fault_callback(Some(hand), core::ptr::null_mut()),
            RCLC_RET_REJECTED,
            "the sink owns the hook now"
        );
    }
    let path = nros_node::e2e_verdict::verdict_path("/safety/fault_reporter", "report")
        .expect("the row is installed");
    assert_eq!(path.topics, ["/control/command", "/control/state"]);
    assert_eq!(path.queue.depth(), DEPTH as usize);
    for reported in 1..=5 {
        report_fault(&CompanionFault {
            topic: "/control/state",
            data_id: 0x0102,
            verdict: Verdict::Refused(FrameFault::CrcMismatch),
            refused: reported,
            reported,
        });
    }
    let first = path.queue.take().expect("queued");
    assert_eq!(
        (first.topic(), first.reported, first.dropped),
        ("/control/state", 1, 2),
        "the first of the burst, carrying the two past the depth"
    );
}

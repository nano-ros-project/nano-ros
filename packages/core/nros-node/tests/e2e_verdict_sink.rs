//! An image with a path released by E2E verdicts owns the process's fault
//! hook: installing its table claims the hook for the sink, every verdict for
//! a listed topic then reaches the path's queue, and a hand-installed hook is
//! refused from then on with a diagnostic naming why.
// GitHub #7776.

// The host POSIX port, for the `nros_platform_wake_*` symbols the executor
// reaches through bare `extern "C"` declarations: under workspace feature
// unification `has_rmw` is on, so the library links those references, and
// rustc drops the dev-dependency unless the test names it (as `src/lib.rs`
// does for the unit tests).
extern crate nros_platform_cffi as _;

use nros_node::e2e_verdict::{
    VerdictPath, VerdictQueue, VerdictQueueDyn, VerdictTable, install_e2e_verdict_table,
    verdict_path,
};
use nros_rmw::companion::{
    CompanionFault, FaultHookClaimed, FrameFault, Verdict, fault_hook_claimed,
    fault_hook_installed, report_fault, set_fault_hook,
};

static REPORT: VerdictQueue<2> = VerdictQueue::new();
static TABLE: VerdictTable = VerdictTable {
    paths: &[VerdictPath {
        node_fqn: "/safety/fault_reporter",
        path: "report",
        topics: &["/control/command"],
        queue: &REPORT,
    }],
};

fn hand_hook(_: &CompanionFault<'_>) {}

#[test]
fn the_verdict_sink_owns_the_fault_hook() {
    // Before the table: a hand-installed hook is accepted.
    assert_eq!(set_fault_hook(Some(hand_hook)), Ok(()));
    assert_eq!(set_fault_hook(None), Ok(()));
    assert!(!fault_hook_claimed());

    install_e2e_verdict_table(&TABLE);
    assert!(fault_hook_claimed());
    assert!(
        fault_hook_installed(),
        "a plain subscription on a required topic sees the sink"
    );
    assert!(verdict_path("/safety/fault_reporter", "report").is_some());
    assert!(verdict_path("/safety/fault_reporter", "other").is_none());

    // Every report on a listed topic reaches the path's queue.
    report_fault(&CompanionFault {
        topic: "/control/command",
        data_id: 0x0107,
        verdict: Verdict::Refused(FrameFault::CrcMismatch),
        refused: 1,
        reported: 1,
    });
    report_fault(&CompanionFault {
        topic: "/unlisted",
        data_id: 0x0108,
        verdict: Verdict::Refused(FrameFault::CrcMismatch),
        refused: 1,
        reported: 1,
    });
    let ev = REPORT.take().expect("the listed topic's verdict");
    assert_eq!((ev.topic(), ev.data_id), ("/control/command", 0x0107));
    assert_eq!(REPORT.take(), None, "the unlisted topic's is not queued");

    // From now on a hand-installed hook, or clearing the sink, is refused.
    let refused = set_fault_hook(Some(hand_hook));
    assert_eq!(refused, Err(FaultHookClaimed));
    assert!(
        refused.unwrap_err().to_string().contains("e2e_verdict"),
        "the diagnostic names the trigger that owns the hook"
    );
    assert_eq!(set_fault_hook(None), Err(FaultHookClaimed));
    assert!(fault_hook_installed(), "the sink stays installed");
}

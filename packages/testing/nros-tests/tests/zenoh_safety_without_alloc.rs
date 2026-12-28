//! The zenoh backend refuses to build `safety-e2e` without `alloc`, naming the
//! missing feature and how an image gets it.
//!
//! A companion-protected publisher keeps its companion publisher on the heap.
//! Built without `alloc`, the backend used to compile and then refuse such a
//! publisher at start (`publisher '/<topic>' was refused by the RMW backend:
//! Unsupported`), which is a contract the build could not honour reported
//! only at run time. The `zenoh_safety_without_alloc_refused` verdict row
//! `cargo check`s a crate linking the backend that way.
// GitHub #8009.

use nros_tests::{TestResult, fixtures::require_compile_verdict};

#[test]
fn safety_e2e_without_alloc_is_refused_at_build_time_naming_alloc() -> TestResult<()> {
    let v = require_compile_verdict("zenoh_safety_without_alloc_refused")?.outcome;
    assert!(
        !v.success(),
        "`safety-e2e` without `alloc` must not build:\nstderr:\n{}",
        v.stderr
    );
    for needle in [
        "`safety-e2e` on nros-rmw-zenoh needs its `alloc` feature",
        "heap = true",
    ] {
        assert!(
            v.stderr.contains(needle),
            "the refusal must say {needle:?}, stderr:\n{}",
            v.stderr
        );
    }
    Ok(())
}

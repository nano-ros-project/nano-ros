//! GitHub #7785 (RFC-0160 D1) -- what a ported C++ file must NOT be able to
//! compile against nano-ros's node-interface slices.
//!
//! `NodeServicesInterface` is REFUSE-LOUD: the type exists, so a signature that
//! takes the slice compiles, but a service is created through the node, never
//! built elsewhere and handed in, so `add_service` / `add_client` do not
//! compile, and the error names the call to use. The refusal is a
//! `cxx-syntax-verdict` row: the build stage compiles
//! `fixtures/cpp_compat_snippets/<id>.cpp` and records its verdict; this test
//! asserts it.

use nros_tests::TestResult;

/// `node.get_node_services_interface()->add_service(...)` fails, naming the
/// remedy.
#[test]
fn node_services_interface_add_service_is_refused() -> TestResult<()> {
    let id = "cpp_node_services_add_service_refused";
    let v = nros_tests::fixtures::require_compile_verdict(id)?;
    assert!(
        !v.outcome.success(),
        "{id} COMPILED -- NodeServicesInterface::add_service is reachable, which \
         RFC-0160 D1 refuses"
    );
    for needle in [
        "NodeServicesInterface::add_service is not supported",
        "create_service",
    ] {
        assert!(
            v.outcome.stderr.contains(needle),
            "{id} failed, but not on `{needle}` -- fix the snippet before believing \
             the refusal:\n{}",
            v.outcome.stderr
        );
    }
    Ok(())
}

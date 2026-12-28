//! An image whose message closure holds an unbounded type still sizes its
//! take buffer from the bounded types it uses (GitHub #8010).
//!
//! `open_closure_ws` subscribes `track_msgs/TrackList` (about 3.6 KB on the
//! wire). Its package depends on `std_msgs`, so the image's closure also
//! holds std_msgs' unbounded array types (`UInt8MultiArray` and its siblings) and `Header`. One unbounded
//! type used to refuse the take buffer for the whole image, leaving the crate
//! default of 1024 B, and the subscription's build-time check then refused
//! to compile. The image states no `executor.subscription_buffer_bytes`.
//!
//! It is a cross image, so `nros build` first takes its census in a host
//! build, which names no sizing descriptor. That build must compile the same
//! subscription too.

use std::path::PathBuf;

use nros_tests::{TestResult, fixtures};

const ROW: &str = "workspace-open-closure-take-buffer";
const WS: &str = "packages/testing/nros-tests/fixtures/open_closure_ws";

/// The image built with no knob, and its descriptor states a take buffer that
/// holds the bounded type, which is past the crate default.
#[test]
fn an_unbounded_linked_type_leaves_the_take_buffer_sized_to_the_bounded_one() -> TestResult<()> {
    fixtures::lane::require_workspace_in_lane(ROW)?;
    fixtures::build_workspace_rust_generated_entry(ROW, "freertos_posix_entry")?;

    let cli = nros_tests::nros_cli_bin_path().ok_or_else(|| {
        nros_tests::TestError::BuildFailed(
            "the in-tree `nros` CLI is not built (`just setup-cli`)".into(),
        )
    })?;
    let ws = nros_tests::project_root().join(WS);
    let out = std::process::Command::new(&cli)
        .args([
            "image",
            "show",
            "open_bringup:freertos_posix",
            "--workspace",
        ])
        .arg(&ws)
        .args(["--derived", "--json"])
        .output()
        .map_err(|e| nros_tests::TestError::BuildFailed(format!("spawn `nros image show`: {e}")))?;
    assert!(
        out.status.success(),
        "`nros image show` failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("`nros image show --json` is JSON");
    let path = PathBuf::from(
        doc["item"]["derived"]["descriptor"]
            .as_str()
            .unwrap_or_else(|| panic!("the image names no sizing descriptor: {doc}")),
    );
    let desc =
        nros_sizing_descriptor::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let bytes = desc.types.max_wire_bound_bytes();
    let stated = *bytes.stated().unwrap_or_else(|| {
        panic!(
            "{}: `[types] max_wire_bound_bytes` must be stated over the bounded types, got \
             {bytes:?}",
            path.display()
        )
    });
    // One 16 B colour, 896 fixed 4 B floats and a count: at least 3604 B,
    // the type's own size. Past the 1024 B default by construction, so a
    // stated 1024 would be the old refusal's value.
    assert!(
        stated >= 16 + 896 * 4 + 4,
        "{}: the take buffer must hold track_msgs/TrackList, got {stated} B",
        path.display()
    );
    Ok(())
}

//! GitHub #7618 -- a multi-image workspace beside a refused launch file.
//!
//! `fixtures/refused_launch_ws` has one bringup with three images: `clean_a`
//! and `clean_b`, each on its own clean launch file, and `refused`, whose
//! launch contract misspells a key, so the resolver refuses that model. This
//! shape broke twice past every gate (#7592): first the sync stopped at the
//! refusal, so no image built (#7597); then the configure recorded no stamp
//! while a model was refused, so a build stopped at the second clean image
//! (#7617). Both were caught only by a downstream nightly.
//!
//! The build stage builds the two clean images (`workspace-refused-launch-
//! clean-a`/`-b`), the whole workspace configured once beforehand. Here:
//! - both clean images resolve as current prebuilt binaries, and `clean_b`
//!   boots;
//! - a configure of `refused` re-resolves its launch file and is refused at
//!   its model door, naming the marker, with nothing built.

use std::{process::Command, time::Duration};

use nros_tests::{
    fixtures::{self, RequireFixture},
    output,
    process::ManagedProcess,
    project_root,
};

const WS: &str = "packages/testing/nros-tests/fixtures/refused_launch_ws";

fn binary(image: &str) -> std::path::PathBuf {
    let row = format!("workspace-refused-launch-{}", image.replace('_', "-"));
    fixtures::build_workspace_rust_generated_entry(&row, &format!("{image}_entry"))
        .require(&format!("prebuilt refused_launch_ws {image}"))
}

#[test]
fn the_clean_images_build_and_run_beside_a_refused_launch_file() {
    // Both clean images were built by the build stage, past the refusal.
    let _a = binary("clean_a");
    let b = binary("clean_b");
    let mut p = ManagedProcess::spawn_image(Command::new(&b), "clean_b")
        .unwrap_or_else(|e| panic!("spawn clean_b: {e}"));
    p.wait_for_output_pattern(output::BOOT_CONFIG_LINE, Duration::from_secs(20))
        .unwrap_or_else(|e| panic!("clean_b never printed its boot config line: {e}"));
}

#[test]
fn the_image_of_the_refused_launch_file_is_refused_naming_the_marker() {
    nros_tests::require_nros_cli();
    let ws = project_root().join(WS);
    // A configure scoped to the image RE-RESOLVES its launch file (a marker
    // alone is not trusted: the input hash decides) and refuses it at the
    // model door. A configure compiles nothing for a linux image, which needs
    // no census. (`nros build --dry-run` only read the marker the build stage
    // left, so a fixed contract still read as refused.)
    let nros = nros_tests::nros_cli_bin_path().expect("require_nros_cli passed above");
    let out = Command::new(nros)
        .args([
            "configure",
            "--no-provider-index",
            "--image",
            "refusal_bringup:refused",
        ])
        .current_dir(&ws)
        .output()
        .expect("spawn nros");
    let all = format!(
        "status: {}\n--- stdout\n{}\n--- stderr\n{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.status.success(), "the refused image is refused: {all}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("was refused by its producer") && stderr.contains("refused_model.refused"),
        "the refusal names the marker: {all}"
    );
    assert!(
        !stderr.contains("Compiling"),
        "a refused image compiles nothing: {all}"
    );
}

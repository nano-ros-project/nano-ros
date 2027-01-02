//! A `nros::main!` image's real-time levels are the bytes its macro
//! compiled.
//!
//! The macro runs the real-time compiler at expansion time and embeds the
//! levels in a section that is never loaded (`.nros_rt_levels`); `nros build`
//! reads that section out of the built artifact and writes the files. So the
//! files a build leaves must equal, byte for byte, what the image carries,
//! and the section must cost the image nothing: it carries no `SHF_ALLOC`
//! flag, so no loadable segment holds it.
//!
//! The image is `realtime-rust`'s `derived_bringup:linux_derived`, whose two
//! sched tasks the macro derives from the contract, built by its fixture row
//! (`workspace-rust-native-realtime-derived`) through `nros build`. This test
//! builds nothing.
//!
//! Run with: `cargo nextest run -p nros-tests --test main_road_levels`

// GitHub #6645 (RFC-0151 D7).

use std::path::{Path, PathBuf};

use nros_rt_driver::{
    Emit, SCHEMA_VERSION,
    embedded::{Embedded, SECTION},
};
use nros_tests::{
    elf,
    fixtures::{
        RequireFixture, build_native_workspace_rust_realtime_derived_entry,
        lane::require_workspace_in_lane,
    },
    project_root,
};

const ROW: &str = "workspace-rust-native-realtime-derived";
const IMAGE: &str = "linux_derived";

/// Every `nros/rt` directory under `dir` holding the image's levels.
fn level_dirs(dir: &Path, out: &mut Vec<PathBuf>) {
    // treewalk-exempt: it walks the workspace's `build/` on purpose, for the
    // levels `nros build` wrote beside the generated entry; it skips cargo's
    // target trees, which hold none.
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let path = e.path();
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if path.ends_with("nros/rt") {
            if path.join(Emit::Tir.file_name(IMAGE)).is_file() {
                out.push(path);
            }
        } else if !matches!(
            path.file_name().and_then(|n| n.to_str()),
            Some("target" | "deps" | "incremental" | ".fingerprint")
        ) {
            level_dirs(&path, out);
        }
    }
}

/// The files `nros build` wrote for the fixture's image equal the levels its
/// artifact embeds, and state this compiler's format version.
#[test]
fn the_written_levels_are_the_levels_the_image_embeds() {
    require_workspace_in_lane(ROW).require("native derived realtime-rust entry");
    let artifact =
        build_native_workspace_rust_realtime_derived_entry().require("native derived entry");

    let bytes = elf::section_data(artifact, SECTION)
        .expect("the artifact reads")
        .unwrap_or_else(|| panic!("{} holds no `{SECTION}` section", artifact.display()));
    let embedded = Embedded::from_section(&bytes, &artifact.display().to_string())
        .expect("the embedded levels read");
    assert_eq!(embedded.version, SCHEMA_VERSION);
    let levels = embedded
        .levels
        .as_ref()
        .expect("the image derives a schedule, so its macro compiled levels");

    let build = project_root().join("examples/workspaces/realtime-rust/build");
    let mut dirs = Vec::new();
    level_dirs(&build, &mut dirs);
    assert_eq!(
        dirs.len(),
        1,
        "one directory of `{IMAGE}` levels under {}: {dirs:?}",
        build.display()
    );
    let dir = &dirs[0];
    assert!(
        !dir.join(format!("{IMAGE}.pending")).exists(),
        "the last build stopped before it wrote the levels"
    );
    assert_eq!(levels.files.len(), Emit::ALL.len());
    for (name, contents) in &levels.files {
        let emit = Emit::ALL
            .into_iter()
            .find(|e| e.name() == name)
            .unwrap_or_else(|| panic!("an unknown level `{name}`"));
        let path = dir.join(emit.file_name(IMAGE));
        let written =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(
            &written,
            contents,
            "{} is not the level the image embeds",
            path.display()
        );
        let v: serde_json::Value = serde_json::from_str(&written).expect("JSON");
        assert_eq!(v["version"], SCHEMA_VERSION, "{}", path.display());
    }
    if let Some(cert) = &levels.certificate {
        assert_eq!(
            &std::fs::read_to_string(dir.join(format!("{IMAGE}.certificate.jsonl")))
                .expect("the certificate was written"),
            cert
        );
    }
}

/// The section is never loaded: it carries no `SHF_ALLOC` flag, so it is in
/// no loadable segment and the image's flash and RAM do not count it.
#[test]
fn the_embedded_levels_are_never_loaded() {
    const SHF_ALLOC: u64 = 0x2;
    require_workspace_in_lane(ROW).require("native derived realtime-rust entry");
    let artifact =
        build_native_workspace_rust_realtime_derived_entry().require("native derived entry");
    let parsed = elf::read(artifact).expect("the artifact reads");
    let section = parsed
        .sections
        .iter()
        .find(|s| s.name == SECTION)
        .unwrap_or_else(|| panic!("{} holds no `{SECTION}` section", artifact.display()));
    assert_eq!(section.flags & SHF_ALLOC, 0, "{section:?}");
    assert_eq!(section.addr, 0, "{section:?}");
}

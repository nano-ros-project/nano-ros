// RFC-0154 D8a.
//! The certificate checker `nros setup --tool rta-check` provisions is the
//! one from the ros-contract release this tree builds against: the encoder
//! writes that release's certificate format, so a checker from another
//! release can refuse or misread it.

use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("nros-cli-core sits three levels under the repository root")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    let p = repo().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The ros-contract tag `nros-orchestration-ir` depends on (the crate that
/// writes the certificate).
fn pinned_tag() -> String {
    let manifest: toml::Value =
        toml::from_str(&read("packages/core/nros-orchestration-ir/Cargo.toml")).unwrap();
    let deps = manifest["dependencies"].as_table().unwrap();
    // The contract crates keep their `ros-launch-manifest-*` names.
    let tags: Vec<&str> = deps
        .iter()
        .filter(|(name, _)| name.starts_with("ros-launch-manifest-"))
        .filter_map(|(_, d)| d.get("tag")?.as_str())
        .collect();
    assert!(
        !tags.is_empty(),
        "nros-orchestration-ir depends on ros-contract by tag"
    );
    assert!(
        tags.iter().all(|t| *t == tags[0]),
        "one ros-contract tag: {tags:?}"
    );
    tags[0].to_string()
}

#[test]
fn the_provisioned_rta_check_is_the_pinned_ros_contract_release() {
    let tag = pinned_tag();
    let index: toml::Value = toml::from_str(&read("nros-sdk-index.toml")).unwrap();
    let row = &index["tool"]["rta-check"];
    assert_eq!(
        format!("v{}", row["version"].as_str().unwrap()),
        tag,
        "[tool.rta-check] version"
    );
    assert_eq!(
        row["upstream"].as_str().unwrap(),
        tag,
        "[tool.rta-check] upstream"
    );
    let dist = row["dist"].as_table().expect("prebuilt rows");
    assert!(!dist.is_empty());
    for (host, d) in dist {
        let url = d["url"].as_str().unwrap();
        assert!(
            url.starts_with(&format!(
                "https://github.com/nano-ros-project/ros-contract/releases/download/{tag}/rta-check-{tag}-"
            )),
            "{host}: {url}"
        );
        let sha = d["sha256"].as_str().unwrap();
        assert!(
            sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
            "{host}: {sha}"
        );
    }
}

//! RFC-0163 D2 (GitHub #8284) -- an image's `package.xml` closure, the index
//! nano-ros's `ament_index_cpp` answers from.
//!
//! The closure is every package the image's nodes come from and every package
//! those declare, through `<depend>`, `<build_depend>`, `<exec_depend>` and
//! `<build_export_depend>`. A workspace package is followed through its own
//! `package.xml`. A declared package that is not in the workspace (one resolved
//! from the ament prefix) is indexed by name and not followed: its files are
//! bundled only when `[image.<id>.assets]` names them (RFC-0163 D3).
//!
//! The entry renders the index from this list, and the asset bundler reads the
//! same list from `closure.json`, so neither re-derives it (issue 1025's "one
//! input, two derivations" class).

use std::{
    collections::{BTreeSet, VecDeque},
    path::Path,
};

/// The package whose presence in the closure means the image can call the
/// API, and so gets an index.
pub const AMENT_INDEX_CPP: &str = "ament_index_cpp";

/// The schema of `closure.json`.
pub const CLOSURE_SCHEMA: u32 = 1;

/// Every package of the closure, sorted and each once.
///
/// `seeds` are the image's node packages. `depends_of` answers a workspace
/// package's declared dependencies, and `None` for a package outside the
/// workspace, which is kept by name and not followed.
pub fn closure(
    seeds: impl IntoIterator<Item = String>,
    depends_of: impl Fn(&str) -> Option<Vec<String>>,
) -> Vec<String> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut queue: VecDeque<String> = seeds.into_iter().collect();
    while let Some(name) = queue.pop_front() {
        if !seen.insert(name.clone()) {
            continue;
        }
        if let Some(deps) = depends_of(&name) {
            queue.extend(deps.into_iter().filter(|d| !seen.contains(d)));
        }
    }
    seen.into_iter().collect()
}

/// The image gets an index only when some package of its closure declares
/// `ament_index_cpp`: an image that never calls the API pays nothing.
pub fn needs_index(closure: &[String]) -> bool {
    closure.iter().any(|p| p == AMENT_INDEX_CPP)
}

/// `closure.json`: `{"schema": 1, "packages": [...], "flash_budget": n}`,
/// write-if-changed so a re-configure that derives the same closure does not
/// re-stale its readers. `flash_budget` is the board's stated flash in bytes,
/// or `null`: the asset bundle is refused over it (RFC-0163 D3).
pub fn write_closure_json(
    path: &Path,
    closure: &[String],
    flash_budget: Option<u64>,
) -> std::io::Result<()> {
    let body = serde_json::json!({
        "schema": CLOSURE_SCHEMA,
        "packages": closure,
        "flash_budget": flash_budget,
    });
    let text = format!(
        "{}\n",
        serde_json::to_string_pretty(&body).expect("a list of strings serialises")
    );
    if std::fs::read_to_string(path).ok().as_deref() == Some(text.as_str()) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn ws(rows: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
        rows.iter()
            .map(|(n, d)| (n.to_string(), d.iter().map(|s| s.to_string()).collect()))
            .collect()
    }

    #[test]
    fn the_closure_follows_workspace_packages_and_keeps_external_ones_by_name() {
        let w = ws(&[
            ("app", &["utils", "rclcpp"]),
            ("utils", &["ament_index_cpp", "std_msgs", "app"]),
            ("unrelated", &["yaml_cpp_vendor"]),
        ]);
        let got = closure(["app".to_string()], |n| w.get(n).cloned());
        assert_eq!(
            got,
            ["ament_index_cpp", "app", "rclcpp", "std_msgs", "utils"],
            "workspace packages are followed, external ones kept by name, a cycle \
             terminates, and a workspace package nothing reaches is left out"
        );
        assert!(needs_index(&got));
    }

    #[test]
    fn an_image_that_never_declares_ament_index_cpp_gets_no_index() {
        let w = ws(&[("app", &["rclcpp", "std_msgs"])]);
        let got = closure(["app".to_string()], |n| w.get(n).cloned());
        assert!(!needs_index(&got));
    }

    #[test]
    fn closure_json_is_written_once_and_not_rewritten_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("assets/entry/closure.json");
        let pkgs = vec!["a".to_string(), "b".to_string()];
        write_closure_json(&path, &pkgs, Some(4096)).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["schema"], 1);
        assert_eq!(v["packages"], serde_json::json!(["a", "b"]));
        assert_eq!(v["flash_budget"], 4096);
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_closure_json(&path, &pkgs, Some(4096)).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            before
        );
    }
}

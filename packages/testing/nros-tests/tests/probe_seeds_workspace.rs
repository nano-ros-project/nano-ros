//! Issue 2640 (phase-566) -- the C/C++ metadata probe constructs a component
//! with its LAUNCH values, in a store that holds every declaration.
//!
//! `fixtures/probe_seeds_ws` holds one C and one C++ component. Each reads
//! `ctrl_period_ms` with NO default in code (C: `rclc_add_parameter`, C++:
//! `declare_parameter<int64_t>(name)`) and declares 40 more parameters, more
//! than a default parameter store holds (32). The launch file gives each its
//! period. Probed without the launch values, the C component refuses to
//! configure and the C++ one creates no timer; probed with them, each sidecar
//! records its timer at the launch period and all 41 parameters.
//!
//! The C++ component is launched twice, agreeing on the period and differing
//! on `gain_03` (which has a default). Issue 2901 seeded the agreed keys and
//! left `gain_03` on its default; GitHub #7683 retired that: each distinct
//! value set is a launch variant, probed fully seeded with its own values,
//! and the component's sidecar is a copy of one of them that lists them all.
//!
//! The probe runs in the build stage (`workspace-probe-seeds` row): this test
//! reads the sidecars that build left beside each package.

use std::path::PathBuf;

use nros_tests::{
    fixtures::{self, RequireFixture},
    project_root,
};

const WS: &str = "packages/testing/nros-tests/fixtures/probe_seeds_ws";
/// Parameters each component declares: the period and 40 gains.
const DECLARED: usize = 41;
/// A parameter store at its build default holds this many.
const DEFAULT_STORE: usize = 32;
// The premise of the test: more parameters than a default store holds.
const _: () = assert!(DECLARED > DEFAULT_STORE);

fn sidecar(pkg: &str, component: &str) -> serde_json::Value {
    // The built image is the evidence the probe ran on this tree; the sidecar
    // is what it left.
    fixtures::build_workspace_cmake_generated_entry("workspace-probe-seeds", "linux_entry")
        .require("prebuilt probe_seeds_ws linux_entry");
    let path: PathBuf = project_root()
        .join(WS)
        .join("src")
        .join(pkg)
        .join("metadata")
        .join(format!("{component}.json"));
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

/// `ctrl_period_ms` of node `name` in the launch file, read rather than
/// restated so the test cannot pass against a fixture that changed under it.
fn launch_period(name: &str) -> u64 {
    let path = project_root()
        .join(WS)
        .join("src/seeds_bringup/launch/system.launch.xml");
    let text = std::fs::read_to_string(&path).unwrap();
    let node = text
        .split("<node ")
        .find(|n| n.contains(&format!("name=\"{name}\"")))
        .unwrap_or_else(|| panic!("no node `{name}` in {}", path.display()));
    let value = node
        .split("name=\"ctrl_period_ms\" value=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap_or_else(|| panic!("node `{name}` sets no ctrl_period_ms"));
    value.parse().expect("an integer period")
}

/// The timer at the launch period and every declared parameter: what a probe
/// that was handed `ctrl_period_ms` records. Returns the sidecar.
fn assert_probed_with_launch_period(
    pkg: &str,
    component: &str,
    language: &str,
) -> serde_json::Value {
    let doc = sidecar(pkg, component);
    let period = launch_period(component);
    let timers: Vec<u64> = doc["nodes"][0]["timers"]
        .as_array()
        .expect("timers")
        .iter()
        .map(|t| t["period_ms"].as_u64().expect("period_ms"))
        .collect();
    assert_eq!(
        timers,
        vec![period],
        "the {language} component reads its period from the launch file only; a probe that \
         did not hand it the launch value records no timer (or the C component fails to \
         configure)"
    );
    let params = doc["parameters"].as_array().expect("parameters").len();
    assert_eq!(
        params, DECLARED,
        "the {language} component declares {DECLARED} parameters; the probe's store must hold \
         every one of them"
    );
    doc
}

fn assert_probed_with_launch_values(pkg: &str, component: &str, language: &str) {
    let doc = assert_probed_with_launch_period(pkg, component, language);
    let seeds = &doc["probe"]["seeds"];
    assert_eq!(
        seeds["instances"],
        serde_json::json!([format!("/{component}")]),
        "the sidecar names the launch instance it was seeded from: {doc:#}"
    );
    assert!(
        seeds["digest"]
            .as_str()
            .is_some_and(|d| d.starts_with("sha256:")),
        "{seeds:#}"
    );
}

#[test]
fn a_c_component_is_probed_with_its_launch_values() {
    assert_probed_with_launch_values("seeds_c_pkg", "seeds_c", "C");
}

// Issue 2901, GitHub #7683.
/// Two launch instances that disagree on one defaulted key are two launch
/// variants: each is probed fully seeded with its own values, so each records
/// the timer at the launch period. The component's sidecar names both
/// instances and lists both variants; each variant's own sidecar names the one
/// instance it serves. Before #7683 a single probe left the disagreeing key on
/// its default and the sidecar recorded `partial_seeds`, which no probe writes
/// any more.
#[test]
fn a_cpp_component_whose_instances_disagree_on_one_key_is_probed_once_per_value_set() {
    let doc = assert_probed_with_launch_period("seeds_cpp_pkg", "seeds_cpp", "C++");
    assert_eq!(
        launch_period("seeds_cpp_b"),
        launch_period("seeds_cpp"),
        "the fixture's premise: both instances set the same period"
    );
    let probe = &doc["probe"];
    assert!(
        probe.get("partial_seeds").is_none(),
        "no probe records the retired agreed-subset seeding: {doc:#}"
    );
    assert_eq!(
        probe["seeds"]["instances"],
        serde_json::json!(["/seeds_cpp", "/seeds_cpp_b"]),
        "the sidecar names both instances: {doc:#}"
    );
    let ids: Vec<String> = doc["variants"]["ids"]
        .as_array()
        .unwrap_or_else(|| panic!("the sidecar lists its launch variants: {doc:#}"))
        .iter()
        .map(|v| v.as_str().expect("a variant id").to_string())
        .collect();
    assert_eq!(ids.len(), 2, "one variant per value set: {doc:#}");
    let copy_of = doc["variants"]["copy_of"].as_str().expect("copy_of");
    assert!(ids.iter().any(|i| i == copy_of), "{doc:#}");

    // Each variant's own sidecar: probed with its own values, so its timer
    // is at the launch period too, and it serves exactly one instance.
    let mut served: Vec<String> = Vec::new();
    for id in &ids {
        let path = project_root()
            .join(WS)
            .join("src/seeds_cpp_pkg/metadata/seeds_cpp.variants")
            .join(format!("{id}.json"));
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let v: serde_json::Value =
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
        let seeds = &v["probe"]["seeds"];
        assert_eq!(seeds["variant"].as_str(), Some(id.as_str()), "{v:#}");
        let timers: Vec<u64> = v["nodes"][0]["timers"]
            .as_array()
            .expect("timers")
            .iter()
            .map(|t| t["period_ms"].as_u64().expect("period_ms"))
            .collect();
        assert_eq!(
            timers,
            vec![launch_period("seeds_cpp")],
            "variant {id} is seeded with its launch values: {v:#}"
        );
        assert_eq!(
            v["parameters"].as_array().expect("parameters").len(),
            DECLARED,
            "{v:#}"
        );
        let instances = seeds["instances"].as_array().expect("instances");
        assert_eq!(
            instances.len(),
            1,
            "a variant serves one instance here: {v:#}"
        );
        served.push(instances[0].as_str().expect("an fqn").to_string());
    }
    served.sort();
    assert_eq!(
        served,
        ["/seeds_cpp", "/seeds_cpp_b"],
        "the variants cover both instances"
    );
}

/// Issue 3130 -- building the workspace's FreeRTOS POSIX image takes the
/// census of its `linux` image in a census HOST build
/// (`workspace-probe-seeds-census` row). That build names no sizing
/// descriptor, so it must carry the construction floor: at the crate defaults
/// its parameter store holds 32, and each component here declares 41. Before
/// the floor, the census failed at the 33rd declaration ("the parameter store
/// is full (32 slots, all nodes)") and the cross image could not be built at
/// all. The census the build left records every declaration of both nodes.
#[test]
fn the_census_host_build_holds_every_declared_parameter() {
    fixtures::build_workspace_cmake_generated_entry(
        "workspace-probe-seeds-census",
        "freertos_posix_entry",
    )
    .require("prebuilt probe_seeds_ws freertos_posix_entry");
    let path = project_root()
        .join(WS)
        .join("build/nros/models/seeds_bringup/system_model.census.json");
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let census: serde_json::Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
    let rows = census["census"]["parameters"]
        .as_array()
        .unwrap_or_else(|| panic!("the census records parameters: {text}"));
    for node in ["seeds_c", "seeds_cpp"] {
        let declared = rows
            .iter()
            .filter(|r| r["node"].as_str() == Some(node))
            .count();
        assert_eq!(
            declared, DECLARED,
            "the census records all {DECLARED} declarations of `{node}`, more than a \
             crate-default store holds ({DEFAULT_STORE}): {text}"
        );
    }
}

/// GitHub #7402 -- the same census host build, for an image past the 64
/// callback slots that build is floored at: `seeds_many_pkg` holds 40 timers
/// and the launch starts it twice. The image's inventory derives more than 64,
/// and the census host build must take that count. At the floor, the second
/// instance's timers found the callback table full (`ExecutorFull`), the
/// census was never written and the cross image could not be built. The
/// census the build left records all 40 timers of both instances.
#[test]
fn the_census_host_build_holds_an_image_past_64_callbacks() {
    const TIMERS: usize = 40;
    fixtures::build_workspace_cmake_generated_entry(
        "workspace-probe-seeds-census",
        "freertos_posix_entry",
    )
    .require("prebuilt probe_seeds_ws freertos_posix_entry");
    let path = project_root()
        .join(WS)
        .join("build/nros/models/seeds_bringup/system_model.census.json");
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let census: serde_json::Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
    let nodes = census["census"]["nodes"]
        .as_array()
        .unwrap_or_else(|| panic!("the census records nodes: {text}"));
    let mut total = 0;
    for name in ["seeds_many_a", "seeds_many_b"] {
        let node = nodes
            .iter()
            .find(|n| n["id"].as_str() == Some(name))
            .unwrap_or_else(|| panic!("the census records node `{name}`: {text}"));
        let timers = node["timers"].as_array().map_or(0, Vec::len);
        assert!(
            timers >= TIMERS,
            "the census records all {TIMERS} timers of `{name}`, got {timers}: {text}"
        );
        total += timers;
    }
    assert!(
        total > 64,
        "the fixture must hold more callbacks than the census host floor: {total}"
    );
}

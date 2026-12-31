//! A SystemModel's paths released by E2E verdicts
//! (`trigger: { event: { e2e_verdict: { topics, depth } } }`, ros-contract
//! v0.3.70), lowered to the table a generated entry installs before any
//! subscription is created: per path, its node, its name (the callback that
//! runs it), the topics whose verdicts release it, `all` resolved against
//! this image, and its queue depth. The runtime (`nros_node::e2e_verdict`)
//! claims the image's fault hook for the sink that queues each verdict for
//! these paths, and the executor dispatches each queued verdict to the path's
//! callback.
// GitHub #7776.

use std::collections::BTreeSet;

use ros_launch_manifest_model::SystemModel;
use ros_launch_manifest_sched::EffectiveTrigger;

use crate::contract_monitors::{ContractRowError, RenderPaths, row_node_fqn};

/// Bytes of a topic the runtime keeps in a verdict, and so compares a
/// listed topic by: a longer topic could never match.
pub use nros_rmw::companion_layout::REPORT_TOPIC_BYTES;

/// One path released by E2E verdicts, as the runtime matches it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct E2eVerdictRow {
    /// The path's node FQN.
    pub node_fqn: String,
    /// The path's name on the node: the callback that runs it.
    pub path: String,
    /// The topics whose verdicts release it, fully resolved, `all` resolved
    /// against this image.
    pub topics: Vec<String>,
    /// The queue depth, at least 1.
    pub depth: u32,
}

/// The protected topics a subscriber of a node `keep` admits receives: what
/// `topics: all` means on this image.
fn image_protected_topics(model: &SystemModel, keep: &impl Fn(&str) -> bool) -> BTreeSet<String> {
    model
        .contracts
        .topics
        .iter()
        .filter(|(_, tc)| tc.e2e.is_some())
        .filter(|(t, _)| {
            model
                .structure
                .topics
                .get(*t)
                .is_some_and(|w| w.subscribers.iter().any(|ep| keep(row_node_fqn(ep))))
        })
        .map(|(t, _)| t.clone())
        .collect()
}

/// The rows for the paths of the nodes `keep` admits (by FQN), in path key
/// order. Refuses `topics: all` naming no protected topic this image
/// receives (`e2e-verdict-empty`), a listed topic past
/// [`REPORT_TOPIC_BYTES`], and a depth of 0.
pub fn runtime_rows(
    model: &SystemModel,
    keep: impl Fn(&str) -> bool,
) -> Result<Vec<E2eVerdictRow>, ContractRowError> {
    let unit = image_protected_topics(model, &keep);
    let mut rows = Vec::new();
    for (key, p) in &model.contracts.node_paths {
        let EffectiveTrigger::E2eVerdict(trigger) = p.effective_trigger() else {
            continue;
        };
        let node_fqn = row_node_fqn(key);
        if !keep(node_fqn) {
            continue;
        }
        let path = key[node_fqn.len()..].trim_start_matches('/').to_string();
        let topics = ros_launch_manifest_types::consequence::resolve_e2e_verdict_topics(
            &trigger.topics,
            &unit,
        )
        .map_err(|e| ContractRowError(format!("SystemModel: path '{key}': {e}")))?;
        if let Some(t) = topics.iter().find(|t| t.len() > REPORT_TOPIC_BYTES) {
            return Err(ContractRowError(format!(
                "SystemModel: path '{key}' is released by the E2E verdicts of '{t}', a topic \
                 longer than the {REPORT_TOPIC_BYTES} bytes a verdict carries, so none of its \
                 verdicts could match; shorten the topic"
            )));
        }
        if trigger.depth == 0 {
            return Err(ContractRowError(format!(
                "SystemModel: path '{key}' states an E2E verdict queue depth of 0; state at \
                 least 1"
            )));
        }
        rows.push(E2eVerdictRow {
            node_fqn: node_fqn.to_string(),
            path,
            topics,
            depth: trigger.depth,
        });
    }
    Ok(rows)
}

/// Render the table and its installer for a generated Rust entry: one
/// `static` queue per path, `NROS_E2E_VERDICTS`, and
/// `nros_install_e2e_verdicts()`, to call before any subscription is created.
/// No rows render nothing.
#[must_use]
pub fn render_e2e_verdict_rs(rows: &[E2eVerdictRow], paths: RenderPaths) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let v = paths.e2e_verdict;
    let mut out = String::from("// GENERATED: the paths released by E2E verdicts.\n");
    for (i, r) in rows.iter().enumerate() {
        out.push_str(&format!(
            "static NROS_E2E_VERDICT_QUEUE_{i}: {v}::VerdictQueue<{}> = {v}::VerdictQueue::new();\n",
            r.depth
        ));
    }
    out.push_str(&format!(
        "pub static NROS_E2E_VERDICTS: {v}::VerdictTable = {v}::VerdictTable {{\n    paths: &[\n"
    ));
    for (i, r) in rows.iter().enumerate() {
        let topics: Vec<String> = r.topics.iter().map(|t| format!("{t:?}")).collect();
        out.push_str(&format!(
            "        {v}::VerdictPath {{ node_fqn: {:?}, path: {:?}, topics: &[{}], queue: &NROS_E2E_VERDICT_QUEUE_{i} }},\n",
            r.node_fqn,
            r.path,
            topics.join(", ")
        ));
    }
    out.push_str("    ],\n};\n");
    out.push_str(&format!(
        "pub fn nros_install_e2e_verdicts() {{\n    {v}::install_e2e_verdict_table(&NROS_E2E_VERDICTS);\n}}\n"
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ros_launch_manifest_model::{
        E2eCarrier, E2eContract, PathContract, TopicContract, TopicWiring,
    };
    use ros_launch_manifest_types::{E2eVerdictTrigger, VerdictTopics};

    fn model(topics: VerdictTopics) -> SystemModel {
        let mut m = SystemModel::default();
        for (t, sub) in [
            ("/cmd", "/ctl/cmd"),
            ("/state", "/ctl/state"),
            ("/far", "/away/far"),
        ] {
            m.structure.topics.insert(
                t.into(),
                TopicWiring {
                    msg_type: "std_msgs/msg/Empty".into(),
                    subscribers: vec![sub.into()],
                    ..Default::default()
                },
            );
            m.contracts.topics.insert(
                t.into(),
                TopicContract {
                    e2e: Some(E2eContract {
                        data_id: 0x0101,
                        carrier: Some(E2eCarrier::Companion),
                    }),
                    ..Default::default()
                },
            );
        }
        // An unprotected topic a node here receives: never one of `all`.
        m.structure.topics.insert(
            "/plain".into(),
            TopicWiring {
                msg_type: "std_msgs/msg/Empty".into(),
                subscribers: vec!["/ctl/plain".into()],
                ..Default::default()
            },
        );
        m.contracts
            .topics
            .insert("/plain".into(), TopicContract::default());
        m.contracts.node_paths.insert(
            "/safety/reporter/report".into(),
            PathContract {
                trigger: Some(EffectiveTrigger::E2eVerdict(E2eVerdictTrigger {
                    topics,
                    depth: 8,
                })),
                ..Default::default()
            },
        );
        m
    }

    fn here(n: &str) -> bool {
        n != "/away"
    }

    #[test]
    fn a_row_carries_its_node_path_topics_and_depth() {
        let rows = runtime_rows(&model(VerdictTopics::Listed(vec!["/cmd".into()])), here).unwrap();
        assert_eq!(
            rows,
            [E2eVerdictRow {
                node_fqn: "/safety/reporter".into(),
                path: "report".into(),
                topics: vec!["/cmd".into()],
                depth: 8,
            }]
        );
    }

    #[test]
    fn all_is_every_protected_topic_this_image_receives() {
        let rows = runtime_rows(&model(VerdictTopics::All), here).unwrap();
        assert_eq!(
            rows[0].topics,
            ["/cmd", "/state"],
            "not /far, received elsewhere, nor /plain, unprotected"
        );
        let none = runtime_rows(&model(VerdictTopics::All), |n| n == "/safety/reporter");
        assert!(
            none.is_err_and(|e| e.0.contains("names no E2E-protected topic")),
            "`all` naming none is refused"
        );
        assert!(
            runtime_rows(&model(VerdictTopics::All), |_| false)
                .unwrap()
                .is_empty(),
            "a path of a node built elsewhere is not this image's"
        );
    }

    #[test]
    fn the_rust_table_bakes_one_queue_per_path_of_its_depth() {
        let rows = runtime_rows(&model(VerdictTopics::All), here).unwrap();
        let rs = render_e2e_verdict_rs(&rows, RenderPaths::NROS);
        assert!(
            rs.contains("static NROS_E2E_VERDICT_QUEUE_0: ::nros::e2e_verdict::VerdictQueue<8> =")
        );
        assert!(rs.contains(
            "::nros::e2e_verdict::VerdictPath { node_fqn: \"/safety/reporter\", path: \"report\", \
             topics: &[\"/cmd\", \"/state\"], queue: &NROS_E2E_VERDICT_QUEUE_0 }"
        ));
        assert!(rs.contains("install_e2e_verdict_table(&NROS_E2E_VERDICTS)"));
        assert_eq!(render_e2e_verdict_rs(&[], RenderPaths::NROS), "");
    }
}

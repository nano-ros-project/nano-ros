// GitHub #8081.
//! Reading a SystemModel: the one parse every nano-ros reader of a model file
//! uses.
//!
//! An older play_launch resolver also wrote topics it INFERRED from launch
//! remaps: a remap key under `~/input/` or `~/output/` was taken to be a topic
//! subscriber or publisher. The guess is unreliable: ROS remaps rename every
//! kind of name, so a remapped service server became a phantom subscription,
//! which the real-time analysis then reported as an unbounded input. Such a
//! topic is the one with no message type (a contract's topic always states
//! one; play_launch reads the model back the same way).
//!
//! nano-ros never realizes an endpoint of such a topic, nor builds an analysed
//! callback for it: the topic is dropped here, and reported once as
//! unattributed. Its endpoints must come from a contract, or from a recorded
//! run (`play_launch --observed <run-dir>`). Newer resolvers write no such
//! topics; this keeps an older model from being read as if they were facts.

use std::sync::atomic::{AtomicBool, Ordering};

use ros_launch_manifest_model::{ModelError, SystemModel, TopicWiring};

/// Whether `w` came only from the resolver's remap-naming guess: no contract
/// declares it and no run observed it, so it carries no message type.
#[must_use]
pub fn remap_derived_only(w: &TopicWiring) -> bool {
    w.msg_type.is_empty()
}

/// Remove every topic of `model` whose only provenance is the remap guess,
/// returning their names.
pub fn drop_remap_derived(model: &mut SystemModel) -> Vec<String> {
    let gone: Vec<String> = model
        .structure
        .topics
        .iter()
        .filter(|(_, w)| remap_derived_only(w))
        .map(|(k, _)| k.clone())
        .collect();
    for k in &gone {
        model.structure.topics.remove(k);
    }
    gone
}

/// The line that reports `gone`, or `None` when nothing was dropped.
#[must_use]
pub fn unattributed_report(gone: &[String]) -> Option<String> {
    (!gone.is_empty()).then(|| {
        format!(
            "nros: {} topic(s) in the SystemModel were inferred from launch remap names, \
             not declared by a contract or observed in a run, and are neither realized \
             nor analysed: {}. Declare each in a contract, or record a run \
             (play_launch --observed <run-dir>).",
            gone.len(),
            gone.join(", ")
        )
    })
}

static REPORTED: AtomicBool = AtomicBool::new(false);

/// Parse a SystemModel and drop its remap-derived topics, reporting them once
/// per process. Every production reader of a model file calls this instead of
/// `SystemModel::from_yaml_str`.
pub fn from_yaml_str(s: &str) -> Result<SystemModel, ModelError> {
    let mut model = SystemModel::from_yaml_str(s)?;
    let gone = drop_remap_derived(&mut model);
    if let Some(line) = unattributed_report(&gone)
        && !REPORTED.swap(true, Ordering::Relaxed)
    {
        eprintln!("{line}");
    }
    Ok(model)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wiring(ty: &str, sub: &str) -> TopicWiring {
        TopicWiring {
            msg_type: ty.to_string(),
            subscribers: vec![sub.to_string()],
            ..Default::default()
        }
    }

    #[test]
    fn a_topic_with_no_type_is_dropped_and_a_declared_one_kept() {
        let mut m = SystemModel::default();
        m.structure.topics.insert(
            "/system/mrm/emergency_stop/operate".to_string(),
            wiring(
                "",
                "/mrm_emergency_stop_operator/input_mrm_emergency_stop_operate",
            ),
        );
        m.structure.topics.insert(
            "/chatter".to_string(),
            wiring("std_msgs/msg/String", "/l/chatter"),
        );
        let gone = drop_remap_derived(&mut m);
        assert_eq!(gone, ["/system/mrm/emergency_stop/operate"]);
        assert_eq!(m.structure.topics.keys().collect::<Vec<_>>(), ["/chatter"]);
        let line = unattributed_report(&gone).expect("reported");
        assert!(line.contains("/system/mrm/emergency_stop/operate") && line.contains("--observed"));
        assert!(unattributed_report(&[]).is_none());
    }

    // GitHub #8081, the user's shape: a service server remapped under
    // `~/input/`, which no contract declares as a topic. Read as the resolver
    // wrote it, S1 builds an unbounded subscription for the guess; after the
    // drop it builds none.
    #[test]
    fn a_remap_guessed_topic_yields_no_analysed_subscription() {
        use crate::callback_record::{CallbackKind, callback_records};
        let mut m = SystemModel::default();
        m.structure.topics.insert(
            "/system/mrm/emergency_stop/operate".to_string(),
            wiring(
                "",
                "/mrm_emergency_stop_operator/input_mrm_emergency_stop_operate",
            ),
        );
        let subs = |m: &SystemModel| {
            callback_records(m, None)
                .into_iter()
                .filter(|r| r.kind == CallbackKind::Subscription)
                .count()
        };
        assert_eq!(
            subs(&m),
            1,
            "negative control: the guess is analysed when kept"
        );
        drop_remap_derived(&mut m);
        assert_eq!(subs(&m), 0);
    }
}

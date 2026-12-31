//! The arrival ceiling of a node's built-in parameter and lifecycle services,
//! lowered to the table a generated entry installs ([`render_arrival_ceiling_rs`],
//! and the C/C++ entry's own table), and what the analysis takes from it.
//!
//! The platform file states a ceiling per service
//! (`realization.nodes.<n>.arrival_ceiling.srv.<service>`), folded into the
//! service's contract. For each node an image builds and each built-in
//! service whose contract states `monitor` or `{ enforce: drop }`, one row
//! ([`runtime_rows`]): the node, the service, the mode and the bucket the
//! runtime holds its requests to. The service's contract states its requests'
//! least spacing (`arrival_curve.min_interarrival`), so the bucket admits one
//! request per that spacing, burst 1. `{ enforce: defer }` gets no row: the
//! image does not hold a request back. A `system.toml` states the same two
//! facts as a rate and a burst under `[builtin_services]`
//! ([`crate::builtin_services`]); its limit sets the row, and the row names
//! the table it came from.
//!
//! A road that renders the rows states which services it rendered them for
//! ([`realised`], carried to the analysis as
//! [`crate::image_facts::ImageFacts::arrival_ceilings`]). Only those count:
//! a ceiling the platform file states and no generated entry checks changes
//! nothing in the analysis. The analysis takes the entry's word for it; it
//! does not inspect the built binary.
// GitHub #8125. The release-basis ruling: an enforced rate is a proved
// release premise for the image's own configuration, a monitored one only in
// the result labelled with its assumption.

use std::collections::BTreeMap;

use ros_launch_manifest_model::SystemModel;
use ros_launch_manifest_types::{ArrivalCeiling, BeyondCurve};

use crate::{rta::PieceKind, rtos_realizer::Degradation};

/// How a built-in service's requests are held to their ceiling, of the modes
/// the runtime realises.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum CeilingMode {
    /// Every request is served; one over the ceiling is counted and logged.
    Monitor,
    /// A request over the ceiling is refused without running the service.
    Drop,
}

impl CeilingMode {
    /// The mode the runtime realises for a stated ceiling; `None` for
    /// `{ enforce: defer }`, which it does not.
    #[must_use]
    pub fn of(c: ArrivalCeiling) -> Option<Self> {
        match c {
            ArrivalCeiling::Monitor => Some(Self::Monitor),
            ArrivalCeiling::Enforce(BeyondCurve::Drop) => Some(Self::Drop),
            ArrivalCeiling::Enforce(BeyondCurve::Defer) => None,
        }
    }

    /// The platform file's spelling.
    #[must_use]
    pub fn stated(self) -> &'static str {
        match self {
            Self::Monitor => "monitor",
            Self::Drop => "{ enforce: drop }",
        }
    }
}

/// Every built-in service of a node, under the node: the parameter services
/// then the lifecycle services ([`PieceKind::services`]).
pub fn builtin_services() -> impl Iterator<Item = &'static str> {
    [PieceKind::Parameters, PieceKind::Lifecycle]
        .into_iter()
        .flat_map(|k| k.services().iter().copied())
}

/// Whether `endpoint` (`<node_fqn>/<service>`) is a built-in service of a
/// node the model has.
#[must_use]
pub fn is_builtin_service(model: &SystemModel, endpoint: &str) -> bool {
    endpoint.rsplit_once('/').is_some_and(|(node, svc)| {
        model.structure.nodes.contains_key(node) && builtin_services().any(|s| s == svc)
    })
}

/// A row's [`ArrivalCeilingRuntimeRow::source`] when its limit is the
/// contract's own `arrival_curve` and the platform file's `arrival_ceiling`.
/// The runtime's log reads this spelling to point at the contract instead of
/// `system.toml` (`nros_node::arrival_ceiling::SOURCE_CONTRACT`, the same
/// text).
pub const SOURCE_CONTRACT: &str = "the contract";

/// One built-in service whose requests the runtime holds to a ceiling.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ArrivalCeilingRuntimeRow {
    /// The node's FQN.
    pub node_fqn: String,
    /// The built-in service's name under the node (`set_parameters`).
    pub service: String,
    pub mode: CeilingMode,
    /// The bucket's period, µs: one request per this many (at least 1).
    pub period_us: u64,
    /// The bucket's depth: requests that may arrive back to back.
    pub burst: u32,
    /// Where the limit was stated: the `system.toml` table that set its
    /// numbers (`[builtin_services]`), or [`SOURCE_CONTRACT`]. The runtime's
    /// log names it, so a refused request says what to raise.
    pub source: String,
}

impl ArrivalCeilingRuntimeRow {
    /// The service's endpoint ref, `<node_fqn>/<service>`.
    #[must_use]
    pub fn service_ref(&self) -> String {
        format!("{}/{}", self.node_fqn, self.service)
    }
}

/// The rows for the nodes `keep` admits (by FQN): one per built-in service
/// with a `monitor` or `drop` limit in `limits` (the image's
/// `[builtin_services]`, [`crate::overlay::LoadedModel::builtin_service_limits`]),
/// whose numbers and source it takes; else one per built-in service whose
/// contract states a `monitor` or `{ enforce: drop }` ceiling and a least
/// spacing between its requests, burst 1. The period is the spacing rounded
/// up to a whole µs, the release spacing the analysis reads
/// ([`crate::rta::tail_pieces`]), so a request the runtime admits is never
/// closer to the one before it than the analysis assumes.
#[must_use]
pub fn runtime_rows(
    model: &SystemModel,
    limits: &BTreeMap<String, crate::builtin_services::Stated>,
    keep: impl Fn(&str) -> bool,
) -> Vec<ArrivalCeilingRuntimeRow> {
    let mut out = Vec::new();
    for node in model.structure.nodes.keys().filter(|n| keep(n)) {
        for service in builtin_services() {
            if let Some(l) = limits.get(&format!("{node}/{service}")) {
                out.push(ArrivalCeilingRuntimeRow {
                    node_fqn: node.clone(),
                    service: service.to_string(),
                    mode: l.mode,
                    period_us: crate::callback_record::us_up(l.min_interarrival_ms()).max(1),
                    burst: l.burst,
                    source: l.source.clone(),
                });
                continue;
            }
            let Some(c) = model
                .contracts
                .srv_endpoints
                .get(&format!("{node}/{service}"))
            else {
                continue;
            };
            let Some(mode) = c.arrival_ceiling.and_then(CeilingMode::of) else {
                continue;
            };
            // A ceiling needs a curve (the platform file is refused
            // otherwise); a model without one has nothing to hold.
            let Some(period_us) = c
                .min_interarrival_ms
                .filter(|m| m.is_finite() && *m > 0.0)
                .map(crate::callback_record::us_up)
            else {
                continue;
            };
            out.push(ArrivalCeilingRuntimeRow {
                node_fqn: node.clone(),
                service: service.to_string(),
                mode,
                period_us: period_us.max(1),
                burst: 1,
                source: SOURCE_CONTRACT.to_string(),
            });
        }
    }
    out
}

/// What a road that rendered `rows` states to the analysis: each service's
/// endpoint ref with the mode its entry checks. A row with a burst above 1 is
/// left out: the analysis spaces a service's requests one per
/// `min_interarrival`, which such a row does not hold them to, so its
/// requests stay unproved.
#[must_use]
pub fn realised(rows: &[ArrivalCeilingRuntimeRow]) -> BTreeMap<String, CeilingMode> {
    rows.iter()
        .filter(|r| r.burst == 1)
        .map(|r| (r.service_ref(), r.mode))
        .collect()
}

/// Render the table and its installer for a generated Rust entry, under the
/// runtime module at `module` (`::nros::arrival_ceiling`):
/// `NROS_ARRIVAL_CEILINGS` and `nros_install_arrival_ceilings()`, to call
/// before any service is created. No rows render nothing.
#[must_use]
pub fn render_arrival_ceiling_rs(rows: &[ArrivalCeilingRuntimeRow], module: &str) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "// GENERATED: the built-in services whose requests are held to an arrival ceiling.\n",
    );
    out.push_str(&format!(
        "pub static NROS_ARRIVAL_CEILINGS: [{module}::ArrivalCeilingRow; {}] = [\n",
        rows.len()
    ));
    for r in rows {
        let mode = match r.mode {
            CeilingMode::Monitor => "Monitor",
            CeilingMode::Drop => "Drop",
        };
        let source = if r.source == SOURCE_CONTRACT {
            format!("{module}::SOURCE_CONTRACT")
        } else {
            format!("{:?}", r.source)
        };
        out.push_str(&format!(
            "    {module}::ArrivalCeilingRow {{ node_fqn: {:?}, service: {:?}, mode: \
             {module}::CeilingMode::{mode}, period_us: {}, burst: {}, source: {source} }},\n",
            r.node_fqn, r.service, r.period_us, r.burst
        ));
    }
    out.push_str("];\n");
    out.push_str(&format!(
        "pub fn nros_install_arrival_ceilings() {{\n    \
         {module}::set_arrival_ceiling_rows(&NROS_ARRIVAL_CEILINGS);\n}}\n"
    ));
    out
}

/// Set each built-in request stream's realised mode on `tail`, from the
/// road's statement `realised` ([`realised`]). A stream the statement does
/// not name keeps none.
pub fn apply(tail: &mut [crate::rta::TailPiece], realised: &BTreeMap<String, CeilingMode>) {
    for p in tail {
        for r in &mut p.requests {
            r.ceiling = realised.get(&r.service).copied();
        }
    }
}

/// One note per built-in service whose contract states an arrival ceiling:
/// - one the image does not check (no road states it rendered the check, or
///   `{ enforce: defer }`): its releases stay unproved, as for any other
///   endpoint ([`crate::callback_record::arrival_ceiling_degradations`]);
/// - one the entry checks while the board's timing profile states no
///   `arrival_check_ns`: the check's cost is unknown, so its releases stay
///   unproved too.
///
/// A checked ceiling with its cost stated gets no note here: the analysis
/// lists it among the assumptions its result rests on.
#[must_use]
pub fn degradations(
    model: &SystemModel,
    realised: &BTreeMap<String, CeilingMode>,
    check_cost_stated: bool,
) -> Vec<Degradation> {
    let mut out = Vec::new();
    for node in model.structure.nodes.keys() {
        for service in builtin_services() {
            let endpoint = format!("{node}/{service}");
            let Some(ceiling) = model
                .contracts
                .srv_endpoints
                .get(&endpoint)
                .and_then(|c| c.arrival_ceiling)
            else {
                continue;
            };
            match (CeilingMode::of(ceiling), realised.get(&endpoint)) {
                (Some(_), Some(mode)) if !check_cost_stated => out.push(Degradation {
                    node: endpoint,
                    dim: "kernel-overhead",
                    reason: format!(
                        "the image's entry code was generated with the `{}` arrival-ceiling \
                         check on this built-in service, but the board's timing profile states \
                         no `arrival_check_ns`, the check's cost per request, so the analysis \
                         cannot charge it and still counts the service's requests as set \
                         outside the image and unproved",
                        mode.stated()
                    ),
                }),
                (Some(_), Some(_)) => {}
                _ => out.push(crate::callback_record::unchecked_ceiling_note(
                    endpoint,
                    "built-in service",
                    ceiling,
                    None,
                )),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ros_launch_manifest_model::SrvContract;

    fn model(ceiling: Option<ArrivalCeiling>) -> SystemModel {
        let mut m = SystemModel::default();
        m.structure.nodes.insert("/n".into(), Default::default());
        for s in builtin_services() {
            m.contracts.srv_endpoints.insert(
                format!("/n/{s}"),
                SrvContract {
                    min_interarrival_ms: Some(100.0),
                    arrival_ceiling: ceiling,
                    ..Default::default()
                },
            );
        }
        m
    }

    #[test]
    fn a_monitored_or_dropped_service_gets_a_row_and_a_deferred_one_none() {
        let none = BTreeMap::new();
        let drop = runtime_rows(
            &model(Some(ArrivalCeiling::Enforce(BeyondCurve::Drop))),
            &none,
            |_| true,
        );
        assert_eq!(drop.len(), 11, "every built-in service");
        assert_eq!(
            drop[4],
            ArrivalCeilingRuntimeRow {
                node_fqn: "/n".into(),
                service: "set_parameters".into(),
                mode: CeilingMode::Drop,
                period_us: 100_000,
                burst: 1,
                source: SOURCE_CONTRACT.into(),
            }
        );
        let monitor = runtime_rows(&model(Some(ArrivalCeiling::Monitor)), &none, |_| true);
        assert!(monitor.iter().all(|r| r.mode == CeilingMode::Monitor));
        assert!(
            runtime_rows(
                &model(Some(ArrivalCeiling::Enforce(BeyondCurve::Defer))),
                &none,
                |_| true
            )
            .is_empty()
        );
        assert!(runtime_rows(&model(None), &none, |_| true).is_empty());
        assert!(
            runtime_rows(&model(Some(ArrivalCeiling::Monitor)), &none, |n| n != "/n").is_empty()
        );
    }

    #[test]
    fn a_stated_limit_sets_its_row_with_its_source_and_a_burst_is_not_realised() {
        let stated = |rate_hz, burst, source: &str| crate::builtin_services::Stated {
            mode: CeilingMode::Drop,
            rate_hz,
            burst,
            source: source.into(),
        };
        let limits: BTreeMap<String, _> = [
            ("/n/change_state".to_string(), stated(5.0, 2, "[x]")),
            ("/n/get_state".to_string(), stated(3.0, 1, "[y]")),
        ]
        .into_iter()
        .collect();
        // The contract's rows stand where no limit is stated.
        let rows = runtime_rows(&model(Some(ArrivalCeiling::Monitor)), &limits, |_| true);
        assert_eq!(rows.len(), 11);
        let row = |s: &str| rows.iter().find(|r| r.service == s).unwrap();
        assert_eq!(
            row("change_state"),
            &ArrivalCeilingRuntimeRow {
                node_fqn: "/n".into(),
                service: "change_state".into(),
                mode: CeilingMode::Drop,
                period_us: 200_000,
                burst: 2,
                source: "[x]".into(),
            }
        );
        assert_eq!(
            (row("get_state").period_us, row("get_state").source.as_str()),
            (333_334, "[y]"),
            "the period rounds up"
        );
        assert_eq!(row("get_parameters").source, SOURCE_CONTRACT);
        let r = realised(&rows);
        assert!(!r.contains_key("/n/change_state"), "a burst of 2: {r:?}");
        assert_eq!(r.get("/n/get_state"), Some(&CeilingMode::Drop));
        assert_eq!(r.len(), 10);
    }

    #[test]
    fn the_rust_table_installs_every_row_and_no_rows_render_nothing() {
        let rows = runtime_rows(
            &model(Some(ArrivalCeiling::Enforce(BeyondCurve::Drop))),
            &BTreeMap::new(),
            |_| true,
        );
        let rs = render_arrival_ceiling_rs(&rows[..1], "::nros::arrival_ceiling");
        assert!(
            rs.contains(
                "::nros::arrival_ceiling::ArrivalCeilingRow { node_fqn: \"/n\", service: \
                 \"describe_parameters\", mode: ::nros::arrival_ceiling::CeilingMode::Drop, \
                 period_us: 100000, burst: 1, source: \
                 ::nros::arrival_ceiling::SOURCE_CONTRACT }"
            ),
            "{rs}"
        );
        let mut stated = rows[0].clone();
        stated.source = "[builtin_services.nodes.\"/n\"]".into();
        let rs = render_arrival_ceiling_rs(&[stated], "::nros::arrival_ceiling");
        assert!(
            rs.contains("burst: 1, source: \"[builtin_services.nodes.\\\"/n\\\"]\" }"),
            "{rs}"
        );
        assert!(
            rs.contains("set_arrival_ceiling_rows(&NROS_ARRIVAL_CEILINGS)"),
            "{rs}"
        );
        assert!(render_arrival_ceiling_rs(&[], "::nros::arrival_ceiling").is_empty());
    }

    #[test]
    fn only_a_stated_and_unchecked_ceiling_or_an_uncosted_check_is_a_note() {
        let m = model(Some(ArrivalCeiling::Enforce(BeyondCurve::Drop)));
        let rows = runtime_rows(&m, &BTreeMap::new(), |_| true);
        let unchecked = degradations(&m, &BTreeMap::new(), true);
        assert_eq!(unchecked.len(), 11);
        assert!(
            unchecked
                .iter()
                .all(|d| d.dim == "arrival_ceiling" && d.reason.contains("does not check")),
            "{unchecked:?}"
        );
        assert!(degradations(&m, &realised(&rows), true).is_empty());
        let uncosted = degradations(&m, &realised(&rows), false);
        assert_eq!(uncosted.len(), 11);
        assert!(
            uncosted
                .iter()
                .all(|d| d.dim == "kernel-overhead" && d.reason.contains("arrival_check_ns")),
            "{uncosted:?}"
        );
        assert!(degradations(&model(None), &BTreeMap::new(), false).is_empty());
    }
}

//! `[builtin_services]`: how a `system.toml` limits the requests to each
//! node's built-in parameter and lifecycle services
//! ([`crate::arrival_ceiling::builtin_services`]).
//!
//! ```toml
//! [builtin_services]                 # every node of every image
//! limit   = "drop"                   # "none" (default) | "monitor" | "drop"
//! rate_hz = 20.0                     # sustained requests per second per service
//! burst   = 4                        # requests back to back before pacing applies
//!
//! [image.<id>.builtin_services]      # one image
//! [builtin_services.nodes."/ns/node"]                       # one node
//! [builtin_services.nodes."/ns/node".services.change_state] # one service of it
//! ```
//!
//! Each of `limit`, `rate_hz` and `burst` is taken from the most specific
//! table that states it: the service's, then the node's, then the image's,
//! then `[builtin_services]`'s ([`BuiltinServices::effective`]). `limit =
//! "none"`, the default, states nothing.
//!
//! A `monitor` or `drop` limit is the service's arrival curve plus how the
//! image holds its requests to it, the same two facts as a contract's
//! `arrival_curve` and the platform file's `arrival_ceiling`, so it is
//! lowered into the model's contract ([`lower`]) when the image's model is
//! loaded for that image ([`crate::overlay::LoadedModel::with_overlay_beside`]),
//! and the rows, the analysis and the certificate read it from there. A
//! server's arrival curve in the contract is one request per
//! `min_interarrival`, a burst of 1: a limit with a larger burst is held at
//! run time ([`crate::arrival_ceiling::runtime_rows`]) and lowers nothing, so
//! the analysis keeps that service's requests unproved, as it counts them
//! with no limit.
//!
//! The table itself travels beside the model in the overlay (`nros.toml`),
//! because the model is resolved once per bringup and the image's own table
//! is only known when a reader opens the model for an image.
// GitHub #8125. A contract fact, not a nano-ros build fact: lowered into the
// model's contract, not kept in the overlay's build switches.

use std::collections::BTreeMap;

use ros_launch_manifest_model::SystemModel;
use ros_launch_manifest_types::{ArrivalCeiling, BeyondCurve};

use crate::arrival_ceiling::{CeilingMode, builtin_services};

/// The key of the table in `system.toml`, and under `[image.<id>]`.
pub const KEY: &str = "builtin_services";

/// A `[builtin_services]` table as written, for a strict `system.toml`
/// schema that accepts the key and leaves reading it to
/// [`BuiltinServices::from_system_toml`].
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct RawTable(pub toml::Table);

impl Eq for RawTable {}

/// A rate in requests per second, finite and above zero (checked where it is
/// read), so equality is total.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hz(pub f64);

impl Eq for Hz {}

/// `limit`: what the image does with a request above the service's limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// No limit: nothing is checked or lowered.
    None,
    /// Serve it, count it and log it.
    Monitor,
    /// Refuse it without running the service.
    Drop,
}

impl Limit {
    fn spelled(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Monitor => "monitor",
            Self::Drop => "drop",
        }
    }
}

/// One table's `limit`, `rate_hz` and `burst`, each as stated or absent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layer {
    pub limit: Option<Limit>,
    pub rate_hz: Option<Hz>,
    pub burst: Option<u32>,
}

impl Layer {
    fn is_empty(&self) -> bool {
        self.limit.is_none() && self.rate_hz.is_none() && self.burst.is_none()
    }
}

/// `[builtin_services.nodes."<fqn>"]`: the node's own layer and its
/// services' layers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeLayer {
    pub own: Layer,
    pub services: BTreeMap<String, Layer>,
}

/// Every `[builtin_services]` table of one bringup's `system.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuiltinServices {
    /// `[builtin_services]`.
    pub system: Layer,
    /// `[image.<id>.builtin_services]`, by image id.
    pub images: BTreeMap<String, Layer>,
    /// `[builtin_services.nodes."<fqn>"]`, by node FQN.
    pub nodes: BTreeMap<String, NodeLayer>,
}

/// A service's limit after precedence: `monitor` or `drop`, with both
/// numbers and the table that set them.
#[derive(Clone, Debug, PartialEq)]
pub struct Stated {
    pub mode: CeilingMode,
    pub rate_hz: f64,
    pub burst: u32,
    /// The `system.toml` table that set `rate_hz` and `burst`, as written
    /// (`[builtin_services]`), or both when two tables set them.
    pub source: String,
}

impl Stated {
    /// The least time between two requests this limit lowers to, ms.
    #[must_use]
    pub fn min_interarrival_ms(&self) -> f64 {
        1000.0 / self.rate_hz
    }
}

/// The table path of the system layer.
fn system_path() -> String {
    format!("[{KEY}]")
}

fn image_path(id: &str) -> String {
    format!("[image.{id}.{KEY}]")
}

fn node_path(fqn: &str) -> String {
    format!("[{KEY}.nodes.{fqn:?}]")
}

fn service_path(fqn: &str, service: &str) -> String {
    format!("[{KEY}.nodes.{fqn:?}.services.{service}]")
}

/// Read one table's layer, refusing a key outside `limit`, `rate_hz`,
/// `burst` and `extra`.
fn layer(v: &toml::Value, path: &str, extra: &[&str]) -> Result<Layer, String> {
    let t = v
        .as_table()
        .ok_or_else(|| format!("`{path}` must be a table"))?;
    for k in t.keys() {
        if !matches!(k.as_str(), "limit" | "rate_hz" | "burst") && !extra.contains(&k.as_str()) {
            let mut known = vec!["limit", "rate_hz", "burst"];
            known.extend_from_slice(extra);
            return Err(format!(
                "`{path}` has no key `{k}`; its keys are {}",
                known
                    .iter()
                    .map(|k| format!("`{k}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    let limit = match t.get("limit") {
        None => None,
        Some(v) => Some(match v.as_str() {
            Some("none") => Limit::None,
            Some("monitor") => Limit::Monitor,
            Some("drop") => Limit::Drop,
            Some("defer") => {
                return Err(format!(
                    "`{path}` `limit = \"defer\"`: holding a request back until the limit \
                     allows it is not offered; state `\"monitor\"` or `\"drop\"`"
                ));
            }
            _ => {
                return Err(format!(
                    "`{path}` `limit` must be `\"none\"`, `\"monitor\"` or `\"drop\"`; found {v}"
                ));
            }
        }),
    };
    let rate_hz = match t.get("rate_hz") {
        None => None,
        Some(v) => {
            let r = v
                .as_float()
                .or_else(|| v.as_integer().map(|i| i as f64))
                .ok_or_else(|| {
                    format!("`{path}` `rate_hz` must be a number of requests per second; found {v}")
                })?;
            if !r.is_finite() || r <= 0.0 {
                return Err(format!(
                    "`{path}` `rate_hz = {v}`: a rate must be finite and above zero \
                     (requests per second)"
                ));
            }
            Some(Hz(r))
        }
    };
    let burst = match t.get("burst") {
        None => None,
        Some(v) => Some(
            v.as_integer()
                .filter(|b| *b >= 1 && *b <= i64::from(u32::MAX))
                .map(|b| b as u32)
                .ok_or_else(|| {
                    format!(
                        "`{path}` `burst = {v}`: a burst is a whole number of requests, at \
                         least 1"
                    )
                })?,
        ),
    };
    Ok(Layer {
        limit,
        rate_hz,
        burst,
    })
}

/// Read `[builtin_services.nodes]`.
fn nodes(v: Option<&toml::Value>) -> Result<BTreeMap<String, NodeLayer>, String> {
    let mut out = BTreeMap::new();
    let Some(v) = v else {
        return Ok(out);
    };
    let t = v
        .as_table()
        .ok_or_else(|| format!("`[{KEY}.nodes]` must be a table of node FQNs"))?;
    for (fqn, nv) in t {
        let path = node_path(fqn);
        if !fqn.starts_with('/') {
            return Err(format!(
                "`{path}`: a node is named by its fully qualified name, starting with `/` \
                 (`\"/{fqn}\"`)"
            ));
        }
        let own = layer(nv, &path, &["services"])?;
        let mut services = BTreeMap::new();
        if let Some(sv) = nv.get("services") {
            let st = sv
                .as_table()
                .ok_or_else(|| format!("`{path}` `services` must be a table of service names"))?;
            for (svc, v) in st {
                let spath = service_path(fqn, svc);
                if !builtin_services().any(|s| s == svc) {
                    return Err(format!(
                        "`{spath}`: `{svc}` is not a built-in service; the built-in services \
                         are {}",
                        builtin_services()
                            .map(|s| format!("`{s}`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                services.insert(svc.clone(), layer(v, &spath, &[])?);
            }
        }
        out.insert(fqn.clone(), NodeLayer { own, services });
    }
    Ok(out)
}

impl BuiltinServices {
    /// True when no table states anything.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.system.is_empty()
            && self.images.values().all(Layer::is_empty)
            && self
                .nodes
                .values()
                .all(|n| n.own.is_empty() && n.services.values().all(Layer::is_empty))
    }

    /// Read `[builtin_services]` and every `[image.<id>.builtin_services]`
    /// of a `system.toml`. `None` when no such table is present, so a file
    /// that states none reads exactly as before.
    ///
    /// `[image_defaults.builtin_services]` is refused: the image's own table
    /// and `[builtin_services]` already cover it.
    pub fn from_system_toml(doc: &toml::Table) -> Result<Option<Self>, String> {
        let mut found = false;
        let mut out = Self::default();
        if let Some(v) = doc.get(KEY) {
            found = true;
            out.system = layer(v, &system_path(), &["nodes"])?;
            out.nodes = nodes(v.get("nodes"))?;
        }
        if doc.get("image_defaults").and_then(|d| d.get(KEY)).is_some() {
            return Err(format!(
                "`[image_defaults.{KEY}]` is not read: state the limit every image shares \
                 under `[{KEY}]`, and one image's under `[image.<id>.{KEY}]`"
            ));
        }
        if let Some(images) = doc.get("image").and_then(|i| i.as_table()) {
            for (id, block) in images {
                if let Some(v) = block.get(KEY) {
                    found = true;
                    out.images
                        .insert(id.clone(), layer(v, &image_path(id), &[])?);
                }
            }
        }
        Ok(found.then_some(out))
    }

    /// Read the table back from a written overlay (`[builtin_services]`,
    /// with the images' layers under `images`).
    pub fn from_overlay(v: &toml::Value) -> Result<Self, String> {
        let mut out = Self {
            system: layer(v, &system_path(), &["nodes", "images"])?,
            nodes: nodes(v.get("nodes"))?,
            ..Self::default()
        };
        if let Some(t) = v.get("images").and_then(|i| i.as_table()) {
            for (id, v) in t {
                out.images
                    .insert(id.clone(), layer(v, &image_path(id), &[])?);
            }
        }
        Ok(out)
    }

    /// The overlay's text for the table. Deterministic.
    #[must_use]
    pub fn render(&self) -> String {
        fn body(l: &Layer) -> String {
            let mut s = String::new();
            if let Some(m) = l.limit {
                s.push_str(&format!("limit = {:?}\n", m.spelled()));
            }
            if let Some(Hz(r)) = l.rate_hz {
                s.push_str(&format!("rate_hz = {r:?}\n"));
            }
            if let Some(b) = l.burst {
                s.push_str(&format!("burst = {b}\n"));
            }
            s
        }
        let mut out = format!("\n[{KEY}]\n{}", body(&self.system));
        for (id, l) in &self.images {
            out.push_str(&format!("\n[{KEY}.images.{id:?}]\n{}", body(l)));
        }
        for (fqn, n) in &self.nodes {
            out.push_str(&format!("\n[{KEY}.nodes.{fqn:?}]\n{}", body(&n.own)));
            for (svc, l) in &n.services {
                out.push_str(&format!(
                    "\n[{KEY}.nodes.{fqn:?}.services.{svc:?}]\n{}",
                    body(l)
                ));
            }
        }
        out
    }

    /// Each built-in service of each node of `model` the image runs
    /// ([`crate::overlay::placed_here`]) whose limit after precedence is
    /// `monitor` or `drop`, keyed by its endpoint ref (`<node_fqn>/<service>`).
    /// `image` is the image the model is read for; `None` reads no image's
    /// table.
    ///
    /// Refuses a node table naming a node the image does not run, and a
    /// `monitor` or `drop` limit that ends up with no `rate_hz` or no
    /// `burst`.
    pub fn effective(
        &self,
        image: Option<&str>,
        model: &SystemModel,
    ) -> Result<BTreeMap<String, Stated>, String> {
        for fqn in self.nodes.keys() {
            if !model.structure.nodes.contains_key(fqn) || !crate::overlay::placed_here(model, fqn)
            {
                let known: Vec<&str> = model
                    .structure
                    .nodes
                    .keys()
                    .filter(|n| crate::overlay::placed_here(model, n))
                    .map(String::as_str)
                    .collect();
                return Err(format!(
                    "`{}` names node `{fqn}`, which {} does not run; its nodes are {}. Name one \
                     of them, by its fully qualified name, or remove the table",
                    node_path(fqn),
                    image.map_or_else(|| "this model".to_string(), |i| format!("image `{i}`")),
                    if known.is_empty() {
                        "none".to_string()
                    } else {
                        known
                            .iter()
                            .map(|n| format!("`{n}`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                ));
            }
        }
        let empty = Layer::default();
        let image_layer = image
            .and_then(|i| self.images.get(i).map(|l| (l, image_path(i))))
            .unwrap_or((&empty, String::new()));
        let mut out = BTreeMap::new();
        for fqn in model
            .structure
            .nodes
            .keys()
            .filter(|n| crate::overlay::placed_here(model, n))
        {
            let node = self.nodes.get(fqn);
            for service in builtin_services() {
                let svc = node.and_then(|n| n.services.get(service));
                // Most specific first.
                let layers: Vec<(&Layer, String)> = [
                    svc.map(|l| (l, service_path(fqn, service))),
                    node.map(|n| (&n.own, node_path(fqn))),
                    Some((image_layer.0, image_layer.1.clone())),
                    Some((&self.system, system_path())),
                ]
                .into_iter()
                .flatten()
                .collect();
                let pick = |f: &dyn Fn(&Layer) -> bool| {
                    layers.iter().find(|(l, _)| f(l)).map(|(l, p)| (*l, p))
                };
                let mode = match pick(&|l| l.limit.is_some()).and_then(|(l, p)| Some((l.limit?, p)))
                {
                    None | Some((Limit::None, _)) => continue,
                    Some((Limit::Monitor, p)) => (CeilingMode::Monitor, p),
                    Some((Limit::Drop, p)) => (CeilingMode::Drop, p),
                };
                let endpoint = format!("{fqn}/{service}");
                let missing = |key: &str, example: &str| {
                    format!(
                        "service {endpoint}: `limit = \"{}\"` (under `{}`) needs `{key}`, and no \
                         table that applies to it states one. Add `{key} = {example}` under \
                         `{}`, or under a more specific table",
                        match mode.0 {
                            CeilingMode::Monitor => "monitor",
                            CeilingMode::Drop => "drop",
                        },
                        mode.1,
                        mode.1
                    )
                };
                let (rate, rate_at) = pick(&|l| l.rate_hz.is_some())
                    .and_then(|(l, p)| Some((l.rate_hz?.0, p.clone())))
                    .ok_or_else(|| missing("rate_hz", "<requests per second>"))?;
                let (burst, burst_at) = pick(&|l| l.burst.is_some())
                    .and_then(|(l, p)| Some((l.burst?, p.clone())))
                    .ok_or_else(|| missing("burst", "<requests back to back>"))?;
                let source = if rate_at == burst_at {
                    rate_at
                } else {
                    format!("{rate_at} (`rate_hz`) and {burst_at} (`burst`)")
                };
                out.insert(
                    endpoint,
                    Stated {
                        mode: mode.0,
                        rate_hz: rate,
                        burst,
                        source,
                    },
                );
            }
        }
        Ok(out)
    }
}

/// The ceiling a limit's mode lowers to.
fn ceiling_of(mode: CeilingMode) -> ArrivalCeiling {
    match mode {
        CeilingMode::Monitor => ArrivalCeiling::Monitor,
        CeilingMode::Drop => ArrivalCeiling::Enforce(BeyondCurve::Drop),
    }
}

fn ceiling_spelled(c: ArrivalCeiling) -> &'static str {
    match c {
        ArrivalCeiling::Monitor => "monitor",
        ArrivalCeiling::Enforce(BeyondCurve::Drop) => "{ enforce: drop }",
        ArrivalCeiling::Enforce(BeyondCurve::Defer) => "{ enforce: defer }",
    }
}

/// A rate for a message: `20`, `0.5`.
fn rate_text(r: f64) -> String {
    let s = format!("{r}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

/// Lower each limit of `limits` ([`BuiltinServices::effective`]) into the
/// model's contract, as if the contract stated its `arrival_curve` and the
/// platform file its `arrival_ceiling`: the service's least time between
/// requests (`min_interarrival_ms`, one request per `1 / rate_hz`) and its
/// ceiling (`monitor`, or `{ enforce: drop }`). A limit with a burst above 1
/// lowers nothing: a server's contract has no burst to put it in.
///
/// Refuses a limit the contract or the platform file already states
/// differently, naming both places. An equal statement is fine.
pub fn lower(model: &mut SystemModel, limits: &BTreeMap<String, Stated>) -> Result<(), String> {
    for (endpoint, l) in limits {
        let stated = model.contracts.srv_endpoints.get(endpoint);
        let curve = stated.and_then(|c| c.min_interarrival_ms);
        let ceiling = stated.and_then(|c| c.arrival_ceiling);
        let lowered_us = crate::callback_record::us_up(l.min_interarrival_ms());
        if let Some(m) = curve
            && (l.burst != 1 || crate::callback_record::us_up(m) != lowered_us)
        {
            return Err(format!(
                "service {endpoint}: `{}` in system.toml limits it to {} requests per second \
                 with a burst of {}, and its contract states its own `arrival_curve` \
                 (`min_interarrival` {m} ms: one request per {m} ms, a burst of 1). State the \
                 limit in one place: remove the contract's `arrival_curve` for it, or make \
                 `rate_hz = {}` and `burst = 1`",
                l.source,
                rate_text(l.rate_hz),
                l.burst,
                rate_text(1000.0 / m)
            ));
        }
        if let Some(c) = ceiling
            && c != ceiling_of(l.mode)
        {
            return Err(format!(
                "service {endpoint}: `{}` in system.toml states `limit = \"{}\"`, and the \
                 platform file states `{}` for it (`realization.nodes.<node>.arrival_ceiling.\
                 srv.<service>`). State it in one place: remove the platform file's \
                 `arrival_ceiling` for it, or make the two agree",
                l.source,
                match l.mode {
                    CeilingMode::Monitor => "monitor",
                    CeilingMode::Drop => "drop",
                },
                ceiling_spelled(c)
            ));
        }
        if l.burst != 1 {
            continue;
        }
        let c = model
            .contracts
            .srv_endpoints
            .entry(endpoint.clone())
            .or_default();
        if c.min_interarrival_ms.is_none() {
            c.min_interarrival_ms = Some(l.min_interarrival_ms());
        }
        c.arrival_ceiling = Some(ceiling_of(l.mode));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ros_launch_manifest_model::SrvContract;

    fn doc(text: &str) -> toml::Table {
        toml::from_str(text).expect("toml")
    }

    fn read(text: &str) -> Result<Option<BuiltinServices>, String> {
        BuiltinServices::from_system_toml(&doc(text))
    }

    fn model(nodes: &[&str]) -> SystemModel {
        let mut m = SystemModel::default();
        for n in nodes {
            m.structure.nodes.insert((*n).into(), Default::default());
        }
        m
    }

    const LAYERED: &str = r#"
[builtin_services]
limit = "monitor"
rate_hz = 20.0
burst = 4

[image.stub.builtin_services]
limit = "drop"

[image.other.builtin_services]
rate_hz = 50

[builtin_services.nodes."/robot/my_node"]
burst = 8

[builtin_services.nodes."/robot/my_node".services.change_state]
rate_hz = 5.0
burst = 2
"#;

    fn eff(text: &str, image: Option<&str>, m: &SystemModel) -> BTreeMap<String, Stated> {
        read(text)
            .expect("reads")
            .expect("stated")
            .effective(image, m)
            .expect("effective")
    }

    #[test]
    fn each_layer_overrides_its_parent_field_by_field() {
        let m = model(&["/robot/my_node", "/robot/other"]);
        let e = eff(LAYERED, Some("stub"), &m);
        let get = |ep: &str| e.get(ep).unwrap_or_else(|| panic!("{ep}: {e:?}"));
        // system: rate and burst; image: the mode.
        let other = get("/robot/other/get_state");
        assert_eq!(
            (other.mode, other.rate_hz, other.burst),
            (CeilingMode::Drop, 20.0, 4)
        );
        assert_eq!(other.source, "[builtin_services]");
        // node: the burst, over the system's; the rate stays the system's.
        let node = get("/robot/my_node/get_state");
        assert_eq!(
            (node.mode, node.rate_hz, node.burst),
            (CeilingMode::Drop, 20.0, 8)
        );
        assert_eq!(
            node.source,
            "[builtin_services] (`rate_hz`) and [builtin_services.nodes.\"/robot/my_node\"] \
             (`burst`)"
        );
        // service: both numbers, over the node's.
        let svc = get("/robot/my_node/change_state");
        assert_eq!(
            (svc.mode, svc.rate_hz, svc.burst),
            (CeilingMode::Drop, 5.0, 2)
        );
        assert_eq!(
            svc.source,
            "[builtin_services.nodes.\"/robot/my_node\".services.change_state]"
        );
        assert_eq!(e.len(), 22, "11 services of 2 nodes");

        // Another image: its own rate over the system's, the system's mode.
        let e = eff(LAYERED, Some("other"), &m);
        let o = &e["/robot/other/get_state"];
        assert_eq!(
            (o.mode, o.rate_hz, o.burst),
            (CeilingMode::Monitor, 50.0, 4)
        );
        assert_eq!(
            o.source,
            "[image.other.builtin_services] (`rate_hz`) and [builtin_services] (`burst`)"
        );
        // No image named: no image's table.
        let e = eff(LAYERED, None, &m);
        assert_eq!(e["/robot/other/get_state"].mode, CeilingMode::Monitor);
    }

    #[test]
    fn none_states_nothing_and_a_more_specific_none_turns_a_limit_off() {
        let m = model(&["/n"]);
        assert_eq!(read("[system]\nname = \"x\"\n").unwrap(), None);
        assert!(eff("[builtin_services]\nlimit = \"none\"\n", None, &m).is_empty());
        assert!(eff("[builtin_services]\nrate_hz = 1.0\nburst = 1\n", None, &m).is_empty());
        let e = eff(
            "[builtin_services]\nlimit = \"drop\"\nrate_hz = 1.0\nburst = 1\n\
             [builtin_services.nodes.\"/n\".services.get_state]\nlimit = \"none\"\n",
            None,
            &m,
        );
        assert_eq!(e.len(), 10);
        assert!(!e.contains_key("/n/get_state"));
    }

    #[test]
    fn every_refusal_names_the_key_and_the_fix() {
        let refused = |text: &str, want: &str| {
            let e = read(text).expect_err(text);
            assert!(e.contains(want), "{e}");
        };
        refused(
            "[builtin_services.nodes.\"/n\".services.add_two_ints]\nlimit = \"drop\"\n",
            "`add_two_ints` is not a built-in service",
        );
        refused(
            "[builtin_services]\nrate_hz = 0.0\n",
            "`[builtin_services]` `rate_hz = 0.0`: a rate must be finite and above zero",
        );
        refused(
            "[builtin_services]\nrate_hz = -2\n",
            "a rate must be finite and above zero",
        );
        refused(
            "[builtin_services]\nrate_hz = nan\n",
            "a rate must be finite and above zero",
        );
        refused(
            "[builtin_services]\nrate_hz = inf\n",
            "a rate must be finite and above zero",
        );
        refused(
            "[image.a.builtin_services]\nburst = 0\n",
            "`[image.a.builtin_services]` `burst = 0`: a burst is a whole number",
        );
        refused(
            "[builtin_services]\nburst = 1.5\n",
            "a burst is a whole number",
        );
        refused(
            "[builtin_services]\nlimit = \"defer\"\n",
            "`limit = \"defer\"`: holding a request back until the limit allows it is not \
             offered",
        );
        refused(
            "[builtin_services]\nlimit = \"enforce\"\n",
            "`limit` must be `\"none\"`, `\"monitor\"` or `\"drop\"`",
        );
        refused(
            "[builtin_services]\nrate = 2.0\n",
            "`[builtin_services]` has no key `rate`; its keys are `limit`, `rate_hz`, `burst`, \
             `nodes`",
        );
        refused(
            "[builtin_services.nodes.\"/n\"]\nservice = {}\n",
            "has no key `service`",
        );
        refused(
            "[builtin_services.nodes.\"/n\".services.get_state]\nnodes = 1\n",
            "has no key `nodes`",
        );
        refused(
            "[image.a.builtin_services]\nnodes = {}\n",
            "`[image.a.builtin_services]` has no key `nodes`",
        );
        refused(
            "[builtin_services.nodes.\"n\"]\nburst = 1\n",
            "starting with `/`",
        );
        refused(
            "[image_defaults.builtin_services]\nburst = 1\n",
            "`[image_defaults.builtin_services]` is not read",
        );

        // Against the model: a node the image does not run, and a limit with
        // a number missing after precedence.
        let m = model(&["/n"]);
        let e = read("[builtin_services.nodes.\"/robot/ghost\"]\nburst = 1\n")
            .unwrap()
            .unwrap()
            .effective(Some("stub"), &m)
            .unwrap_err();
        assert!(
            e.contains(
                "names node `/robot/ghost`, which image `stub` does not run; its nodes are `/n`"
            ),
            "{e}"
        );
        let e = read("[builtin_services]\nlimit = \"drop\"\nburst = 2\n")
            .unwrap()
            .unwrap()
            .effective(None, &m)
            .unwrap_err();
        assert!(
            e.contains("needs `rate_hz`") && e.contains("Add `rate_hz = <requests per second>`"),
            "{e}"
        );
        let e = read(
            "[builtin_services]\nrate_hz = 3.0\n[image.s.builtin_services]\nlimit = \"monitor\"\n",
        )
        .unwrap()
        .unwrap()
        .effective(Some("s"), &m)
        .unwrap_err();
        assert!(
            e.contains("`limit = \"monitor\"` (under `[image.s.builtin_services]`) needs `burst`"),
            "{e}"
        );
    }

    #[test]
    fn the_overlay_round_trips_the_tables() {
        let bs = read(LAYERED).unwrap().unwrap();
        let text = bs.render();
        let back: toml::Table = toml::from_str(&text).expect(&text);
        assert_eq!(BuiltinServices::from_overlay(&back[KEY]).unwrap(), bs);
    }

    fn contract(min_interarrival_ms: Option<f64>, ceiling: Option<ArrivalCeiling>) -> SystemModel {
        let mut m = model(&["/n"]);
        m.contracts.srv_endpoints.insert(
            "/n/get_state".into(),
            SrvContract {
                min_interarrival_ms,
                arrival_ceiling: ceiling,
                ..Default::default()
            },
        );
        m
    }

    fn limit(mode: CeilingMode, rate_hz: f64, burst: u32) -> BTreeMap<String, Stated> {
        [(
            "/n/get_state".to_string(),
            Stated {
                mode,
                rate_hz,
                burst,
                source: "[builtin_services]".into(),
            },
        )]
        .into_iter()
        .collect()
    }

    #[test]
    fn a_limit_lowers_to_the_curve_and_ceiling_a_contract_would_state() {
        let mut m = model(&["/n"]);
        lower(&mut m, &limit(CeilingMode::Drop, 4.0, 1)).unwrap();
        let c = &m.contracts.srv_endpoints["/n/get_state"];
        assert_eq!(c.min_interarrival_ms, Some(250.0));
        assert_eq!(
            c.arrival_ceiling,
            Some(ArrivalCeiling::Enforce(BeyondCurve::Drop))
        );
        let mut m = model(&["/n"]);
        lower(&mut m, &limit(CeilingMode::Monitor, 4.0, 1)).unwrap();
        assert_eq!(
            m.contracts.srv_endpoints["/n/get_state"].arrival_ceiling,
            Some(ArrivalCeiling::Monitor)
        );
        // A burst the contract cannot say lowers nothing.
        let mut m = model(&["/n"]);
        lower(&mut m, &limit(CeilingMode::Drop, 4.0, 3)).unwrap();
        assert_eq!(m, model(&["/n"]));
        // No limit, no change.
        let mut m = contract(Some(100.0), None);
        lower(&mut m, &BTreeMap::new()).unwrap();
        assert_eq!(m, contract(Some(100.0), None));
    }

    #[test]
    fn a_second_statement_is_fine_when_equal_and_refused_when_it_differs() {
        // Equal to the contract's curve and the platform file's ceiling.
        let drop = Some(ArrivalCeiling::Enforce(BeyondCurve::Drop));
        let mut m = contract(Some(100.0), drop);
        lower(&mut m, &limit(CeilingMode::Drop, 10.0, 1)).unwrap();
        assert_eq!(m, contract(Some(100.0), drop));
        let mut m = contract(Some(100.0), None);
        lower(&mut m, &limit(CeilingMode::Monitor, 10.0, 1)).unwrap();
        assert_eq!(
            m.contracts.srv_endpoints["/n/get_state"].arrival_ceiling,
            Some(ArrivalCeiling::Monitor)
        );

        // A different rate, or any burst the contract's curve cannot state.
        for (rate, burst) in [(20.0, 1), (10.0, 2)] {
            let e = lower(
                &mut contract(Some(100.0), None),
                &limit(CeilingMode::Drop, rate, burst),
            )
            .unwrap_err();
            assert!(
                e.contains("service /n/get_state: `[builtin_services]` in system.toml limits it")
                    && e.contains(
                        "its contract states its own `arrival_curve` (`min_interarrival` 100 ms"
                    )
                    && e.contains("make `rate_hz = 10` and `burst = 1`"),
                "{e}"
            );
        }
        // A different ceiling in the platform file.
        let e = lower(
            &mut contract(Some(100.0), Some(ArrivalCeiling::Monitor)),
            &limit(CeilingMode::Drop, 10.0, 1),
        )
        .unwrap_err();
        assert!(
            e.contains("states `limit = \"drop\"`, and the platform file states `monitor`")
                && e.contains("arrival_ceiling"),
            "{e}"
        );
    }
}

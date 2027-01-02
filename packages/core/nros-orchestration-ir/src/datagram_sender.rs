// RFC-0162 D1.
//! `[[datagram_sender]]`: a declared, send-only UDP output of a node.
//!
//! It is a nano-ros build fact with no Linux ROS 2 meaning, so it is declared
//! in `system.toml` and travels in the overlay, never in the SystemModel. This
//! module is the one parser of the table; the overlay, the leaf reader and the
//! CLI's strict schema all go through its types.

use std::{
    collections::BTreeSet,
    net::Ipv4Addr,
    path::{Path, PathBuf},
};

use ros_launch_manifest_model::SystemModel;
use serde::{Deserialize, Serialize};

use crate::overlay::LoadedModel;

/// The top-level array of tables, in `system.toml` and in the overlay.
pub const KEY: &str = "datagram_sender";

/// The per-image override table: `[image.<id>.datagram.<node>.<name>]`.
pub const OVERRIDE_KEY: &str = "datagram";

/// The largest UDP payload over IPv4.
pub const MAX_PAYLOAD: u32 = 65_507;

/// One declared sender, resolved for an image.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OverlayDatagramSender {
    /// The name the node looks it up by; unique per node.
    pub name: String,
    /// The component (bare node name) that owns it.
    pub node: String,
    /// The largest payload one send takes, in bytes.
    pub max_payload: u32,
    /// The destination's IPv4 address.
    pub address: [u8; 4],
    /// The destination's UDP port.
    pub port: u16,
    /// The send-rate bound; a declared `period_ms` is converted.
    pub max_rate_hz: f64,
    /// The declared cost of one send, for the timing analysis.
    pub send_cost_us: Option<u32>,
    /// The callbacks that pay it; empty means every callback of `node`.
    pub charged_to: Vec<String>,
}

// `max_rate_hz` is the one float, and the parser admits only a finite value,
// so equality is reflexive.
impl Eq for OverlayDatagramSender {}

/// `[image.<id>.datagram.<node>.<name>]`: the only keys an image may change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatagramOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

const KEYS: [&str; 9] = [
    "name",
    "node",
    "max_payload",
    "address",
    "port",
    "max_rate_hz",
    "period_ms",
    "send_cost_us",
    "charged_to",
];

fn address_literal(v: &toml::Value, what: &str) -> Result<[u8; 4], String> {
    v.as_str()
        .and_then(|s| s.parse::<Ipv4Addr>().ok())
        .map(|a| a.octets())
        .ok_or_else(|| {
            format!(
                "{what}: `address` must be an IPv4 address literal such as \"192.0.2.10\", \
                 found {v}; parameter-sourced destinations are not supported yet"
            )
        })
}

fn integer_in(v: &toml::Value, key: &str, max: u32, what: &str) -> Result<u32, String> {
    v.as_integer()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| (1..=max).contains(n))
        .ok_or_else(|| format!("{what}: `{key}` must be an integer from 1 to {max}, found {v}"))
}

fn port_number(v: &toml::Value, what: &str) -> Result<u16, String> {
    let port = integer_in(v, "port", u32::from(u16::MAX), what)?;
    u16::try_from(port).map_err(|e| format!("{what}: `port`: {e}"))
}

fn positive(v: &toml::Value, key: &str, what: &str) -> Result<f64, String> {
    v.as_float()
        .or_else(|| v.as_integer().map(|n| n as f64))
        .filter(|n| n.is_finite() && *n > 0.0)
        .ok_or_else(|| format!("{what}: `{key}` must be a number above 0, found {v}"))
}

/// One `[[datagram_sender]]` row, from `system.toml` or a written overlay.
pub(crate) fn sender_from_value(
    row: &toml::Value,
    index: usize,
) -> Result<OverlayDatagramSender, String> {
    let at = format!("[[{KEY}]] #{}", index + 1);
    let row = row
        .as_table()
        .ok_or_else(|| format!("{at}: must be a table"))?;
    if let Some(k) = row.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(format!(
            "{at}: unknown key `{k}` (known: {})",
            KEYS.join(", ")
        ));
    }
    let required = |key: &str| {
        row.get(key)
            .ok_or_else(|| format!("{at}: `{key}` is required"))
    };
    let text = |key: &str| -> Result<String, String> {
        let v = required(key)?;
        v.as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("{at}: `{key}` must be a non-empty string, found {v}"))
    };
    let name = text("name")?;
    let node = text("node")?;
    let at = format!("[[{KEY}]] `{name}` of node `{node}`");
    if node.contains('/') {
        return Err(format!(
            "{at}: `node` is the bare node name, without a namespace"
        ));
    }
    let max_payload = integer_in(required("max_payload")?, "max_payload", MAX_PAYLOAD, &at)?;
    let address = address_literal(required("address")?, &at)?;
    let port = port_number(required("port")?, &at)?;
    let max_rate_hz = match (row.get("max_rate_hz"), row.get("period_ms")) {
        (Some(v), None) => positive(v, "max_rate_hz", &at)?,
        (None, Some(v)) => {
            let rate = 1000.0 / positive(v, "period_ms", &at)?;
            if !(rate.is_finite() && rate > 0.0) {
                return Err(format!("{at}: `period_ms` {v} gives no usable rate"));
            }
            rate
        }
        _ => {
            return Err(format!(
                "{at}: state exactly one of `max_rate_hz` and `period_ms`"
            ));
        }
    };
    let send_cost_us = row
        .get("send_cost_us")
        .map(|v| integer_in(v, "send_cost_us", u32::MAX, &at))
        .transpose()?;
    let charged_to = match row.get("charged_to") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .and_then(|a| {
                a.iter()
                    .map(|x| x.as_str().map(str::to_string))
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or_else(|| {
                format!("{at}: `charged_to` must be an array of callback names, found {v}")
            })?,
    };
    Ok(OverlayDatagramSender {
        name,
        node,
        max_payload,
        address,
        port,
        max_rate_hz,
        send_cost_us,
        charged_to,
    })
}

/// Apply `table`'s `datagram.<node>.<name>` overrides, key by key. `at` names
/// the table (`image_defaults`, `image.<id>`).
fn apply_overrides(
    senders: &mut [OverlayDatagramSender],
    table: &toml::Table,
    at: &str,
) -> Result<(), String> {
    let Some(v) = table.get(OVERRIDE_KEY) else {
        return Ok(());
    };
    let shape = || format!("[{at}.{OVERRIDE_KEY}]: expected `[{at}.{OVERRIDE_KEY}.<node>.<name>]`");
    for (node, names) in v.as_table().ok_or_else(shape)? {
        for (name, row) in names.as_table().ok_or_else(shape)? {
            let what = format!("[{at}.{OVERRIDE_KEY}.{node}.{name}]");
            let row = row.as_table().ok_or_else(shape)?;
            let sender = senders
                .iter_mut()
                .find(|s| s.node == *node && s.name == *name)
                .ok_or_else(|| {
                    format!("{what}: system.toml declares no [[{KEY}]] `{name}` for node `{node}`")
                })?;
            for (key, value) in row {
                match key.as_str() {
                    "address" => sender.address = address_literal(value, &what)?,
                    "port" => sender.port = port_number(value, &what)?,
                    other => {
                        return Err(format!(
                            "{what}: `{other}` cannot be overridden; an image changes only \
                             `address` and `port`"
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

/// The senders `system` declares, with the overrides of `image` applied.
///
/// `system` is the whole `system.toml` document. `image` is
/// `(image_defaults, image.<id>)`, an absent table passed empty; `None` reads
/// the declarations alone. `at` names the image's table (`image.<id>`).
pub fn parse_datagram_senders(
    system: &toml::Table,
    image: Option<(&toml::Table, &toml::Table)>,
    at: &str,
) -> Result<Vec<OverlayDatagramSender>, String> {
    let rows = match system.get(KEY) {
        None => &[][..],
        Some(v) => v
            .as_array()
            .ok_or_else(|| format!("`{KEY}` must be an array of tables (`[[{KEY}]]`)"))?,
    };
    let mut senders = Vec::with_capacity(rows.len());
    let mut seen = BTreeSet::new();
    for (i, row) in rows.iter().enumerate() {
        let s = sender_from_value(row, i)?;
        if !seen.insert((s.node.clone(), s.name.clone())) {
            return Err(format!(
                "[[{KEY}]] `{}` is declared twice for node `{}`",
                s.name, s.node
            ));
        }
        senders.push(s);
    }
    if let Some((defaults, own)) = image {
        apply_overrides(&mut senders, defaults, "image_defaults")?;
        apply_overrides(&mut senders, own, at)?;
    }
    Ok(senders)
}

/// Refuse a sender whose `node` is the bare name of no node in `model`,
/// wherever that node is placed: a mistyped name would otherwise leave the
/// output out of every image.
///
/// Pass every declared sender
/// ([`crate::overlay::Overlay::datagram_senders_for_image`]), not the placed
/// ones, and a model that holds the whole system's nodes.
pub fn refuse_unknown_sender_nodes(
    model: &SystemModel,
    senders: &[OverlayDatagramSender],
) -> Result<(), String> {
    let known: BTreeSet<String> = model
        .structure
        .nodes
        .keys()
        .map(|fqn| crate::overlay::split_fqn(fqn).1)
        .collect();
    match senders.iter().find(|s| !known.contains(&s.node)) {
        None => Ok(()),
        Some(s) => Err(format!(
            "[[{KEY}]] `{}` names node `{}`, which the system does not have (nodes: {})",
            s.name,
            s.node,
            known.into_iter().collect::<Vec<_>>().join(", ")
        )),
    }
}

/// The senders whose node this image runs ([`crate::overlay::placed_here`]).
pub fn placed_datagram_senders(
    model: &SystemModel,
    senders: &[OverlayDatagramSender],
) -> Vec<OverlayDatagramSender> {
    senders
        .iter()
        .filter(|s| {
            model.structure.nodes.keys().any(|fqn| {
                crate::overlay::split_fqn(fqn).1 == s.node
                    && crate::overlay::placed_here(model, fqn)
            })
        })
        .cloned()
        .collect()
}

// RFC-0162, the interim rule.
/// Refuse any sender on a safety image: an image that runs a supervised node
/// and has a sender of a node it runs. Every entry road calls this one.
pub fn refuse_datagram_on_safety_image(
    model: &SystemModel,
    senders: &[OverlayDatagramSender],
) -> Result<(), String> {
    let supervised = crate::derive::supervised_nodes(model);
    let safety = model
        .structure
        .nodes
        .keys()
        .any(|fqn| supervised.contains(fqn) && crate::overlay::placed_here(model, fqn));
    if safety && !placed_datagram_senders(model, senders).is_empty() {
        return Err(
            "datagram senders are not yet admitted on a safety image: the per-send \
             timing cost is not analysed"
                .to_string(),
        );
    }
    Ok(())
}

/// The most senders one image can hold (`nros::MAX_DATAGRAM_SENDERS`).
pub const MAX_SENDERS_PER_IMAGE: usize = 8;

/// What a package with no system model says about its senders: its node names
/// come from the component's code, so none can be checked at build time.
pub fn unchecked_node_warnings(senders: &[OverlayDatagramSender]) -> Vec<String> {
    senders
        .iter()
        .map(|s| {
            format!(
                "[[{KEY}]] `{}` names node `{}`, and this package has no system model to \
                 check it against; a node of any other name does not find the sender",
                s.name, s.node
            )
        })
        .collect()
}

/// What an entry road bakes for an image, and what it says while doing so.
#[derive(Debug, Default)]
pub struct ImageSenders {
    /// The senders of the nodes this image runs, in declaration order.
    pub senders: Vec<OverlayDatagramSender>,
    /// A check that could not be made.
    pub warnings: Vec<String>,
    /// Files the answer was read from, beyond the image's own model.
    pub inputs: Vec<PathBuf>,
}

/// The senders `model`'s image installs, refused as every entry road refuses
/// them: a sender whose node no image of the bringup has, a sender on a safety
/// image, and more senders than an image holds.
///
/// `bringup_dir` is where the other images' launches are found. Without it, or
/// when one of their models cannot be read, an unknown node is a warning: the
/// model in hand need not hold the nodes of another image.
pub fn image_datagram_senders(
    bringup_dir: Option<&Path>,
    model: &LoadedModel,
) -> Result<ImageSenders, String> {
    let mut out = ImageSenders::default();
    let declared = model
        .overlay
        .datagram_senders_for_image(model.image.as_deref());
    if declared.is_empty() {
        return Ok(out);
    }
    refuse_senders_of_no_image(bringup_dir, model, declared, &mut out)?;
    out.senders = model.datagram_senders();
    refuse_datagram_on_safety_image(model, &out.senders)?;
    refuse_too_many_senders(&out.senders)?;
    Ok(out)
}

/// Refuse more senders on one image than it can hold.
pub fn refuse_too_many_senders(senders: &[OverlayDatagramSender]) -> Result<(), String> {
    if senders.len() > MAX_SENDERS_PER_IMAGE {
        return Err(format!(
            "{} datagram senders are placed on this image, and an image holds at most \
             {MAX_SENDERS_PER_IMAGE}; remove some, or move their nodes to another image",
            senders.len()
        ));
    }
    Ok(())
}

/// [`refuse_unknown_sender_nodes`] over the nodes of every image's model: an
/// image may resolve a launch that leaves another image's nodes out.
fn refuse_senders_of_no_image(
    bringup_dir: Option<&Path>,
    model: &SystemModel,
    declared: &[OverlayDatagramSender],
    out: &mut ImageSenders,
) -> Result<(), String> {
    let unknown: Vec<OverlayDatagramSender> = declared
        .iter()
        .filter(|s| refuse_unknown_sender_nodes(model, std::slice::from_ref(*s)).is_err())
        .cloned()
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let others = match bringup_dir {
        Some(dir) => image_models(dir, &mut out.inputs),
        None => Err("no bringup directory was given".to_string()),
    };
    let others = match others {
        Ok(others) => others,
        Err(why) => {
            for s in &unknown {
                out.warnings.push(format!(
                    "[[{KEY}]] `{}` names node `{}`, which this image's system does not have; \
                     the other images could not be checked: {why}",
                    s.name, s.node
                ));
            }
            return Ok(());
        }
    };
    let mut all = model.clone();
    for other in others {
        all.structure.nodes.extend(other.structure.nodes);
    }
    for s in &unknown {
        refuse_unknown_sender_nodes(&all, std::slice::from_ref(s))?;
    }
    Ok(())
}

/// The model each `[image.<id>]` of the bringup resolves.
fn image_models(bringup_dir: &Path, inputs: &mut Vec<PathBuf>) -> Result<Vec<SystemModel>, String> {
    let path = bringup_dir.join("system.toml");
    let text = nros_system_include::read_to_string(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let doc: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let table = |v: Option<&toml::Value>| v.and_then(toml::Value::as_table).cloned();
    let defaults = table(doc.get("image_defaults")).unwrap_or_default();
    let images = table(doc.get("image")).unwrap_or_default();
    let mut rels = BTreeSet::new();
    for (id, image) in &images {
        let image = image
            .as_table()
            .ok_or_else(|| format!("[image.{id}] is not a table"))?;
        let launch = image
            .get("launch")
            .or_else(|| defaults.get("launch"))
            .and_then(toml::Value::as_str);
        // `[image_defaults] args`, then the image's own over them.
        let mut args = std::collections::BTreeMap::new();
        for layer in [&defaults, image] {
            for (k, v) in table(layer.get("args")).unwrap_or_default() {
                if let Some(v) = v.as_str() {
                    args.insert(k, v.to_string());
                }
            }
        }
        let args: Vec<(String, String)> = args.into_iter().collect();
        rels.insert(
            crate::model_location::launch_to_model_rel(bringup_dir, launch, &args)
                .map_err(|e| format!("[image.{id}]: {e}"))?,
        );
    }
    let mut models = Vec::with_capacity(rels.len());
    for rel in rels {
        let (model_path, read) = crate::model_location::ensure_model(bringup_dir, &rel)?;
        inputs.extend(read);
        inputs.push(model_path.clone());
        let yaml = std::fs::read_to_string(&model_path)
            .map_err(|e| format!("{}: {e}", model_path.display()))?;
        models.push(
            crate::model_read::from_yaml_str(&yaml)
                .map_err(|e| format!("{}: {e}", model_path.display()))?,
        );
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = r#"
[[datagram_sender]]
name = "panel"
node = "gateway"
max_payload = 512
address = "192.0.2.10"
port = 30501
max_rate_hz = 30.0
"#;

    fn table(text: &str) -> toml::Table {
        toml::from_str(text).unwrap()
    }

    fn parse(text: &str) -> Result<Vec<OverlayDatagramSender>, String> {
        parse_datagram_senders(&table(text), None, "image.x")
    }

    /// Parse with the overrides of `[image.x]` over `[image_defaults]`.
    fn parse_for_x(text: &str) -> Result<Vec<OverlayDatagramSender>, String> {
        let doc = table(text);
        let empty = toml::Table::new();
        let defaults = doc.get("image_defaults").and_then(|v| v.as_table());
        let image = doc
            .get("image")
            .and_then(|v| v.get("x"))
            .and_then(|v| v.as_table());
        parse_datagram_senders(
            &doc,
            Some((defaults.unwrap_or(&empty), image.unwrap_or(&empty))),
            "image.x",
        )
    }

    fn without(key: &str) -> String {
        ONE.lines()
            .filter(|l| !l.starts_with(&format!("{key} =")))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn with(key: &str, value: &str) -> String {
        format!("{}\n{key} = {value}\n", without(key))
    }

    #[test]
    fn a_declaration_is_read() {
        let s = parse(&format!(
            "{ONE}send_cost_us = 40\ncharged_to = [\"on_frame\"]\n"
        ))
        .unwrap();
        assert_eq!(
            s,
            vec![OverlayDatagramSender {
                name: "panel".into(),
                node: "gateway".into(),
                max_payload: 512,
                address: [192, 0, 2, 10],
                port: 30501,
                max_rate_hz: 30.0,
                send_cost_us: Some(40),
                charged_to: vec!["on_frame".into()],
            }]
        );
        let bare = &parse(ONE).unwrap()[0];
        assert_eq!(bare.send_cost_us, None);
        assert!(bare.charged_to.is_empty());
        assert!(parse("[system]\nname = \"s\"\n").unwrap().is_empty());
    }

    #[test]
    fn the_required_keys_are_required() {
        for key in ["name", "node", "max_payload", "address", "port"] {
            let e = parse(&without(key)).unwrap_err();
            assert!(e.contains(&format!("`{key}`")), "{key}: {e}");
        }
    }

    #[test]
    fn the_address_is_an_ipv4_literal() {
        for bad in ["\"panel.local\"", "\"::1\"", "\"$(param host)\"", "5"] {
            let e = parse(&with("address", bad)).unwrap_err();
            assert!(e.contains("IPv4"), "{bad}: {e}");
            assert!(
                e.contains("parameter-sourced destinations are not supported yet"),
                "{bad}: {e}"
            );
        }
    }

    #[test]
    fn max_payload_and_port_are_in_range() {
        for bad in ["0", "65508", "-1", "\"64\""] {
            let e = parse(&with("max_payload", bad)).unwrap_err();
            assert!(e.contains("`max_payload`"), "{bad}: {e}");
        }
        assert_eq!(
            parse(&with("max_payload", "65507")).unwrap()[0].max_payload,
            65_507
        );
        assert_eq!(parse(&with("max_payload", "1")).unwrap()[0].max_payload, 1);
        for bad in ["0", "65536", "\"80\""] {
            let e = parse(&with("port", bad)).unwrap_err();
            assert!(e.contains("`port`"), "{bad}: {e}");
        }
    }

    #[test]
    fn exactly_one_of_max_rate_hz_and_period_ms() {
        let none = parse(&without("max_rate_hz")).unwrap_err();
        assert!(none.contains("exactly one"), "{none}");
        let both = parse(&format!("{ONE}period_ms = 10\n")).unwrap_err();
        assert!(both.contains("exactly one"), "{both}");
        for bad in ["0", "-1.0", "inf", "nan", "\"30\""] {
            let e = parse(&with("max_rate_hz", bad)).unwrap_err();
            assert!(e.contains("`max_rate_hz`"), "{bad}: {e}");
        }
        let period = format!("{}\nperiod_ms = 40\n", without("max_rate_hz"));
        assert_eq!(parse(&period).unwrap()[0].max_rate_hz, 25.0);
        let zero = format!("{}\nperiod_ms = 0\n", without("max_rate_hz"));
        assert!(parse(&zero).unwrap_err().contains("`period_ms`"));
    }

    #[test]
    fn the_optional_keys_are_checked() {
        for bad in ["0", "-3", "1.5"] {
            let e = parse(&with("send_cost_us", bad)).unwrap_err();
            assert!(e.contains("`send_cost_us`"), "{bad}: {e}");
        }
        for bad in ["\"on_frame\"", "[1]"] {
            let e = parse(&with("charged_to", bad)).unwrap_err();
            assert!(e.contains("`charged_to`"), "{bad}: {e}");
        }
        let e = parse(&with("node", "\"/ns/gateway\"")).unwrap_err();
        assert!(e.contains("bare"), "{e}");
    }

    #[test]
    fn node_and_name_are_unique() {
        let e = parse(&format!("{ONE}{ONE}")).unwrap_err();
        assert!(e.contains("twice"), "{e}");
        let other_node = ONE.replace("\"gateway\"", "\"logger\"");
        assert_eq!(parse(&format!("{ONE}{other_node}")).unwrap().len(), 2);
    }

    #[test]
    fn unknown_keys_are_refused() {
        let e = parse(&format!("{ONE}ttl = 1\n")).unwrap_err();
        assert!(e.contains("`ttl`"), "{e}");
        let e = parse("datagram_sender = 3\n").unwrap_err();
        assert!(e.contains("array of tables"), "{e}");
    }

    #[test]
    fn an_image_overrides_address_and_port_key_by_key() {
        let text = format!(
            "{ONE}\n\
             [image_defaults.datagram.gateway.panel]\n\
             address = \"192.0.2.20\"\nport = 40000\n\
             [image.x.datagram.gateway.panel]\nport = 40001\n"
        );
        let s = &parse_for_x(&text).unwrap()[0];
        assert_eq!((s.address, s.port), ([192, 0, 2, 20], 40001));
        assert_eq!(s.max_payload, 512);
        // No image named: the declaration as written.
        assert_eq!(parse(&text).unwrap()[0].port, 30501);
    }

    #[test]
    fn an_override_is_checked() {
        for (table_name, body, want) in [
            ("gateway.other", "port = 1", "declares no"),
            ("other.panel", "port = 1", "declares no"),
            ("gateway.panel", "max_payload = 1", "`max_payload`"),
            ("gateway.panel", "address = \"host\"", "IPv4"),
            ("gateway.panel", "port = 0", "`port`"),
        ] {
            for at in ["image_defaults", "image.x"] {
                let e = parse_for_x(&format!("{ONE}\n[{at}.datagram.{table_name}]\n{body}\n"))
                    .unwrap_err();
                assert!(e.contains(want), "{at} {table_name}: {e}");
                assert!(e.contains(&format!("[{at}.datagram")), "{e}");
            }
        }
        let e = parse_for_x(&format!("{ONE}\n[image.x]\ndatagram = 1\n")).unwrap_err();
        assert!(e.contains("datagram"), "{e}");
    }

    fn model(yaml: &str) -> SystemModel {
        SystemModel::from_yaml_str(yaml).unwrap()
    }

    const NODES: &str = r#"
meta: {version: 1}
structure:
  nodes:
    /ns/gateway: {scope: "0"}
    /logger: {scope: "0"}
"#;

    const PLACED_ELSEWHERE: &str = r#"
execution:
  deploy:
    /logger: {target: other}
"#;

    const SUPERVISED_GATEWAY: &str = r#"
contracts:
  node_paths:
    /ns/gateway/p: {output: [], max_latency_ms: 10.0, supervise: {route_deadline_ms: 30.0, reaction: r, mechanism: timer}}
"#;

    const SUPERVISED_ABSENT: &str = r#"
contracts:
  node_paths:
    /elsewhere/p: {output: [], max_latency_ms: 10.0, supervise: {route_deadline_ms: 30.0, reaction: r, mechanism: timer}}
"#;

    #[test]
    fn a_sender_of_a_node_not_placed_here_is_not_emitted() {
        let senders = parse(ONE).unwrap();
        let here = model(NODES);
        assert_eq!(placed_datagram_senders(&here, &senders), senders);
        let away = model(&format!("{NODES}{PLACED_ELSEWHERE}"));
        assert!(placed_datagram_senders(&away, &senders).is_empty());
    }

    #[test]
    fn a_sender_of_an_unknown_node_is_refused() {
        let here = model(NODES);
        let typo = parse(&ONE.replace("\"gateway\"", "\"gatway\"")).unwrap();
        let e = refuse_unknown_sender_nodes(&here, &typo).unwrap_err();
        assert!(e.contains("`panel`") && e.contains("`gatway`"), "{e}");
        assert!(e.contains("gateway, logger"), "{e}");
        refuse_unknown_sender_nodes(&here, &parse(ONE).unwrap()).unwrap();
        refuse_unknown_sender_nodes(&here, &[]).unwrap();
        // A node placed elsewhere is known: its sender is left out, not refused.
        let away = model(&format!("{NODES}{PLACED_ELSEWHERE}"));
        refuse_unknown_sender_nodes(&away, &parse(ONE).unwrap()).unwrap();
    }

    #[test]
    fn a_safety_image_refuses_a_sender() {
        let senders = parse(ONE).unwrap();
        let safe = model(&format!("{NODES}{SUPERVISED_GATEWAY}"));
        assert_eq!(
            refuse_datagram_on_safety_image(&safe, &senders).unwrap_err(),
            "datagram senders are not yet admitted on a safety image: the per-send \
             timing cost is not analysed"
        );
        refuse_datagram_on_safety_image(&safe, &[]).unwrap();
        refuse_datagram_on_safety_image(&model(NODES), &senders).unwrap();
        // The supervised node is not one this image runs.
        let other = model(&format!("{NODES}{SUPERVISED_ABSENT}"));
        refuse_datagram_on_safety_image(&other, &senders).unwrap();
        // A safety image whose only sender belongs to a node placed elsewhere
        // declares none.
        let away = model(&format!("{NODES}{PLACED_ELSEWHERE}{SUPERVISED_GATEWAY}"));
        refuse_datagram_on_safety_image(&away, &senders).unwrap();
    }

    /// A bringup of two images over two launches: `a` runs `gateway`, `b` runs
    /// `logger`. Each model is already built, under `config/`.
    fn two_launches(system_extra: &str) -> (crate::test_scratch::Scratch, PathBuf) {
        let tmp = crate::test_scratch::Scratch::new("datagram");
        let dir = tmp.join("bringup");
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::create_dir_all(dir.join("launch")).unwrap();
        std::fs::write(
            dir.join("system.toml"),
            format!(
                "[system]\nname = \"s\"\n[image.a]\nboard = \"linux\"\n\
                 [image.b]\nboard = \"linux\"\nlaunch = \"b.launch.xml\"\n{system_extra}"
            ),
        )
        .unwrap();
        for (file, node) in [("system_model.yaml", "gateway"), ("b_model.yaml", "logger")] {
            let mut m = SystemModel::default();
            m.structure
                .nodes
                .insert(format!("/{node}"), Default::default());
            std::fs::write(
                dir.join("config").join(file),
                serde_yaml_ng::to_string(&m).unwrap(),
            )
            .unwrap();
        }
        (tmp, dir)
    }

    fn sender(name: &str, node: &str) -> String {
        format!(
            "[[datagram_sender]]\nname = \"{name}\"\nnode = \"{node}\"\nmax_payload = 8\n\
             address = \"192.0.2.1\"\nport = 1\nmax_rate_hz = 1.0\n"
        )
    }

    fn load(dir: &Path, file: &str, image: &str) -> LoadedModel {
        let path = dir.join("config").join(file);
        let model =
            crate::model_read::from_yaml_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let overlay = crate::overlay::Overlay::from_system_toml_str(
            &std::fs::read_to_string(dir.join("system.toml")).unwrap(),
            &dir.join("system.toml"),
        )
        .unwrap();
        LoadedModel {
            model,
            overlay,
            image: Some(image.into()),
        }
    }

    #[test]
    fn a_leaf_without_a_model_is_told_its_node_names_are_unchecked() {
        let senders = parse(&ONE.replace("\"gateway\"", "\"gatway\"")).unwrap();
        let got = unchecked_node_warnings(&senders);
        assert_eq!(got.len(), 1);
        assert!(got[0].contains("`panel`"), "{}", got[0]);
        assert!(got[0].contains("`gatway`"), "{}", got[0]);
        assert!(unchecked_node_warnings(&[]).is_empty());
    }

    #[test]
    fn a_node_of_another_images_launch_is_not_refused() {
        let (_tmp, dir) = two_launches(&format!(
            "{}{}",
            sender("p", "gateway"),
            sender("l", "logger")
        ));
        let model = load(&dir, "system_model.yaml", "a");
        let got = image_datagram_senders(Some(&dir), &model).unwrap();
        assert_eq!(got.senders.len(), 1);
        assert_eq!(got.senders[0].name, "p");
        assert!(got.warnings.is_empty(), "{:?}", got.warnings);
        assert!(!got.inputs.is_empty());
    }

    #[test]
    fn a_node_of_no_image_is_refused() {
        let (_tmp, dir) = two_launches(&sender("p", "gatway"));
        let model = load(&dir, "system_model.yaml", "a");
        let e = image_datagram_senders(Some(&dir), &model).unwrap_err();
        assert!(e.contains("`gatway`") && e.contains("logger"), "{e}");
    }

    #[test]
    fn an_unloadable_image_warns_instead_of_refusing() {
        let (_tmp, dir) = two_launches(&sender("p", "gatway"));
        std::fs::remove_file(dir.join("config/b_model.yaml")).unwrap();
        let model = load(&dir, "system_model.yaml", "a");
        let got = image_datagram_senders(Some(&dir), &model).unwrap();
        assert_eq!(got.warnings.len(), 1);
        assert!(got.warnings[0].contains("gatway"), "{:?}", got.warnings);
        let none = image_datagram_senders(None, &model).unwrap();
        assert_eq!(none.warnings.len(), 1);
    }

    #[test]
    fn an_image_holds_at_most_eight_senders() {
        let many = |n: usize| {
            (0..n)
                .map(|i| sender(&format!("s{i}"), "gateway"))
                .collect::<String>()
        };
        let (_tmp, dir) = two_launches(&many(8));
        let model = load(&dir, "system_model.yaml", "a");
        assert_eq!(
            image_datagram_senders(Some(&dir), &model)
                .unwrap()
                .senders
                .len(),
            8
        );
        let (_tmp, dir) = two_launches(&many(9));
        let model = load(&dir, "system_model.yaml", "a");
        let e = image_datagram_senders(Some(&dir), &model).unwrap_err();
        assert!(e.contains('9') && e.contains('8'), "{e}");
    }
}

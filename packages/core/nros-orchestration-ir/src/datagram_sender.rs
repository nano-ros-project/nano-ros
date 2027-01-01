// RFC-0162 D1.
//! `[[datagram_sender]]`: a declared, send-only UDP output of a node.
//!
//! It is a nano-ros build fact with no Linux ROS 2 meaning, so it is declared
//! in `system.toml` and travels in the overlay, never in the SystemModel. This
//! module is the one parser of the table; the overlay, the leaf reader and the
//! CLI's strict schema all go through its types.

use std::{collections::BTreeSet, net::Ipv4Addr};

use ros_launch_manifest_model::SystemModel;
use serde::{Deserialize, Serialize};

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
}

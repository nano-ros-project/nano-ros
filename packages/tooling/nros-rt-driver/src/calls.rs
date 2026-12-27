//! The call checks every road makes once it knows the image's levels (RFC-0108
//! D8.3, RFC-0151 D6).
//!
//! A blocking call whose server cannot run before the client, an async client
//! with no timeout, and a call the rule cannot judge. Here too, since it is
//! levelled by the same `[lints]` table and safety profile: a fault reaction
//! whose hop is not bounded (`rt-profile-reaction`, the analysable profile). The levels they judge are
//! the sched task table the road bakes, which exists only once the road has
//! applied the derived or the authored schedule, so the road builds the
//! [`ImageLevels`] and calls [`check_calls`] with them; it prints the result
//! through the same [`crate::Report`] as [`crate::compile`]'s.

// GitHub #6326 -- RFC-0151 M1: no uncoded refusal reaches a user.

use nros_orchestration_ir::{
    blocking_calls::{self, ImageLevels},
    fault_reaction,
    ros_launch_manifest_model::SystemModel,
};

use crate::{Checked, Diag, Diagnostic, Options, SAFETY_DENY};

/// Run the call checks on `model` over `levels`. The image's `[lints]` table
/// (`opts`) levels the two lints, after the safety profile on an image that
/// supervises a deadline; the blocking-call refusal is a hard error no table
/// lowers.
#[must_use]
pub fn check_calls(model: &SystemModel, levels: &ImageLevels, opts: &Options) -> Checked {
    let safety = !nros_orchestration_ir::derive::supervised_nodes(model).is_empty();
    let deny: &[&str] = if safety { SAFETY_DENY } else { &[] };
    let table = opts.rows();
    let coded = |diag: Diag, subject: &str, message: String| {
        Diagnostic::leveled(diag, &table, deny, subject.to_string(), message, None)
    };
    let (refused, reports) = match blocking_calls::check_model(model, levels) {
        Ok(reports) => (Vec::new(), reports),
        Err(e) => (e.refused, Vec::new()),
    };
    let mut diagnostics: Vec<Diagnostic> = refused
        .iter()
        .map(|f| coded(Diag::RtCallUnanswerable, &f.client, f.render()))
        .collect();
    diagnostics.extend(
        reports
            .iter()
            .map(|f| coded(Diag::RtCallUnjudged, &f.client, f.render())),
    );
    diagnostics.extend(
        blocking_calls::unbounded_calls(model, levels)
            .iter()
            .map(|f| coded(Diag::RtCallUnbounded, &f.client, f.render())),
    );
    // GitHub #7291 -- a reaction whose hop is unknown and whose floor fits
    // `within`: nothing shows it holds (rlm owner's ruling on #7295). A floor
    // over `within` is a refusal of `check_contract`'s, not this.
    diagnostics.extend(
        fault_reaction::reaction_hops(model)
            .iter()
            .filter(|h| h.within_ms.is_some() && !h.exceeds_within())
            .filter_map(|h| {
                let why = h.unknown()?;
                Some(coded(
                    Diag::RtProfileReaction,
                    &h.endpoint,
                    format!("{h}; {why}"),
                ))
            }),
    );
    Checked {
        safety,
        diagnostics,
    }
}

/// The image's level for `e2e-plain-subscription` (NROS-0067), lowered to
/// what a generated companion table states per row: the image's `[lints]` row
/// first, then the safety profile (deny on an image that supervises a
/// deadline), then the lint's default (warn). The road applies it to every row
/// no subscriber requires ([`nros_orchestration_ir::e2e_companion::apply_plain_level`]).
// GitHub #7556 follow-up (manager ruling 2026-12-23).
#[must_use]
pub fn plain_subscription_level(
    model: &SystemModel,
    opts: &Options,
) -> nros_orchestration_ir::e2e_companion::PlainLevel {
    let safety = !nros_orchestration_ir::derive::supervised_nodes(model).is_empty();
    plain_subscription_level_for(safety, opts)
}

/// GitHub #7888 -- whether the image refuses a publish from a thread no sched
/// task declared, after the first pass: `rt-tx-overflow` at `deny` (a safety
/// image's level, or the image's `[lints]`). No build sees a thread a program
/// spawns, so the image enforces this at run time.
#[must_use]
pub fn tx_overflow_denied(model: &SystemModel, opts: &Options) -> bool {
    let safety = !nros_orchestration_ir::derive::supervised_nodes(model).is_empty();
    tx_overflow_denied_for(safety, opts)
}

/// [`tx_overflow_denied`] for a road that already knows whether the image is
/// a safety image.
#[must_use]
pub fn tx_overflow_denied_for(safety: bool, opts: &Options) -> bool {
    let deny: &[&str] = if safety { SAFETY_DENY } else { &[] };
    nros_diagnostic_codes::level(Diag::RtTxOverflow.entry(), &opts.rows(), deny).is_error()
}

/// GitHub #7888 (manager ruling 2026-12-27, option (b)) -- whether the image
/// EXPLICITLY accepts a publish from an undeclared thread: its own
/// `rt-tx-overflow` row lowers a lint that its profile (a safety image, or a
/// denied analysable group) would otherwise deny. Only such an image records
/// the overflow path as a nested lock, so it cannot be certified; at the
/// default warning nothing changes but the stated premise.
#[must_use]
pub fn tx_overflow_accepted(safety: bool, opts: &Options) -> bool {
    // Strict: a safety image, or one that denies the analysable group. Under
    // a strict profile the lint is denied unless a row lowered it.
    let group_denied = opts
        .lints
        .iter()
        .any(|r| r.name == nros_diagnostic_codes::ANALYSABLE.name && r.level.is_error());
    (safety || group_denied) && !tx_overflow_denied_for(safety, opts)
}

/// [`plain_subscription_level`] for a road that already knows whether the
/// image is a safety image (it supervises a deadline).
#[must_use]
pub fn plain_subscription_level_for(
    safety: bool,
    opts: &Options,
) -> nros_orchestration_ir::e2e_companion::PlainLevel {
    use nros_orchestration_ir::e2e_companion::PlainLevel;
    let deny: &[&str] = if safety { SAFETY_DENY } else { &[] };
    match nros_diagnostic_codes::level(Diag::E2ePlainSubscription.entry(), &opts.rows(), deny) {
        crate::Level::Allow => PlainLevel::Allow,
        crate::Level::Warn => PlainLevel::Warn,
        crate::Level::Deny | crate::Level::Forbid => PlainLevel::Deny,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Level;

    /// GitHub #7556 follow-up -- a plain image warns, a safety image denies,
    /// and the image's own `[lints]` row wins over both.
    #[test]
    fn a_plain_subscription_is_warned_on_a_plain_image_and_denied_on_a_safety_one() {
        use nros_orchestration_ir::e2e_companion::PlainLevel;
        let none = Options::default();
        assert_eq!(
            plain_subscription_level(&model("", false), &none),
            PlainLevel::Warn
        );
        assert_eq!(
            plain_subscription_level(&model("", true), &none),
            PlainLevel::Deny
        );
        // GitHub #7966: on a safety image the row applies only with a reason.
        assert_eq!(
            plain_subscription_level(
                &model("", true),
                &lints("e2e-plain-subscription", Level::Warn)
            ),
            PlainLevel::Deny
        );
        assert_eq!(
            plain_subscription_level(
                &model("", true),
                &reasoned("e2e-plain-subscription", Level::Warn)
            ),
            PlainLevel::Warn
        );
        assert_eq!(
            plain_subscription_level(
                &model("", false),
                &lints("e2e-plain-subscription", Level::Allow)
            ),
            PlainLevel::Allow
        );
    }

    /// `/c` calls `/add`, served by `/srv`, with the client contract
    /// `client`; `supervised` adds a `supervise:` path on `/c`.
    fn model(client: &str, supervised: bool) -> SystemModel {
        let supervise = if supervised {
            "      supervise:\n        route_deadline_ms: 30.0\n        reaction: /c/beat\n        \
             mechanism: timer\n"
        } else {
            ""
        };
        SystemModel::from_yaml_str(&format!(
            "meta:\n  version: 1\nstructure:\n  scopes:\n    /: {{}}\n  nodes:\n    /c:\n      \
             scope: /\n      pkg: p\n      exec: c\n    /srv:\n      scope: /\n      pkg: p\n      \
             exec: srv\n  services:\n    /add:\n      type: x/srv/Add\n      server: [/srv/add]\n      \
             client: [/c/add]\nexecution: {{}}\ncontracts:\n  node_paths:\n    /c/beat:\n      \
             output: [/c/add]\n{supervise}  cli_endpoints:\n    /c/add:\n{client}"
        ))
        .expect("the fixture parses")
    }

    /// Both nodes on one level.
    fn one_level() -> ImageLevels {
        ImageLevels::one_level(["c", "srv"])
    }

    fn codes(c: &Checked) -> Vec<(Diag, Level)> {
        c.diagnostics.iter().map(|d| (d.diag, d.level)).collect()
    }

    fn lints(row: &str, level: Level) -> Options {
        Options {
            lints: vec![crate::LintRow::plain(row, level)],
            ..Options::default()
        }
    }

    /// `row` at `level` with a reason, the form a safety image lowers a
    /// safety refusal in (GitHub #7966).
    fn reasoned(row: &str, level: Level) -> Options {
        Options {
            lints: vec![crate::LintRow {
                reason: Some("the board's watchdog bounds it (HAZ-1)".into()),
                ..crate::LintRow::plain(row, level)
            }],
            ..Options::default()
        }
    }

    /// A blocking call to the client's own level is a hard error, coded, on a
    /// plain image too; the road's report stops on it naming the client.
    #[test]
    fn a_blocking_call_to_the_clients_own_level_is_a_hard_error() {
        let c = check_calls(
            &model("      call: blocking\n", false),
            &one_level(),
            &Options::default(),
        );
        assert_eq!(codes(&c), [(Diag::RtCallUnanswerable, Level::Forbid)]);
        let why = c.report("codegen entry").error.expect("it stops");
        assert!(
            why.contains("NROS-0058") && why.contains("`/c/add` calls `/srv/add`"),
            "{why}"
        );
    }

    /// An async client with no timeout warns on a plain image and stops a
    /// safety image, where the image's own `[lints]` row accepts it; a stated
    /// timeout clears it on both.
    #[test]
    fn an_async_client_without_a_timeout_warns_and_stops_a_safety_image() {
        let open = "      call: async\n";
        let plain = check_calls(&model(open, false), &one_level(), &Options::default());
        assert_eq!(codes(&plain), [(Diag::RtCallUnbounded, Level::Warn)]);
        assert_eq!(plain.report("r").error, None);

        let safety = check_calls(&model(open, true), &one_level(), &Options::default());
        assert_eq!(codes(&safety), [(Diag::RtCallUnbounded, Level::Deny)]);
        let why = safety.report("r").error.expect("a safety image stops");
        assert!(
            why.contains("NROS-0059")
                && why.contains("rt-call-unbounded = { level = \"warn\", reason = "),
            "{why}"
        );
        let unreasoned = check_calls(
            &model(open, true),
            &one_level(),
            &lints("rt-call-unbounded", Level::Warn),
        );
        let why = unreasoned
            .report("r")
            .error
            .expect("no reason, still stopped");
        assert!(why.contains("gives no reason"), "{why}");
        let accepted = check_calls(
            &model(open, true),
            &one_level(),
            &reasoned("rt-call-unbounded", Level::Warn),
        );
        assert_eq!(accepted.report("r").error, None);

        let bounded = "      call: async\n      timeout_ms: 500.0\n";
        for supervised in [false, true] {
            let c = check_calls(
                &model(bounded, supervised),
                &one_level(),
                &Options::default(),
            );
            assert_eq!(codes(&c), []);
        }
    }

    /// `/c/x`'s fault reaction is `/c/tick`, a 10 Hz timer path with
    /// `max_latency` 5 ms and `within` 500 ms; `jitter` states its release
    /// jitter or leaves it unstated, and `supervised` adds a `supervise:` path.
    fn reaction_model(jitter: Option<f64>, supervised: bool) -> SystemModel {
        let supervise = if supervised {
            "      supervise:\n        route_deadline_ms: 30.0\n        reaction: /c/beat\n        \
             mechanism: timer\n"
        } else {
            ""
        };
        let jitter = jitter.map_or(String::new(), |j| format!("      timer_jitter_ms: {j}\n"));
        SystemModel::from_yaml_str(&format!(
            "meta:\n  version: 1\nstructure:\n  scopes:\n    /: {{}}\n  nodes:\n    /c:\n      \
             scope: /\n      pkg: p\n      exec: c\nexecution: {{}}\ncontracts:\n  sub_endpoints:\n    \
             /c/x:\n      max_outage_ms: 200.0\n      on_violation:\n        on: [omission]\n        \
             reaction: /c/tick\n        within_ms: 500.0\n  node_paths:\n    /c/beat:\n      \
             output: [/c/y]\n{supervise}    /c/tick:\n      output: [/c/y]\n      trigger:\n        \
             kind: timer\n        value:\n          rate_hz: 10.0\n{jitter}      max_latency_ms: 5.0\n"
        ))
        .expect("the fixture parses")
    }

    /// GitHub #7291 -- a fault reaction whose hop is not bounded (an unstated
    /// jitter, its floor 105 ms within 500 ms) warns on a plain image, stops a
    /// safety image unless its `[lints]` accepts it, and a stated jitter clears
    /// it on both.
    #[test]
    fn an_unbounded_reaction_hop_warns_and_stops_a_safety_image() {
        let plain = check_calls(
            &reaction_model(None, false),
            &one_level(),
            &Options::default(),
        );
        assert_eq!(codes(&plain), [(Diag::RtProfileReaction, Level::Warn)]);
        assert!(
            plain.diagnostics[0]
                .message
                .contains("at least 105.00 ms, from the period and max_latency; jitter unstated"),
            "{}",
            plain.diagnostics[0].message
        );
        assert_eq!(plain.report("r").error, None);

        let safety = check_calls(
            &reaction_model(None, true),
            &one_level(),
            &Options::default(),
        );
        assert_eq!(codes(&safety), [(Diag::RtProfileReaction, Level::Deny)]);
        let why = safety.report("r").error.expect("a safety image stops");
        assert!(why.contains("NROS-0068"), "{why}");
        for row in ["rt-profile-reaction", "nros::analysable"] {
            let raw =
                crate::raw_lints(&[(row, "warn|the reaction is bounded by the board's watchdog")]);
            let opts = Options {
                lints: crate::lint_table(&raw, "system.toml").expect("a known row"),
                ..Options::default()
            };
            let accepted = check_calls(&reaction_model(None, true), &one_level(), &opts);
            assert_eq!(accepted.report("r").error, None, "{row}");
        }

        for supervised in [false, true] {
            let c = check_calls(
                &reaction_model(Some(0.5), supervised),
                &one_level(),
                &Options::default(),
            );
            assert_eq!(codes(&c), []);
        }
    }

    /// A client that states no `call:` to a server it cannot wait for is a
    /// warning the build goes on past, safety image included.
    #[test]
    fn an_unstated_call_is_a_warning() {
        for supervised in [false, true] {
            let c = check_calls(
                &model("      timeout_ms: 500.0\n", supervised),
                &one_level(),
                &Options::default(),
            );
            assert_eq!(codes(&c), [(Diag::RtCallUnjudged, Level::Warn)]);
            assert_eq!(c.report("r").error, None);
        }
    }

    /// GitHub #7888 -- a publish from an undeclared thread after the first
    /// pass is refused on a safety image (unless its `[lints]` accepts it), or
    /// where the analysable group or the lint is denied; warned elsewhere.
    #[test]
    fn a_safety_image_refuses_a_publish_from_an_undeclared_thread() {
        // `level|reason`: a row lowering a safety refusal states why.
        let opts = |row: &str, level: &str| Options {
            lints: crate::lint_table(&crate::raw_lints(&[(row, level)]), "system.toml")
                .expect("a known row"),
            ..Options::default()
        };
        assert!(!tx_overflow_denied(
            &reaction_model(None, false),
            &Options::default()
        ));
        assert!(tx_overflow_denied(
            &reaction_model(None, true),
            &Options::default()
        ));
        assert!(!tx_overflow_denied(
            &reaction_model(None, true),
            &opts(
                "rt-tx-overflow",
                "warn|the image publishes from a host thread"
            )
        ));
        // GitHub #7966 -- without a reason the row lowers nothing.
        assert!(tx_overflow_denied(
            &reaction_model(None, true),
            &opts("rt-tx-overflow", "warn")
        ));
        for row in ["rt-tx-overflow", "nros::analysable"] {
            assert!(
                tx_overflow_denied(&reaction_model(None, false), &opts(row, "deny")),
                "{row}"
            );
        }
    }

    /// GitHub #7888, option (b) -- only an image whose OWN row lowers a lint
    /// its profile would deny accepts the overflow path; the default warning
    /// and a denied lint accept nothing.
    #[test]
    fn only_an_explicit_row_against_a_strict_profile_accepts_the_overflow() {
        // `level|reason`: a row lowering a safety refusal states why.
        let opts = |rows: &[(&str, &str)]| Options {
            lints: crate::lint_table(&crate::raw_lints(rows), "system.toml").expect("known rows"),
            ..Options::default()
        };
        // The default: a warning, nothing accepted.
        assert!(!tx_overflow_accepted(false, &opts(&[])));
        // A plain image's own row against no strict profile: nothing to lower.
        assert!(!tx_overflow_accepted(
            false,
            &opts(&[("rt-tx-overflow", "warn")])
        ));
        // A safety image that lowers it with a reason, or an analysable-denied
        // image that lowers it.
        assert!(tx_overflow_accepted(
            true,
            &opts(&[(
                "rt-tx-overflow",
                "warn|the image publishes from a host thread"
            )])
        ));
        // GitHub #7966 -- a safety image's row with no reason lowers nothing,
        // so the overflow stays refused and there is nothing to record.
        assert!(!tx_overflow_accepted(
            true,
            &opts(&[("rt-tx-overflow", "warn")])
        ));
        assert!(tx_overflow_accepted(
            false,
            &opts(&[("nros::analysable", "deny"), ("rt-tx-overflow", "allow")])
        ));
        // Denied: refused at run time, so no overflow happens to record.
        assert!(!tx_overflow_accepted(true, &opts(&[])));
    }

    /// GitHub #7888 with #7966 -- the nested `nros.tx_overflow` lock is in
    /// the facts the analysis reads only when a safety image's row lowers
    /// `rt-tx-overflow` WITH a reason; a row with no reason lowers nothing,
    /// so the publish stays refused and no lock is recorded.
    #[test]
    fn the_overflow_lock_is_recorded_only_for_a_reasoned_lowering() {
        let has_lock = |rows: &[(&str, &str)]| {
            let opts = Options {
                lints: crate::lint_table(&crate::raw_lints(rows), "system.toml")
                    .expect("known rows"),
                ..Options::default()
            };
            crate::analysed_facts(true, &opts, &crate::ImageFacts::default())
                .rmw_locks
                .as_ref()
                .is_some_and(|l| l.iter().any(|f| f.name == "nros.tx_overflow"))
        };
        assert!(!has_lock(&[]), "a safety image refuses: nothing to record");
        assert!(
            !has_lock(&[("rt-tx-overflow", "warn")]),
            "an unreasoned row lowers nothing, so no nros.tx_overflow lock"
        );
        assert!(
            has_lock(&[(
                "rt-tx-overflow",
                "warn|the image publishes from a host thread"
            )]),
            "a reasoned row accepts the overflow, recorded as the nested lock"
        );
    }
}

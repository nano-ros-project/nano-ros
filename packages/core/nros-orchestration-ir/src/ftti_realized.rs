//! A hazard's FTTI checked with the latencies this image REALIZES.
//!
//! [`crate::ftti_budget`] judges a hazard on its declared terms: the monitor's
//! window for detection, and the reaction path's `max_latency_ms` plus its
//! release wait. This module re-totals each level of the same budget with the
//! terms the realized level and the response-time analysis (`rta`) give:
//!
//! ```text
//! detection = L + R_take + W + R_mon        (g, the wake granularity, is inside R_mon)
//! level     = detection + waited + release + R_κ + settle
//! ```
//!
//! Every term is returned with its source ([`Fact`]), so a view (`nros rt why`)
//! prints the same breakdown the check judged. A term with no bound is never
//! replaced by a guess: an unstated fact is [`Fact::Unstated`] (a premise, with
//! the dimension that names where it is stated), and a verdict with no bound
//! is [`Fact::Unbounded`]. A level with either is not judged.
//!
//! The judging itself is rlm's (`ros_launch_manifest_derive::levels`), the
//! same call [`crate::ftti_budget`] makes, so the realized binding row is
//! chosen by the same rule as the declared one.

// RFC-0150 S8.R5r, RFC-0151 D8; #6311.

use std::collections::BTreeSet;

use ros_launch_manifest_derive::levels::{self, Judgement, Row};
use ros_launch_manifest_model::LevelRole;
// GitHub #7164 -- the realized-FTTI arithmetic lives once, in play_launch's
// rt-engine: the terms, the detection and level totals, the first detector to
// fire, what a level waits for the dwelling levels above. This module keeps
// what is nano-ros's own: the Inputs and the fill code that reads them.
pub use ros_launch_rt_engine::ftti::{Detection, Fact, RealizedFtti, RealizedLevel, Role};

use crate::{
    callback_record::CallbackRecord,
    ftti_budget::{Detector, HazardBudget},
    levels::LevelPlan,
    rta::{CoreVerdicts, Outcome, Overheads, Verdict},
};

/// rlm's judging (`ros_launch_manifest_derive::levels`), the same call
/// [`crate::ftti_budget`] makes, over a realized budget's level totals.
pub trait Judged {
    /// Every judged (level, deadline) pair, by rlm's rule; each `row`
    /// indexes `levels`. A level with an unbounded term has no row.
    fn judgements(&self) -> Vec<Judgement>;
    /// The judged pairs the realized image provably misses.
    fn misses(&self) -> Vec<Judgement>;
}

impl Judged for RealizedFtti {
    fn judgements(&self) -> Vec<Judgement> {
        let (rows, at): (Vec<Row>, Vec<usize>) = self
            .totals_ms()
            .into_iter()
            .map(|(i, total_ms)| {
                let l = &self.levels[i];
                (
                    Row {
                        level: l.level.clone(),
                        role: match l.role {
                            Role::Level => levels::Role::Level,
                            Role::Dwell => levels::Role::Dwell,
                            Role::Mrc => levels::Role::Mrc,
                        },
                        total_ms,
                        within_ms: l.within_ms,
                    },
                    i,
                )
            })
            .unzip();
        levels::judgements(&rows, self.ftti_ms)
            .into_iter()
            .map(|mut j| {
                j.row = at[j.row];
                j
            })
            .collect()
    }

    fn misses(&self) -> Vec<Judgement> {
        self.judgements()
            .into_iter()
            .filter(|j| j.total_ms > j.deadline_ms + 1e-9)
            .collect()
    }
}

/// What the realization reads besides the declared budget.
pub struct Inputs<'a> {
    /// M1's carries relation: `(callback, "<node>/<path>")`.
    pub carries: &'a BTreeSet<(String, String)>,
    pub records: &'a [CallbackRecord],
    /// The `rta` pass's verdicts, one entry per core.
    pub verdicts: &'a [CoreVerdicts],
    /// The dispatch level's plans, one per core.
    pub plans: &'a [LevelPlan],
    pub kernel_budget: bool,
    pub arrival_waits_a_pass: Option<bool>,
    // GitHub #7573.
    /// How the executor detects a missed QoS deadline; `None` when nobody
    /// states it.
    pub deadline_detection: Option<crate::image_facts::DeadlineDetection>,
    pub overheads: &'a Overheads,
    /// How far each core reaches past itself ([`crate::cores::CoreSpan`]).
    pub span: crate::cores::CoreSpan,
    /// The locks and tasks the image's RMW states; each unstated part is a
    /// gap.
    pub rmw: crate::rta::RmwFacts<'a>,
    /// What each node's code set on its executor; a level nobody states is a
    /// gap ([`crate::rta::apply_executor_facts`]).
    pub executors: Option<&'a crate::rta::ExecutorFacts>,
    /// The cost of each node's pass-tail pieces ([`crate::rta::tail_pieces`]).
    pub tail: &'a [crate::rta::TailPiece],
    /// The contract monitors' reaction hook ([`crate::rta::reaction_hook`]).
    pub reaction_hook: &'a crate::rta::ReactionHook,
    /// The offset each stamped topic the image judges carries
    /// ([`crate::clock_offset::stamp_crossings`]). A topic with no row is
    /// unstated, never one clock.
    pub clock_offsets: &'a [crate::clock_offset::StampCrossing],
    // GitHub #8074.
    /// What the target states for charging a silence's or a QoS deadline's
    /// detection: its clock's drift and granularity give the monitor's clock
    /// error, from the model's `meta.silence` ([`crate::ftti_budget::silence_facts`]).
    pub silence: ros_launch_manifest_types::consequence::SilenceFacts,
    // #6597.
    /// Each guard hop's delay bound (`hop-bounds`): the `L` term.
    pub hops: &'a [crate::guard_hops::ResolvedHop],
}

impl Inputs<'_> {
    fn verdict(&self, callback: &str) -> Option<&Verdict> {
        self.verdicts
            .iter()
            .flat_map(|c| &c.verdicts)
            .find(|v| v.callback == callback)
    }

    // RFC-0150 S8.R5r's abstain list.
    /// A callback's bound, µs, from its verdict: only a met hard deadline
    /// bounds it here.
    fn bounded(&self, callback: &str) -> Fact {
        match self.verdict(callback).map(|v| &v.outcome) {
            Some(Outcome::Meets { r_us }) => {
                Fact::known(*r_us, format!("S7's response time of `{callback}`"))
            }
            Some(Outcome::Misses { why, .. }) => Fact::Unbounded {
                subject: callback.to_string(),
                why: format!("its verdict is a miss: {why}"),
            },
            Some(Outcome::MeetsWeaklyHard { .. }) => Fact::Unbounded {
                subject: callback.to_string(),
                why: "its verdict tolerates misses, which bounds no hazard".to_string(),
            },
            Some(o @ (Outcome::Unbounded { .. } | Outcome::Refused { .. })) => Fact::Unbounded {
                subject: callback.to_string(),
                why: format!(
                    "its verdict gives no bound: {}",
                    o.no_bound().unwrap_or_default()
                ),
            },
            None => Fact::Unbounded {
                subject: callback.to_string(),
                why: "the response-time analysis gave it no verdict".to_string(),
            },
        }
    }
}

fn node_of<'r>(records: &'r [CallbackRecord], endpoint: &'r str) -> &'r str {
    records
        .iter()
        .find(|r| r.callback == endpoint)
        .map(|r| r.node.as_str())
        .unwrap_or_else(|| endpoint.rsplit_once('/').map_or(endpoint, |(n, _)| n))
}

fn ms_to_us(ms: f64) -> u64 {
    crate::callback_record::ceil_up(ms * 1_000.0)
}

fn detection(d: &Detector, inp: &Inputs<'_>) -> Detection {
    let node = node_of(inp.records, &d.endpoint);
    let window_us = ms_to_us(d.bound_ms);
    let window = Fact::known(window_us, format!("`{}` on `{}`", d.rule, d.topic));
    let on_take = d.rule != "min-rate-runtime";
    let transport = if on_take {
        // #6597: the worst hop of the guard topic to this detector.
        use crate::guard_hops::{HopDelay, transport_delay_for};
        match transport_delay_for(inp.hops, &d.topic, &d.endpoint) {
            HopDelay::Known {
                dmax_us, stages, ..
            } => Fact::known(
                dmax_us,
                format!("the hop bound of `{}` ({})", d.topic, stages.join(", ")),
            ),
            HopDelay::Unstated { reason } => Fact::Unstated {
                dim: "transport-delay",
                reason: format!(
                    "the transport delay of `{}` is not stated: {reason}",
                    d.topic
                ),
            },
            HopDelay::Unbounded { why } => Fact::Unbounded {
                subject: d.topic.clone(),
                why,
            },
        }
    } else {
        Fact::NotApplicable {
            why: "a rate row counts the node's own publications".to_string(),
        }
    };
    // GitHub #7573 -- a QoS deadline the analysis charges is one the executor
    // keeps (a `qos_deadline_handlers` row), and the executor restarts it at
    // the dispatch that takes a sample, whatever anchor the backend states for
    // its own deadlines: so the take is charged under either anchor. Only an
    // unstated anchor stays a premise.
    let qos = d.rule == crate::ftti_budget::QOS_DEADLINE_RULE;
    let qos_take = match (qos, inp.deadline_detection.map(|x| x.anchor)) {
        (false, _) | (true, Some(_)) => None,
        (true, None) => Some(Fact::Unstated {
            dim: "deadline-detection",
            reason: format!(
                "how the executor detects a missed QoS deadline on `{}` is not stated: the \
                 RMW backend states no `deadline_anchored_at_arrival`",
                d.topic
            ),
        }),
    };
    let take = if let Some(f) = qos_take {
        f
    } else if on_take {
        match crate::rta::level_callbacks(inp.plans, inp.records, node) {
            None => Fact::Unbounded {
                subject: node.to_string(),
                why: "no level plan places the node that takes the guard topic".to_string(),
            },
            Some(members) => {
                // The pass ends after its last callback: every member must be
                // bounded, or R_take is not (never the max of the bounded ones).
                let mut worst: Option<(u64, String)> = None;
                let mut unbounded = None;
                for m in &members {
                    match inp.bounded(m) {
                        Fact::Known { us, .. } => {
                            if worst.as_ref().is_none_or(|(w, _)| us > *w) {
                                worst = Some((us, m.clone()));
                            }
                        }
                        f => {
                            unbounded = Some(f);
                            break;
                        }
                    }
                }
                match (unbounded, worst) {
                    (Some(f), _) => f,
                    (None, Some((us, m))) => Fact::known(
                        us,
                        format!("the slowest callback of the level that takes it, `{m}`"),
                    ),
                    (None, None) => Fact::Unbounded {
                        subject: node.to_string(),
                        why: "the level that takes the guard topic runs no callback".to_string(),
                    },
                }
            }
        }
    } else {
        Fact::NotApplicable {
            why: "a rate row counts publications, with no take".to_string(),
        }
    };
    let granularity = match &inp.overheads.tick {
        Some(t) => Fact::known(t.us, "the timing profile's `tick_us`"),
        None => Fact::Unstated {
            dim: "wake-granularity",
            reason: "the park's wake granularity is not stated: the timing profile states no \
                     `tick_us`"
                .to_string(),
        },
    };
    let check = if qos {
        // GitHub #7573 -- the expiry is a timer's release: it waits for the
        // kernel tick, then runs as the reaction's job, whose response the
        // level charges.
        match crate::rta::tick_released_jitter_us(0, inp.overheads.tick.as_ref().map(|t| t.us)) {
            Ok(us) => Fact::known(
                us,
                "the deadline's expiry, released at the kernel tick as a timer is",
            ),
            Err(missing) => Fact::Unstated {
                dim: "wake-granularity",
                reason: format!(
                    "the deadline's expiry is released at the kernel tick, and the timing \
                     profile states no `{}`",
                    missing.field()
                ),
            },
        }
    } else if inp.overheads.monitor_check.is_none() {
        Fact::Unstated {
            dim: "monitor-check-cost",
            reason: "the contract-monitor check's cost is not stated: the timing profile \
                     states no `monitor_check_us`"
                .to_string(),
        }
    } else {
        match crate::rta::check_response(
            inp.plans,
            inp.records,
            inp.kernel_budget,
            inp.arrival_waits_a_pass,
            inp.overheads,
            inp.span,
            inp.rmw,
            inp.executors,
            inp.tail,
            inp.reaction_hook,
            node,
            &d.endpoint,
            window_us,
        ) {
            None => Fact::Unbounded {
                subject: node.to_string(),
                why: "no level plan places the node whose executor runs the check".to_string(),
            },
            // The check's own deadline is only the window it analyses
            // against: a computed response past it is still a bound.
            Some(v) => match v.outcome {
                Outcome::Meets { r_us }
                | Outcome::MeetsWeaklyHard { r_us, .. }
                | Outcome::Misses {
                    r_us: Some(r_us), ..
                } => Fact::known(
                    r_us,
                    format!("S7's response time of the check at `{node}`'s level"),
                ),
                Outcome::Misses { r_us: None, why } => Fact::Unbounded {
                    subject: v.callback,
                    why,
                },
                ref o @ (Outcome::Unbounded { .. } | Outcome::Refused { .. }) => Fact::Unbounded {
                    why: o.no_bound().unwrap_or_default(),
                    subject: v.callback,
                },
            },
        }
    };
    let late_take = d.rule == "late-take-runtime";
    // GitHub #8074 (ros-contract v0.3.79, #177): a silence's detection is
    // charged κ + W + λ + ε_clk. κ is the target's stated credit lag; a QoS
    // deadline and a late take credit nothing, since the event or the take
    // itself is the detection.
    let credit_lag = if qos || late_take {
        Fact::NotApplicable {
            why: "the detection is the event itself, with no take to credit".to_string(),
        }
    } else {
        match inp.silence.credit_lag_ms {
            Some(k) => Fact::known(
                ms_to_us(k),
                "the monitor's credit lag, the target's stated `measured.<target>.monitor`",
            ),
            None => Fact::Unstated {
                dim: "credit-lag",
                reason: format!(
                    "how long the monitor takes to credit a take on `{}` is not stated: the \
                     target states no `measured.<target>.monitor.credit_lag`",
                    d.topic
                ),
            },
        }
    };
    // The monitor judges the window on its own drifting, truncating clock,
    // so it may report up to ε_clk of real time after it. A late take is
    // judged against its stamp, whose clock the offset term charges.
    let clock = if late_take {
        Fact::NotApplicable {
            why: "a late take is timed from its stamp, which the clock offset charges".to_string(),
        }
    } else {
        match ros_launch_manifest_types::consequence::clock_error_ms(d.bound_ms, &inp.silence) {
            Some(e) => Fact::known(
                ms_to_us(e),
                "the monitor's clock error, from the target's stated drift and granularity",
            ),
            None => Fact::Unstated {
                dim: "clock-error",
                reason: format!(
                    "the monitor's own clock error on `{}` is not bounded: the target states \
                     no `measured.<target>.clock.drift` or `measured.<target>.clock.granularity`",
                    d.topic
                ),
            },
        }
    };
    let offset = if !late_take {
        Fact::NotApplicable {
            why: "the rule reads no stamp".to_string(),
        }
    } else {
        use crate::clock_offset::OffsetFact;
        match inp
            .clock_offsets
            .iter()
            .find(|x| x.topic == d.topic)
            .map(|x| &x.bound)
        {
            Some(OffsetFact::OneClock) => Fact::known(
                0,
                format!(
                    "every stamp on `{}` is written by this image's epoch clock",
                    d.topic
                ),
            ),
            Some(OffsetFact::Bounded { us, source }) => Fact::known(*us, source.clone()),
            Some(OffsetFact::Unstated { why }) => Fact::Unstated {
                dim: "clock-offset",
                reason: format!(
                    "the clock offset of stamps on `{}` is not stated: {why}",
                    d.topic
                ),
            },
            None => Fact::Unstated {
                dim: "clock-offset",
                reason: format!(
                    "the clock offset of stamps on `{}` is not stated: the realized level                      carries no crossing for it",
                    d.topic
                ),
            },
        }
    };
    Detection {
        rule: d.rule,
        topic: d.topic.clone(),
        window,
        transport,
        take,
        credit_lag,
        granularity,
        check,
        clock,
        offset,
    }
}

// RFC-0150 S8.R5r.
/// Re-total `budget` with the realized terms.
#[must_use]
pub fn realize(budget: &HazardBudget, inp: &Inputs<'_>) -> RealizedFtti {
    // GitHub #7573 -- every detector of the topic fires, so the first to fire
    // detects the fault: when the slowest member's own detector has no bound,
    // the fastest bounded one of its topic stands in.
    let detection = budget.detection.as_ref().map(|d| {
        Detection::first_to_fire(detection(d, inp), d.also.iter().map(|a| detection(a, inp)))
    });
    let detection_total = detection.as_ref().map_or(
        Fact::Unbounded {
            subject: budget.hazard.clone(),
            why: "no detector is realized for the hazard".into(),
        },
        Detection::total,
    );
    let mut levels: Vec<RealizedLevel> = Vec::new();
    for l in &budget.levels {
        let (release, response) = match &l.reaction {
            None => (
                Fact::NotApplicable {
                    why: "entering the level is the reaction".to_string(),
                },
                Fact::NotApplicable {
                    why: "entering the level is the reaction".to_string(),
                },
            ),
            Some(r) => {
                let carriers: Vec<&str> = inp
                    .carries
                    .iter()
                    .filter(|(_, p)| *p == r.path)
                    .map(|(c, _)| c.as_str())
                    .collect();
                let response = match carriers.as_slice() {
                    [one] => inp.bounded(one),
                    [] => Fact::Unbounded {
                        subject: r.path.clone(),
                        why: "no single callback carries the reaction path (an event chain's \
                              latency is not analysed)"
                            .to_string(),
                    },
                    many => Fact::Unbounded {
                        subject: r.path.clone(),
                        why: format!("{} callbacks carry the reaction path", many.len()),
                    },
                };
                // R_κ counts from κ's NOMINAL release with its jitter inside
                // (rta's own-jitter term), so a timer κ waits its period T
                // only: the declared release's "period + jitter" would charge
                // the jitter twice.
                let timer = match carriers.as_slice() {
                    [one] => inp
                        .records
                        .iter()
                        .find(|rec| rec.callback == *one)
                        .filter(|rec| rec.release == crate::callback_record::ReleaseKind::Periodic)
                        .and_then(|rec| rec.period_us),
                    _ => None,
                };
                let release = match (timer, &r.release) {
                    (Some(t), _) => Fact::known(
                        t,
                        "its timer's period; its release jitter is inside its response time",
                    ),
                    (None, Some((ms, why))) => Fact::known(ms_to_us(*ms), why.clone()),
                    (None, None) => Fact::NotApplicable {
                        why: "released by its input, which R_κ counts from".to_string(),
                    },
                };
                (release, response)
            }
        };
        // Every dwelling level above: its realized route plus its dwell.
        let waited = ros_launch_rt_engine::ftti::waited(&levels, |name| {
            budget
                .levels
                .iter()
                .find(|b| b.level == name)
                .and_then(|b| b.dwell_ms)
        });
        let role = match l.role {
            LevelRole::Level => Role::Level,
            LevelRole::Dwell => Role::Dwell,
            LevelRole::Mrc => Role::Mrc,
        };
        levels.push(RealizedLevel::new(
            l.level.clone(),
            role,
            release,
            response,
            waited,
            ms_to_us(l.settle_ms),
            l.within_ms,
            &detection_total,
        ));
    }
    RealizedFtti {
        hazard: budget.hazard.clone(),
        ftti_ms: budget.ftti_ms,
        detection,
        levels,
    }
}

#[cfg(test)]
mod tests;

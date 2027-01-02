//! The bound from a fault of the sending side to the safe state, read on the
//! receiving image's own clock: nano-ros's half, the receiver's terms.
//!
//! A hazard qualifies when its detector is the executor's silence watchdog
//! (`silence-runtime`) on a topic this image receives as E2E companion frames.
//! The silence is counted from `t0`, the arrival of the last frame the
//! receiver judged good, so no term of the sending side appears:
//!
//! ```text
//! t0 + R_take + κ + W + λ + ε_clk + A + waited + release + R_κ + settle
//! ```
//!
//! The terms are the realized FTTI's ([`crate::ftti_realized`]), with the
//! publication's flight `L` and the stamp's clock offset not applicable,
//! because the start is a receipt, not a publication. `A`, the watchdog's
//! first-gap allowance, is 0 once the watchdog is stated to re-arm at each
//! credited take, with the allowance on the first interval only: a silence
//! that follows a recovery is then bounded like the first. An unstated
//! re-arm rule is a gap, never taken as 0.
//!
//! Each cell gives two answers from the same terms:
//!
//! - **safety**: the system reacted in time, or was already in the safe
//!   state. It rests on the receiver's terms and on one premise of the
//!   receiver, that only a good frame credits the watchdog (`e2e-credit`).
//! - **strict**: the FTTI itself, which also rests on no false trip
//!   (`no-false-trip`): the watchdog never reports a healthy stream. That
//!   premise is a fact of the sending side and the link (its period, jitter
//!   and delay variation), which nano-ros does not state, so the strict
//!   answer is at best [`Claim::Conditional`] here and never proved.
//!
//! The bound counted from the fault itself, which needs the link's delivery
//! bound `D`, is not computed here.

// nano-ros #8316; the statement is ros-contract #252 (Lean: ros-contract #254).

use crate::ftti_realized::{Fact, RealizedFtti, Role};

/// The detector rule the executor's silence watchdog realizes.
pub const SILENCE_RULE: &str = "silence-runtime";

/// The receiver's premise: only a frame the receiver judged good (not a
/// repeat, CRC valid, not late, not refused) credits the silence watchdog.
pub const E2E_CREDIT: &str = "e2e-credit";

/// The strict answer's premise: the watchdog never reports a healthy
/// stream. A fact of the sending side and the link, never nano-ros's.
pub const NO_FALSE_TRIP: &str = "no-false-trip";

/// The gap dimension of an unstated re-arm rule.
pub const REARM_DIM: &str = "watchdog-rearm";

/// What the image states about its silence watchdog. `None` in a field is
/// unstated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WatchdogFacts {
    /// Only a frame the receiver judged good credits the watchdog.
    pub credits_good_frames_only: Option<bool>,
    /// The watchdog re-arms at each credited take, and its first-gap
    /// allowance applies to the first interval only. nano-ros's executor
    /// does both; its monitor tests `a_silent_subscription_fires_once_until_it_is_fed`
    /// and `the_outage_watchdog_fires_with_no_take_at_all` show it.
    pub rearms_on_credit: Option<bool>,
}

// GitHub #8304 -- on nano-ros's executor the watchdog is credited on
// readiness, so a repeated or refused frame credits it too: the premise is
// stated false until that is fixed. The re-arm rule holds today.
/// What nano-ros's executor does with its silence watchdog.
pub const EXECUTOR: WatchdogFacts = WatchdogFacts {
    credits_good_frames_only: Some(false),
    rearms_on_credit: Some(true),
};

/// Which of the two answers a claim is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// Reacted in time, or already in the safe state.
    Safety,
    /// The FTTI, resting on no false trip.
    Strict,
}

impl Answer {
    /// Its name, as a certificate line states it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Safety => "safety",
            Self::Strict => "strict",
        }
    }
}

/// One answer's verdict.
#[derive(Clone, Debug, PartialEq)]
pub enum Claim {
    /// Every term is bounded, every premise holds, and the bound is within
    /// the FTTI.
    Proved { bound_us: u64, ftti_us: u64 },
    /// Every term is bounded and the premises hold, but the bound exceeds
    /// the FTTI.
    Misses { bound_us: u64, ftti_us: u64 },
    /// Bounded within the FTTI, on premises nano-ros does not discharge.
    Conditional {
        bound_us: u64,
        ftti_us: u64,
        premises: Vec<&'static str>,
    },
    /// Every term is bounded, but a premise nano-ros should state is unmet
    /// or unstated.
    Unproved { premises: Vec<&'static str> },
    /// A term has no bound: the first such term and its fact.
    Refused { term: &'static str, fact: Fact },
}

impl Claim {
    /// Why this claim is not a proof, in a sentence; `None` for a proof or a
    /// conditional answer, which is bounded.
    #[must_use]
    pub fn why_not(&self) -> Option<String> {
        let ms = |us: &u64| *us as f64 / 1_000.0;
        match self {
            Self::Proved { .. } | Self::Conditional { .. } => None,
            Self::Misses { bound_us, ftti_us } => Some(format!(
                "the bound from the last good frame is {:.3} ms, over the FTTI of {:.3} ms",
                ms(bound_us),
                ms(ftti_us)
            )),
            Self::Unproved { premises } => Some(
                premises
                    .iter()
                    .map(|p| match *p {
                        E2E_CREDIT => "the watchdog is credited by frames the E2E check \
                                       refuses too, so a sender repeating one frame would keep \
                                       it quiet"
                            .to_string(),
                        other => format!("its premise `{other}` does not hold"),
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
            ),
            Self::Refused { term, fact } => Some(match fact {
                Fact::Unstated { dim, reason } => {
                    format!("its {term} term is not stated ({dim}): {reason}")
                }
                Fact::Unbounded { subject, why } => {
                    format!("its {term} term has no bound, `{subject}`: {why}")
                }
                Fact::Known { .. } | Fact::NotApplicable { .. } => {
                    format!("its {term} term has no bound")
                }
            }),
        }
    }
}

/// One qualifying hazard's cell.
#[derive(Clone, Debug, PartialEq)]
pub struct IslandCell {
    pub hazard: String,
    /// The companion topic the watchdog guards.
    pub topic: String,
    /// The reaction level the bound runs to.
    pub level: String,
    /// The terms in breakdown order, each with its source.
    pub terms: Vec<(&'static str, Fact)>,
    pub safety: Claim,
    pub strict: Claim,
}

impl IslandCell {
    /// The claim of `answer`.
    #[must_use]
    pub fn claim(&self, answer: Answer) -> &Claim {
        match answer {
            Answer::Safety => &self.safety,
            Answer::Strict => &self.strict,
        }
    }

    /// Every term with no bound, in breakdown order.
    #[must_use]
    pub fn missing(&self) -> Vec<(&'static str, &Fact)> {
        self.terms
            .iter()
            .filter(|(_, f)| f.us().is_none())
            .map(|(t, f)| (*t, f))
            .collect()
    }
}

/// The cell of `r`, when its detector is the silence watchdog on one of
/// `companion_topics` (the topics this image receives as companion frames)
/// and it lists a reaction level. `None` for any other hazard.
#[must_use]
pub fn cell(r: &RealizedFtti, companion_topics: &[String], w: WatchdogFacts) -> Option<IslandCell> {
    let d = r.detection.as_ref()?;
    if d.rule != SILENCE_RULE || !companion_topics.contains(&d.topic) {
        return None;
    }
    let level = r.levels.iter().find(|l| l.role == Role::Level)?;
    let receipt = |what: &str| Fact::NotApplicable {
        why: format!("the silence starts at the last good frame's arrival, so {what}"),
    };
    let allowance = match w.rearms_on_credit {
        Some(true) => Fact::NotApplicable {
            why: "the watchdog re-arms at each credited take and allows the first gap once, \
                  so a silence after a good frame is bounded by its window alone"
                .to_string(),
        },
        Some(false) => Fact::Unbounded {
            subject: d.topic.clone(),
            why: "the watchdog does not re-arm at a credited take, so a silence after a \
                  recovery is not bounded"
                .to_string(),
        },
        None => Fact::Unstated {
            dim: REARM_DIM,
            reason: format!(
                "whether the silence watchdog on `{}` re-arms at each credited take is not \
                 stated, so a silence that follows a recovery has no bound",
                d.topic
            ),
        },
    };
    let settle = level.settle();
    let terms: Vec<(&'static str, Fact)> = vec![
        (
            "transport",
            receipt("no flight from the publisher is charged"),
        ),
        ("clock offset", receipt("no stamp is read")),
        ("take", d.take.clone()),
        ("credit lag", d.credit_lag.clone()),
        ("window", d.window.clone()),
        ("first-gap allowance", allowance),
        ("check", d.check.clone()),
        ("clock error", d.clock.clone()),
        ("waited", level.waited.clone()),
        ("release", level.release.clone()),
        ("response", level.response.clone()),
        ("settle", settle),
    ];
    let refs: Vec<(&'static str, &Fact)> = terms.iter().map(|(t, f)| (*t, f)).collect();
    let total = ros_launch_rt_engine::ftti::total(&refs, "the island bound");
    let ftti_us = r.ftti_ms.map(ros_launch_rt_engine::ftti::ms_to_us);
    let (safety, strict) = answers(&terms, total, ftti_us, w, &d.topic);
    Some(IslandCell {
        hazard: r.hazard.clone(),
        topic: d.topic.clone(),
        level: level.level.clone(),
        terms,
        safety,
        strict,
    })
}

fn answers(
    terms: &[(&'static str, Fact)],
    total: Fact,
    ftti_us: Option<u64>,
    w: WatchdogFacts,
    topic: &str,
) -> (Claim, Claim) {
    let refused = |total: &Fact| {
        // The term the total stopped at: the first with no bound of the
        // kind the total reports.
        let (term, fact) = terms
            .iter()
            .find(|(_, f)| f == total)
            .map_or(("total", total.clone()), |(t, f)| (*t, f.clone()));
        Claim::Refused { term, fact }
    };
    let Some(bound_us) = total.us() else {
        let c = refused(&total);
        return (c.clone(), c);
    };
    let Some(ftti_us) = ftti_us else {
        let c = Claim::Refused {
            term: "ftti",
            fact: Fact::Unstated {
                dim: "hazard-ftti",
                reason: format!("the hazard guarded on `{topic}` states no FTTI"),
            },
        };
        return (c.clone(), c);
    };
    if w.credits_good_frames_only != Some(true) {
        let c = Claim::Unproved {
            premises: vec![E2E_CREDIT],
        };
        return (c.clone(), c);
    }
    if bound_us > ftti_us {
        let c = Claim::Misses { bound_us, ftti_us };
        return (c.clone(), c);
    }
    (
        Claim::Proved { bound_us, ftti_us },
        Claim::Conditional {
            bound_us,
            ftti_us,
            premises: vec![NO_FALSE_TRIP],
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ftti_realized::{Detection, RealizedLevel};

    const TOPIC: &str = "/island/heartbeat";

    fn k(us: u64) -> Fact {
        Fact::known(us, "test")
    }

    /// A silence watchdog of 50 ms on the companion topic, a reaction level
    /// of 3 ms plus a 10 ms settle, and an FTTI of `ftti_ms`.
    fn realized(ftti_ms: f64, response: Fact) -> RealizedFtti {
        let detection = Detection {
            rule: SILENCE_RULE,
            topic: TOPIC.to_string(),
            window: k(50_000),
            transport: k(7_000),
            take: k(1_000),
            credit_lag: k(100),
            granularity: k(1_000),
            check: k(1_000),
            clock: k(50),
            offset: k(9_000),
        };
        let level = RealizedLevel::new(
            "safe_stop".to_string(),
            Role::Level,
            k(1_000),
            response,
            Fact::NotApplicable {
                why: "test".to_string(),
            },
            10_000,
            None,
            &detection.total(),
        );
        RealizedFtti {
            hazard: "link_lost".to_string(),
            ftti_ms: Some(ftti_ms),
            detection: Some(detection),
            levels: vec![level],
        }
    }

    fn stated() -> WatchdogFacts {
        WatchdogFacts {
            credits_good_frames_only: Some(true),
            rearms_on_credit: Some(true),
        }
    }

    fn topics() -> Vec<String> {
        vec![TOPIC.to_string()]
    }

    /// 1 + 0.1 + 50 + 1 + 0.05 (detection from the receipt) + 1 + 2 + 10.
    const BOUND_US: u64 = 65_150;

    #[test]
    fn the_safety_answer_is_proved_on_the_receivers_terms_and_the_strict_one_is_conditional() {
        let c = cell(&realized(100.0, k(2_000)), &topics(), stated()).expect("a cell");
        assert_eq!(
            c.safety,
            Claim::Proved {
                bound_us: BOUND_US,
                ftti_us: 100_000
            }
        );
        assert_eq!(
            c.strict,
            Claim::Conditional {
                bound_us: BOUND_US,
                ftti_us: 100_000,
                premises: vec![NO_FALSE_TRIP]
            },
            "nano-ros never proves the strict answer alone"
        );
    }

    #[test]
    fn the_senders_flight_and_the_stamps_offset_are_not_charged_from_a_receipt() {
        let c = cell(&realized(100.0, k(2_000)), &topics(), stated()).unwrap();
        for t in ["transport", "clock offset"] {
            let f = &c.terms.iter().find(|(n, _)| *n == t).unwrap().1;
            assert!(matches!(f, Fact::NotApplicable { .. }), "{t}: {f:?}");
        }
    }

    #[test]
    fn an_unstated_rearm_rule_is_a_gap_for_both_answers() {
        let w = WatchdogFacts {
            rearms_on_credit: None,
            ..stated()
        };
        let c = cell(&realized(100.0, k(2_000)), &topics(), w).unwrap();
        for a in [Answer::Safety, Answer::Strict] {
            match c.claim(a) {
                Claim::Refused {
                    term: "first-gap allowance",
                    fact: Fact::Unstated { dim, .. },
                } => assert_eq!(*dim, REARM_DIM),
                other => panic!("{}: {other:?}", a.name()),
            }
        }
    }

    #[test]
    fn a_watchdog_that_does_not_rearm_leaves_a_recovered_run_unbounded() {
        let w = WatchdogFacts {
            rearms_on_credit: Some(false),
            ..stated()
        };
        let c = cell(&realized(100.0, k(2_000)), &topics(), w).unwrap();
        assert!(
            matches!(
                c.safety,
                Claim::Refused {
                    term: "first-gap allowance",
                    fact: Fact::Unbounded { .. }
                }
            ),
            "{:?}",
            c.safety
        );
    }

    #[test]
    fn a_watchdog_credited_by_any_frame_leaves_both_answers_unproved() {
        for credits in [None, Some(false)] {
            let w = WatchdogFacts {
                credits_good_frames_only: credits,
                ..stated()
            };
            let c = cell(&realized(100.0, k(2_000)), &topics(), w).unwrap();
            let unproved = Claim::Unproved {
                premises: vec![E2E_CREDIT],
            };
            assert_eq!(c.safety, unproved, "{credits:?}");
            assert_eq!(c.strict, unproved, "{credits:?}");
        }
    }

    #[test]
    fn a_bound_over_the_ftti_misses_in_both_answers() {
        let c = cell(&realized(60.0, k(2_000)), &topics(), stated()).unwrap();
        let miss = Claim::Misses {
            bound_us: BOUND_US,
            ftti_us: 60_000,
        };
        assert_eq!(c.safety, miss);
        assert_eq!(c.strict, miss);
    }

    #[test]
    fn an_unbounded_reaction_refuses_both_answers_naming_it() {
        let unbounded = Fact::Unbounded {
            subject: "/safety/stop".to_string(),
            why: "its verdict is a miss".to_string(),
        };
        let c = cell(&realized(100.0, unbounded.clone()), &topics(), stated()).unwrap();
        let refused = Claim::Refused {
            term: "response",
            fact: unbounded,
        };
        assert_eq!(c.safety, refused);
        assert_eq!(c.strict, refused);
    }

    #[test]
    fn only_a_silence_watchdog_on_a_companion_topic_has_a_cell() {
        let r = realized(100.0, k(2_000));
        assert!(cell(&r, &[], stated()).is_none(), "not a companion topic");
        let mut qos = r.clone();
        qos.detection.as_mut().unwrap().rule = crate::ftti_budget::QOS_DEADLINE_RULE;
        assert!(
            cell(&qos, &topics(), stated()).is_none(),
            "not the watchdog"
        );
        let mut none = r;
        none.detection = None;
        assert!(cell(&none, &topics(), stated()).is_none(), "no detector");
    }
}

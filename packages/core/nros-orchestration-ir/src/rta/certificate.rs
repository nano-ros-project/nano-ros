// RFC-0154 D8a.
//! The per-build certificate: each core of the image as one
//! `rta-check` case, every task on it claimed.
//!
//! The analysis charges a callback's busy window from loads, each with a
//! charge that depends on how its source stands to the callback. A whole-core
//! case states each source once, as a task, so this module needs to know
//! which source every charged load stands for: [`LoadSource`], recorded by
//! the analysis beside each load ([`Charged`]).

use super::{Arrival, ReleaseBasis};

/// What a charged load stands for: one task of the core's case.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum LoadSource {
    /// A callback's own jobs.
    Callback(String),
    /// A backend task.
    Backend(String),
    /// An interrupt handler.
    Interrupt(String),
    /// The kernel's tick handler.
    Tick,
    /// A pass of `level` that a wake source runs with nothing released.
    Wake { source: String, level: usize },
    /// A tail piece of `level` run once per request to a built-in service.
    PieceRequest {
        level: usize,
        node: String,
        service: String,
    },
    /// A pass of `level`'s own work, run once per request to a built-in
    /// service.
    PassRequest {
        level: usize,
        node: String,
        service: String,
    },
    /// Work riding each release of callback `of`, in its own pass: part of
    /// that callback's tail in the case, never a task of its own.
    Ride { of: String, what: Ride },
}

/// Which work rides a callback's release.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Ride {
    /// A component's tick, run after the callback.
    Tick { node: String },
    /// Its pass's own work.
    Pass,
}

/// One load the analysis charged a callback, with what it stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChargedLoad {
    pub source: LoadSource,
    pub c: u64,
    pub arrival: Arrival,
    pub carry_in: u64,
    pub releases: ReleaseBasis,
    /// It preempts the callback once the callback runs.
    pub preempts: bool,
}

/// What the analysis charged one callback on the direct path, recorded for
/// the certificate. `None` for a callback off it (a budget server, the
/// waiting path, a refusal), which leaves its core without a case.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Charged {
    /// Its own cost per job, kernel overheads and the head of its pass
    /// included.
    pub c: u64,
    /// The work each of its jobs releases after it, in the same hold.
    pub own: u64,
    pub loads: Vec<ChargedLoad>,
    // GitHub #7428.
    /// The analysis bounds it on the waiting path: one of its jobs can wait
    /// one more pass of its level (format 5 `waits`).
    pub waits: bool,
}

/// The analysis's loads on one callback with what each stands for. The four
/// lists are kept in step by the analysis (one entry per load, and for each
/// preempting load its index), and a list out of step is a bug there.
pub(super) fn charged_loads(
    before: &[super::Load],
    source: &[LoadSource],
    releases: &[ReleaseBasis],
    preempt_of: &[usize],
) -> Vec<ChargedLoad> {
    debug_assert_eq!(before.len(), source.len(), "load sources out of step");
    debug_assert_eq!(before.len(), releases.len(), "load releases out of step");
    before
        .iter()
        .zip(source)
        .zip(releases)
        .enumerate()
        .map(|(k, ((l, s), r))| ChargedLoad {
            source: s.clone(),
            c: l.c,
            arrival: l.arrival,
            carry_in: l.carry_in,
            releases: *r,
            preempts: preempt_of.contains(&k),
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The whole-core case.

use std::collections::BTreeMap;

use super::{Core, Load, Task};
use crate::rta_check::{
    Case, Claim, CoreFacts, Found, Mode, Origin, REnds, Task as RlmTask, TaskFacts, TaskTail,
};

/// Why a core gets no case: it is reported, never dropped (a task with no
/// minimum inter-arrival is one such case).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoCase {
    pub reason: String,
}

/// The longest busy period a pass-count claim is searched to, µs: past it
/// the core gets no case rather than a search without end.
const CLAIM_HORIZON_US: u64 = 60_000_000;

fn no_case(reason: impl Into<String>) -> NoCase {
    NoCase {
        reason: reason.into(),
    }
}

/// One task of the case being built, before its claim.
#[derive(Clone, Debug)]
struct Spec {
    /// rlm's level: 0 for what preempts every executor level (an interrupt,
    /// the tick), `2L + 1` for a backend task over executor level `L`, and
    /// `2L + 2` for the work of level `L` itself.
    level: u64,
    rank: u64,
    cost: u64,
    tail: u64,
    arrival: super::Arrival,
    proved: bool,
    suspends: Option<bool>,
    bursts: bool,
    slot: String,
    /// The callback it is, when it is one: its claim is reported.
    callback: Option<String>,
    // GitHub #7428.
    /// One of its jobs can wait one more pass of its level.
    waits: bool,
}

const fn executor_level(l: usize) -> u64 {
    2 * l as u64 + 2
}

/// The rlm level of a non-callback source, and whether it is one.
fn source_level(s: &LoadSource) -> Result<u64, NoCase> {
    Ok(match s {
        LoadSource::Interrupt(_) | LoadSource::Tick => 0,
        LoadSource::Backend(name) => {
            // ros-contract's review of 2026-12-29: a backend thread is faithfully a more urgent
            // level (2L + 1 over executor level L) only where its OS priority
            // is above every executor thread's, which must come from the
            // platform's priorities, not from the backend model's level.
            // Until the encoder reads them, the core gets no case.
            return Err(no_case(format!(
                "backend task `{name}` runs beside the executor, and the case does not yet \
                 check from the platform's priorities that it preempts every executor level"
            )));
        }
        LoadSource::Wake { level, .. }
        | LoadSource::PieceRequest { level, .. }
        | LoadSource::PassRequest { level, .. } => executor_level(*level),
        LoadSource::Callback(_) | LoadSource::Ride { .. } => unreachable!("not a source task"),
    })
}

/// The core's case: every task the analysis charged any callback, once,
/// each claimed with the bound a search over the stated facts finds.
/// `charged` is [`super::analyse_charged`]'s, one per task of `core`.
pub(crate) fn core_case(
    core: &Core,
    charged: &[Option<Charged>],
    off: &[String],
    id: &str,
) -> Result<(Case, Vec<Option<String>>), NoCase> {
    let core = &super::with_tick_jitter(core);
    if core.tasks.len() != charged.len() {
        return Err(no_case(
            "the analysis's records are out of step with the core",
        ));
    }
    if core.tasks.iter().any(|t| !t.np_with.is_empty()) {
        return Err(no_case(
            "a callback runs without preemption beside another, which the case does not state yet",
        ));
    }
    // A task with no minimum inter-arrival cannot be stated, so it is named
    // first: every other callback's missing bound follows from it.
    if let Some(t) = core
        .tasks
        .iter()
        .find(|t| t.arrival.is_none_or(|a| a.period_us == 0))
    {
        return Err(no_case(format!(
            "`{}` states no minimum inter-arrival",
            t.name
        )));
    }
    let mut specs: BTreeMap<LoadSource, Spec> = BTreeMap::new();
    let mut rides: BTreeMap<(String, Ride), u64> = BTreeMap::new();
    let callback_spec = |t: &Task| -> Result<Spec, NoCase> {
        let a = t
            .arrival
            .filter(|a| a.period_us > 0)
            .ok_or_else(|| no_case(format!("`{}` states no minimum inter-arrival", t.name)))?;
        Ok(Spec {
            level: executor_level(t.level),
            // Rank 0 is the level's own work ahead of its callbacks.
            rank: t.rank as u64 + 1,
            cost: 0,
            tail: 0,
            arrival: a,
            proved: super::ReleaseBasis::of(t) == super::ReleaseBasis::Proved,
            suspends: super::proved::suspends_of(t),
            bursts: t.bursts,
            slot: super::slot_of(t).to_string(),
            callback: Some(t.name.clone()),
            waits: false,
        })
    };
    for (k, (t, ch)) in core.tasks.iter().zip(charged).enumerate() {
        let Some(ch) = ch else {
            return Err(no_case(format!(
                "`{}` is not bounded on the direct path (its verdict: {}), so the core is not \
                 complete",
                t.name,
                off.get(k).map_or("unknown", String::as_str)
            )));
        };
        let key = LoadSource::Callback(t.name.clone());
        if !specs.contains_key(&key) {
            specs.insert(key.clone(), callback_spec(t)?);
        }
        let me = specs.get_mut(&key).unwrap();
        me.cost = me.cost.max(ch.c);
        me.tail = me.tail.max(ch.own);
        me.waits |= ch.waits;
        for l in &ch.loads {
            if l.carry_in > 0 {
                return Err(no_case(
                    "a load carries a job in from before the busy period, which the case \
                     does not state",
                ));
            }
            if let LoadSource::Ride { of, what } = &l.source {
                let r = rides.entry((of.clone(), what.clone())).or_default();
                *r = (*r).max(l.c);
                continue;
            }
            let s = match specs.get_mut(&l.source) {
                Some(s) => s,
                None => {
                    let spec = match &l.source {
                        LoadSource::Callback(name) => {
                            let o =
                                core.tasks.iter().find(|o| o.name == *name).ok_or_else(|| {
                                    no_case(format!("`{name}` is charged but not on the core"))
                                })?;
                            callback_spec(o)?
                        }
                        other => Spec {
                            level: source_level(other)?,
                            rank: 0,
                            cost: 0,
                            tail: 0,
                            arrival: l.arrival,
                            proved: l.releases == super::ReleaseBasis::Proved,
                            suspends: Some(false),
                            bursts: false,
                            slot: format!("{other:?}"),
                            callback: None,
                            waits: false,
                        },
                    };
                    specs.entry(l.source.clone()).or_insert(spec)
                }
            };
            if l.arrival.period_us == 0 {
                return Err(no_case(format!(
                    "{:?} states no minimum inter-arrival",
                    l.source
                )));
            }
            s.cost = s.cost.max(l.c);
            // A load is charged with the jitter its own records give; keep
            // the widest any claim saw, and the shortest period.
            s.arrival.period_us = s.arrival.period_us.min(l.arrival.period_us);
            s.arrival.jitter_us = s.arrival.jitter_us.max(l.arrival.jitter_us);
            s.proved &= l.releases == super::ReleaseBasis::Proved;
        }
    }
    // The work riding a callback's release is that callback's tail.
    let mut ride_sum: BTreeMap<String, u64> = BTreeMap::new();
    for ((of, _), c) in rides {
        *ride_sum.entry(of).or_default() += c;
    }
    for (of, c) in ride_sum {
        let s = specs
            .get_mut(&LoadSource::Callback(of.clone()))
            .ok_or_else(|| no_case(format!("work rides `{of}`, which is not on the core")))?;
        s.tail = s.tail.max(c);
    }
    let specs: Vec<Spec> = specs.into_values().collect();
    let executor_levels: std::collections::BTreeSet<u64> = specs
        .iter()
        .filter(|s| s.level >= 2 && s.level % 2 == 0)
        .map(|s| s.level)
        .collect();
    if executor_levels.len() > 1 && specs.iter().any(|s| s.tail > 0) {
        return Err(no_case(
            "the executor's lock over a pass's tail is shared by several levels, which the \
             case does not state yet",
        ));
    }

    // The claims: each task's bound from a search over the stated facts.
    let loads_of = |s: &Spec| Load {
        c: s.cost + s.tail,
        arrival: s.arrival,
        carry_in: 0,
    };
    let mut claims = Vec::with_capacity(specs.len());
    for (k, me) in specs.iter().enumerate() {
        let mut before = Vec::new();
        let mut preempt = Vec::new();
        let mut blocking = 0u64;
        for (j, o) in specs.iter().enumerate().filter(|(j, _)| *j != k) {
            let ahead = o.level < me.level || (o.level == me.level && o.rank <= me.rank);
            if ahead {
                before.push(loads_of(o));
                if o.level < me.level {
                    preempt.push(loads_of(o));
                }
            } else if o.level == me.level {
                // One started job of a task behind it on its level.
                blocking = blocking.max(o.cost + o.tail);
            }
            let _ = j;
        }
        // A level a job of which can wait one more pass is claimed below,
        // by the pass count; this search's answer is not used there.
        let counted = specs.iter().any(|o| o.level == me.level && o.waits);
        let searched =
            super::busy_period_found(me.arrival, me.cost, me.tail, blocking, &before, &preempt);
        if counted && searched.is_err() {
            claims.push(Claim {
                task: k,
                r: 0,
                found: Found::default(),
            });
            continue;
        }
        let (per_job, found) = searched.map_err(|_| {
            no_case(format!(
                "a task of the core has no bound over the stated facts{}",
                me.callback
                    .as_deref()
                    .map(|c| format!(" (`{c}`)"))
                    .unwrap_or_default()
            ))
        })?;
        claims.push(Claim {
            task: k,
            r: per_job.iter().copied().max().unwrap_or(0),
            found: Found {
                blocking: found.blocking,
                length: found.length,
                starts: found.starts,
                ends: found.ends,
            },
        });
    }

    let slots: Vec<String> = specs.iter().map(|s| s.slot.clone()).collect();
    let slot_ids: Vec<u64> = slots
        .iter()
        .map(|s| slots.iter().position(|x| x == s).unwrap() as u64)
        .collect();
    let facts = CoreFacts {
        tasks: specs
            .iter()
            .map(|s| TaskFacts {
                task: RlmTask {
                    level: s.level,
                    rank: s.rank,
                    threshold: s.level,
                    cost: s.cost,
                    period: s.arrival.period_us,
                    jitter: s.arrival.jitter_us,
                },
                budgeted: Some(false),
                suspends: s.suspends,
                waits: Some(s.waits),
                bursts: Some(s.bursts),
            })
            .collect(),
        locks: Some(super::proved::rmw_locks_unaccounted(core)),
        tail: Some(specs.iter().any(|s| s.tail > 0)),
        slot: Some(slot_ids),
        lock_facts: Vec::new(),
        nested: None,
    };
    let mut case = Case {
        id: id.to_string(),
        facts,
        tail_cost: None,
        task_tail: Some(TaskTail::new(specs.iter().map(|s| s.tail).collect())),
        tail_lock: None,
        r_ends: Some(REnds::Callback),
        releases: Some(specs.iter().map(|s| s.proved).collect()),
        origin: Origin::Nominal,
        check: Mode::AnswerAll,
        claims,
    };
    // GitHub #7428 -- on a level where a job can wait one more pass (or two
    // streams share one dispatch) the check counts passes from the busy
    // interval's start, for every task of the level: each claim there is the
    // least one that count accepts, larger than the analysis's own bound
    // where the count is larger (ros-contract, 2026-12-29).
    for (k, spec) in specs.iter().enumerate() {
        if case.facts.calm(case.facts.level(k)) {
            continue;
        }
        let least = crate::rta_check::least_claim(&case, k, CLAIM_HORIZON_US).ok_or_else(|| {
            no_case(format!(
                "a task of the core has no bound under the pass count{}",
                spec.callback
                    .as_deref()
                    .map(|c| format!(" (`{c}`)"))
                    .unwrap_or_default()
            ))
        })?;
        case.claims[k] = least;
    }
    Ok((case, specs.into_iter().map(|s| s.callback).collect()))
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            Core, Outcome, Task, analyse, analyse_charged, core_certificate,
            test_support::{core, task},
        },
        LoadSource, core_case,
    };
    use crate::rta_check::{Producer, check_lines};

    const P: Producer<'static> = Producer {
        name: "nano-ros certificate test",
        version: "0",
    };

    fn timer(name: &str, level: usize, rank: usize, c: u64, t: u64) -> Task {
        Task {
            tick_released: true,
            ..task(name, level, rank, c, t, t)
        }
    }

    /// `hi` alone on the urgent level, `a` ahead of `b` below it.
    fn plain() -> Core {
        core(vec![
            timer("hi", 0, 0, 2, 10),
            timer("a", 1, 0, 1, 20),
            timer("b", 1, 1, 3, 40),
        ])
    }

    fn answers(line: &str) -> Vec<serde_json::Value> {
        check_lines(line)
            .into_iter()
            .map(|v| {
                assert!(v.get("error").is_none(), "{v}");
                v["answer"].clone()
            })
            .collect()
    }

    /// A timer-only core: every task is claimed, the port proves every
    /// claim, and no claim is above the analysis's own bound.
    #[test]
    fn a_timer_only_core_is_claimed_whole_and_proved() {
        let c = plain();
        let cert = core_certificate(&c, "plain/0", P).expect("a case");
        assert_eq!(cert.callbacks.len(), 3, "every task is claimed once");
        assert_eq!(answers(&cert.line), vec![serde_json::json!("bounded"); 3]);
        for v in analyse(&c) {
            let Outcome::Meets { r_us: response_us } = v.outcome else {
                panic!("{v:?}");
            };
            let k = cert
                .callbacks
                .iter()
                .position(|n| n.as_deref() == Some(v.callback.as_str()))
                .expect("the callback is claimed");
            assert!(
                cert.bounds_us[k] <= response_us,
                "`{}`: the certificate's {} is above the analysis's {response_us}",
                v.callback,
                cert.bounds_us[k]
            );
        }
    }

    /// A message-released callback is stated `unproved`, so it and every
    /// claim on its level or a less urgent one answers `releases`.
    #[test]
    fn a_subscription_is_unproved_and_refuses_its_level() {
        let mut c = plain();
        c.tasks[1].tick_released = false;
        let cert = core_certificate(&c, "sub/0", P).expect("a case");
        let a = answers(&cert.line);
        let of = |name: &str| {
            let k = cert
                .callbacks
                .iter()
                .position(|n| n.as_deref() == Some(name))
                .unwrap();
            a[k].clone()
        };
        assert_eq!(of("hi"), serde_json::json!("bounded"));
        assert_eq!(of("a"), serde_json::json!({"unanalysable": "releases"}));
        assert_eq!(of("b"), serde_json::json!({"unanalysable": "releases"}));
    }

    /// A task's cost in the case is the LARGEST charge any claim saw for
    /// it, never the last: a later claim that charges it less (a shorter
    /// window, a different head of pass) must not shrink the cost the
    /// checker reasons with, which would make the certificate unsound.
    #[test]
    fn a_tasks_cost_is_the_largest_charge_any_claim_saw_not_the_last() {
        let c = plain();
        let (_, _, mut charged) = analyse_charged(&c);
        let hi = LoadSource::Callback("hi".into());
        let charge_of = |ch: &[Option<super::Charged>], k: usize| {
            ch[k]
                .as_ref()
                .expect("on the direct path")
                .loads
                .iter()
                .find(|l| l.source == hi)
                .map(|l| l.c)
        };
        let full = charge_of(&charged, 1).expect("`a`'s claim charges `hi`");
        assert!(full > 1, "the fixture charges `hi` more than 1 us");
        // `b`'s claim, the last one, charges `hi` less than `a`'s did.
        let b = charged[2].as_mut().expect("on the direct path");
        let l = b
            .loads
            .iter_mut()
            .find(|l| l.source == hi)
            .expect("`b` sees `hi`");
        l.c = 1;
        let off = vec![String::new(); c.tasks.len()];
        let (case, callbacks) = core_case(&c, &charged, &off, "max/0").expect("a case");
        let k = callbacks
            .iter()
            .position(|n| n.as_deref() == Some("hi"))
            .expect("claimed");
        assert_eq!(case.facts.tasks[k].task.cost, full);
        // And the other way round: the larger charge last.
        let (_, _, mut charged) = analyse_charged(&c);
        let a = charged[1].as_mut().expect("on the direct path");
        a.loads
            .iter_mut()
            .find(|l| l.source == hi)
            .expect("`a` sees `hi`")
            .c = 1;
        let (case, _) = core_case(&c, &charged, &off, "max/1").expect("a case");
        assert_eq!(case.facts.tasks[k].task.cost, full);
    }

    /// The same for a task's own claim: when an earlier claim has charged
    /// it as a load already, its own (smaller) charge does not replace it.
    #[test]
    fn a_tasks_own_claim_does_not_shrink_an_earlier_load_charge() {
        // `hi` last in task order, so `a`'s claim charges it first.
        let c = core(vec![
            timer("a", 1, 0, 1, 20),
            timer("b", 1, 1, 3, 40),
            timer("hi", 0, 0, 2, 10),
        ]);
        let (_, _, mut charged) = analyse_charged(&c);
        let hi = LoadSource::Callback("hi".into());
        let full = charged[0]
            .as_ref()
            .expect("on the direct path")
            .loads
            .iter()
            .find(|l| l.source == hi)
            .expect("`a`'s claim charges `hi`")
            .c;
        assert!(full > 1);
        charged[2].as_mut().expect("on the direct path").c = 1;
        let off = vec![String::new(); c.tasks.len()];
        let (case, callbacks) = core_case(&c, &charged, &off, "own/0").expect("a case");
        let k = callbacks
            .iter()
            .position(|n| n.as_deref() == Some("hi"))
            .expect("claimed");
        assert_eq!(case.facts.tasks[k].task.cost, full);
    }

    /// A timer that can come due just after the front of a pass waits for
    /// the rest of it (GitHub #7428): its level is stated `waits`, every
    /// claim on it carries the pass count, and the check accepts them all.
    #[test]
    fn a_level_with_a_waiting_timer_is_claimed_by_the_pass_count() {
        let mut b = timer("b", 1, 1, 3, 40);
        b.extra_pass = true;
        let c = core(vec![timer("hi", 0, 0, 2, 10), timer("a", 1, 0, 1, 20), b]);
        let cert = core_certificate(&c, "wait/0", P).expect("a case");
        let line: serde_json::Value = serde_json::from_str(&cert.line).unwrap();
        let waits: Vec<bool> = line["facts"]["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["waits"].as_bool().expect("stated"))
            .collect();
        let at = |n: &str| {
            cert.callbacks
                .iter()
                .position(|x| x.as_deref() == Some(n))
                .unwrap()
        };
        assert!(waits[at("b")], "{waits:?}");
        assert!(!waits[at("a")] && !waits[at("hi")], "{waits:?}");
        assert_eq!(answers(&cert.line), vec![serde_json::json!("bounded"); 3]);
    }

    /// A callback with no release leaves the core without a case, naming it.
    #[test]
    fn a_task_with_no_rate_refuses_the_whole_core_by_name() {
        let mut c = plain();
        c.tasks[2].arrival = None;
        let e = core_certificate(&c, "norate/0", P).unwrap_err();
        assert!(e.reason.contains("`b`"), "{e:?}");
    }

    // GitHub #8125 -- the release-basis ruling, in the certificate. `hi` on
    // the boot level with the node's parameter services, `lo` below: the six
    // request streams are the only releases nobody proved. A ceiling the
    // image's entry enforces (drop) with its cost stated is stated `proved`,
    // and every claim is bounded; a monitored one stays `unproved`, because
    // the certificate has no labelled result, and so does no ceiling at all.
    fn served(ceiling: Option<crate::arrival_ceiling::CeilingMode>) -> Core {
        use super::super::{Evidence, LevelPiece, PieceKind, Suspension, TailPiece, Term};
        let mut c = core(vec![
            timer("hi", 0, 0, 2, 10_000),
            timer("lo", 1, 0, 3, 40_000),
        ]);
        c.boot_level = Some(0);
        c.overheads.arrival_check = Some(Term {
            us: 1,
            evidence: super::super::TermEvidence::Stated,
        });
        let mut piece = TailPiece {
            c_us: Some(5),
            suspension: Some(Suspension::None),
            evidence: Some(Evidence::Measured),
            ..TailPiece::unstated("/n", PieceKind::Parameters)
        };
        for r in &mut piece.requests {
            r.min_interarrival_us = Some(100_000);
            r.ceiling = ceiling;
        }
        c.tail_pieces = vec![LevelPiece {
            level: Some(0),
            piece,
            callbacks: Vec::new(),
        }];
        c
    }

    #[test]
    fn an_enforced_request_stream_is_stated_proved_and_a_monitored_one_unproved() {
        use crate::arrival_ceiling::CeilingMode;
        let tally = |ceiling| {
            let cert = core_certificate(&served(ceiling), "served/0", P).expect("a case");
            let a = answers(&cert.line);
            let bounded = a
                .iter()
                .filter(|x| **x == serde_json::json!("bounded"))
                .count();
            (bounded, a.len())
        };
        // Two callbacks and twelve request streams (each service's piece and
        // the pass its request wakes), every one claimed.
        assert_eq!(
            tally(Some(CeilingMode::Drop)),
            (14, 14),
            "every claim bounded"
        );
        assert_eq!(
            tally(None),
            (0, 14),
            "every claim shares the streams' level or is below it"
        );
        assert_eq!(
            tally(Some(CeilingMode::Monitor)),
            (0, 14),
            "no labelled result here"
        );
    }
}

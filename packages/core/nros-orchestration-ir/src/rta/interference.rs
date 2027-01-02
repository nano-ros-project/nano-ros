// GitHub #6307 -- RFC-0151 D8, RFC-0150 9.13.
//! What the other cores cost one core through the hardware they share.
//!
//! Each core is analysed alone (partitioned scheduling). That is exact only
//! when the cores share nothing. The board's timing profile lists the shared
//! channels (`core_sharing`); each is either mitigated by a stated mechanism
//! or covered by one inflation of every execution time, measured with the
//! other cores loading the channels it covers. When every channel is dealt
//! with, every execution term charged on the core is inflated and the core
//! has no `core-interference` gap. Otherwise the gap stays and names what is
//! missing; the interference is never charged as zero.
//!
//! The inflation is a premise, not a proof: the stressed worst case of the
//! measured workload is at most `1 + permille/1000` times its worst case with
//! the other cores idle, and the real co-runners interfere no more than the
//! stated stressors. A bound resting on it carries it in
//! [`Interference::premises`], and its run in the verdict's `runs`.

use super::{Core, Term};
use crate::{
    evidence::Evidence,
    timing_profile::{ChannelKind, CoreSharing},
};

/// How a core's interference from the other cores stands.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Interference {
    /// The board's timing profile lists no shared resources.
    Unstated,
    /// These channels are neither mitigated nor covered, shown as
    /// `` `name` (kind) ``.
    Uncovered { channels: Vec<String> },
    /// Every channel is mitigated or covered; every execution term on the
    /// core was inflated by `permille` (none when every channel is
    /// mitigated).
    Covered {
        permille: Option<u32>,
        /// The inflation's evidence.
        evidence: Option<Evidence>,
        /// The profile's measuring run, for a measured inflation.
        run: Option<String>,
        /// What the bound rests on, one line each: the inflation with its
        /// stressors and channels, and each mitigation.
        premises: Vec<String>,
    },
}

impl Interference {
    /// The premises a bound on this core rests on; empty unless covered.
    #[must_use]
    pub fn premises(&self) -> &[String] {
        match self {
            Self::Covered { premises, .. } => premises,
            _ => &[],
        }
    }

    /// The `core-interference` gap's reason, or `None` when covered.
    #[must_use]
    pub fn gap_reason(&self) -> Option<String> {
        match self {
            Self::Unstated => Some(UNSTATED.to_string()),
            Self::Uncovered { channels } => {
                let one = channels.len() == 1;
                Some(format!(
                    "the other cores slow this one down through {}, which is not bounded: \
                     {} neither mitigated nor covered by an inflation in the board's timing \
                     profile, so the bound charges nothing for {}",
                    join(channels),
                    if one { "it is" } else { "they are" },
                    if one { "it" } else { "them" },
                ))
            }
            Self::Covered { .. } => None,
        }
    }
}

/// The reason when the profile lists no shared resource.
const UNSTATED: &str = "the other cores slow this one down through the hardware they share \
     (caches, buses, the memory controller, DMA), which is not bounded: the board's timing \
     profile lists none of it (`core_sharing`), so the bound charges nothing for it, and an \
     execution time measured with the other cores idle is optimistic";

fn join(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

fn kind_name(k: ChannelKind) -> &'static str {
    match k {
        ChannelKind::Cache => "cache",
        ChannelKind::Interconnect => "interconnect",
        ChannelKind::MemoryController => "memory controller",
        ChannelKind::Dma => "DMA",
        ChannelKind::Peripheral => "peripheral",
        ChannelKind::Other => "other",
    }
}

/// How `sharing` stands for a core, without touching it.
#[must_use]
pub fn assess(sharing: Option<&CoreSharing>, run: Option<&str>) -> Interference {
    let Some(sharing) = sharing else {
        return Interference::Unstated;
    };
    let uncovered = sharing.uncovered();
    if !uncovered.is_empty() {
        return Interference::Uncovered {
            channels: uncovered
                .iter()
                .map(|c| format!("`{}` ({})", c.name, kind_name(c.kind)))
                .collect(),
        };
    }
    let mut premises = Vec::new();
    let inflation = sharing.inflation.as_ref().filter(|i| {
        // An inflation covering only mitigated channels charges nothing the
        // mitigations did not already remove; it still applies, as stated.
        !i.covers.is_empty()
    });
    if let Some(i) = inflation {
        let channels = i
            .covers
            .iter()
            .map(|n| format!("`{n}`"))
            .collect::<Vec<_>>();
        premises.push(format!(
            "every execution time on this core is inflated by {} permille for {}: the \
             stressed worst case of the measured workload is at most {}.{:03} times its worst \
             case with the other cores idle, at {} evidence{}, and the real co-runners \
             interfere at most as much as {}. A cost already measured under contention is \
             inflated again, which is pessimistic",
            i.permille,
            join(&channels),
            (1000 + u64::from(i.permille)) / 1000,
            (1000 + u64::from(i.permille)) % 1000,
            evidence_name(i.evidence),
            match (i.evidence, run) {
                (Evidence::Measured, Some(r)) => format!(" (run `{r}`)"),
                _ => String::new(),
            },
            i.stressors.as_deref().map_or_else(
                || "the stated load".to_string(),
                |s| format!("the stressors: {s}")
            ),
        ));
    }
    for c in sharing.channels.iter().filter(|c| c.mitigation.is_some()) {
        premises.push(format!(
            "`{}` ({}) is mitigated: {}",
            c.name,
            kind_name(c.kind),
            c.mitigation.as_deref().unwrap_or_default()
        ));
    }
    Interference::Covered {
        permille: inflation.map(|i| i.permille),
        evidence: inflation.map(|i| i.evidence),
        run: inflation
            .filter(|i| i.evidence == Evidence::Measured)
            .and(run)
            .map(str::to_string),
        premises,
    }
}

fn evidence_name(e: Evidence) -> &'static str {
    match e {
        Evidence::Declared => "declared",
        Evidence::Derived => "derived",
        Evidence::Tested => "tested",
        Evidence::Measured => "measured",
        Evidence::Probabilistic => "probabilistic",
        Evidence::Static => "static",
    }
}

/// `c` inflated by `permille`, rounded up.
#[must_use]
pub fn inflated(c: u64, permille: u32) -> u64 {
    c.saturating_mul(1000 + u64::from(permille)).div_ceil(1000)
}

/// Inflate every execution term charged on `core` by `permille`: each
/// callback's, backend task's, interrupt handler's and tail piece's cost,
/// each lock's critical sections, the drain and the reaction hook, and the
/// kernel and executor overheads. Periods, inter-arrival times, suspensions
/// and the tick period are not execution, and stay.
///
/// Every structure is destructured whole, so a cost field added later does
/// not compile until it is decided here.
pub(crate) fn inflate_core(core: &mut Core, permille: u32) {
    let f = |c: &mut u64| *c = inflated(*c, permille);
    let fo = |c: &mut Option<u64>| {
        if let Some(c) = c {
            *c = inflated(*c, permille);
        }
    };
    let ft = |t: &mut Option<Term>| {
        if let Some(t) = t {
            t.us = inflated(t.us, permille);
        }
    };
    let Core {
        tasks,
        level_order: _,
        backend,
        backend_unstated: _,
        overheads,
        spans_cores: _,
        interference_assessed: _,
        pass_facts: _,
        pass_unbounded: _,
        slot_rmw_unstated: _,
        rmw_locks,
        interrupts,
        pass_tail: _,
        pass_tail_measured: _,
        executor_capacity: _,
        tail_pieces,
        boot_level: _,
        pass_wake: _,
        drain_link,
        reaction_hook,
        interference: _,
    } = core;
    for t in tasks {
        fo(&mut t.c_us);
    }
    for b in backend.iter_mut().flatten() {
        f(&mut b.c_us);
    }
    for i in interrupts.iter_mut().flatten() {
        f(&mut i.c_us);
    }
    for l in rmw_locks.iter_mut().flatten() {
        for u in &mut l.users {
            f(&mut u.cs_us);
        }
    }
    for p in tail_pieces {
        fo(&mut p.piece.c_us);
    }
    if let Some(d) = drain_link {
        fo(&mut d.c_us);
    }
    fo(&mut reaction_hook.c_us);
    let super::Overheads {
        tick: _,
        release,
        scheduling,
        context_switch,
        tick_handler,
        interrupt,
        ipi,
        crpd,
        monitor_check,
        pass_chores,
        pass_chores_shape,
        idle_poll,
        interrupts: board_irqs,
        core_sharing: _,
        core_sharing_run: _,
    } = overheads;
    for t in [
        release,
        scheduling,
        context_switch,
        tick_handler,
        interrupt,
        ipi,
        crpd,
        monitor_check,
        pass_chores,
        idle_poll,
    ] {
        ft(t);
    }
    if let Some(s) = pass_chores_shape {
        f(&mut s.per_entry_ns);
        f(&mut s.per_slot_ns);
    }
    for i in board_irqs.iter_mut().flatten() {
        f(&mut i.c_us);
    }
}

//! The real-time compiler's one driver (RFC-0151 D6).
//!
//! Every road that builds an image's schedule calls [`compile`]: the C/C++
//! entry road (`nros codegen entry`), the system bake (`nros
//! codegen-system`) and the `nros::main!` proc macro. A road only renders the
//! [`Compilation`]: it decides no severity, filters no finding and calls no
//! derivation itself, so the three cannot derive one image two ways (rlm's
//! design issue 52). `check-rt-driver-roads` keeps every road on this
//! function.
//!
//! The derivation's findings leave as coded [`Diagnostic`]s, each at a lint
//! level the driver decides (RFC-0151 D4): the lint's default, raised to
//! `deny` on a safety image. A road prints [`Compilation::report`] and stops
//! when it carries an error; it never decides a level itself.

// RFC-0151 M1 (#6326).

mod calls;
pub mod certify;
mod contract;
mod emit;
pub use calls::{
    check_calls, plain_subscription_level, plain_subscription_level_for, tx_overflow_denied,
    tx_overflow_denied_for,
};
pub use contract::{Checked, check_contract};
mod not_analysed;
pub use emit::{Emit, Emitted, LevelsTo, SCHEMA_VERSION, render_text};
pub use not_analysed::{DeclineReport, declined};

use std::collections::BTreeMap;

pub use nros_diagnostic_codes::{Diag, Level};
// RFC-0154 D1 (#6650): the chain verdicts `chain-compose` returns.
use nros_orchestration_ir::{
    CallbackGroupDecl,
    derive::{DerivedSchedule, ImageFacts},
    priority_plan::PriorityPlan,
    ros_launch_manifest_model::SystemModel,
};
pub use nros_rt_passes::chain;

/// What the image is built from.
#[derive(Clone, Copy, Debug)]
pub struct Inputs<'a> {
    /// The resolved model, its overlay already applied by the caller.
    pub model: &'a SystemModel,
    /// Each node's declared callback groups, keyed by node.
    pub callback_groups: &'a BTreeMap<String, Vec<CallbackGroupDecl>>,
    /// What the road resolved about the image that the model does not carry.
    pub facts: &'a ImageFacts,
}

/// What the image is built for.
#[derive(Clone, Copy, Debug)]
pub struct Target<'a> {
    /// The sched-task RTOS key (`zephyr`, `freertos`, `posix`, ...).
    pub rtos: &'a str,
    /// The image's own priority plan, when the road has it (a Zephyr image's
    /// `.config`, or a board's RTIC plan). `None` projects the plan for
    /// [`Self::rtos`] ([`PriorityPlan::for_target`]).
    pub priority_plan: Option<&'a PriorityPlan>,
}

/// How to compile.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The image's `[lints]` table, checked ([`lint_table`]). It outranks the
    /// safety profile and the defaults; it cannot lower a `forbid` or a hard
    /// error, and lowers a safety refusal only with a reason (GitHub #7966).
    pub lints: Vec<LintRow>,
    /// Run each level's validator in a release build too. A debug build and
    /// every test run them always; a release build only when asked, so a
    /// compiler bug the validator would catch cannot stop a build that did
    /// not ask.
    pub validate_levels: bool,
}

/// A raw `[lints]` table for a test: `"level"`, or `"level|reason"` for the
/// table form.
#[cfg(test)]
pub(crate) fn raw_lints(
    rows: &[(&str, &str)],
) -> BTreeMap<String, nros_orchestration_ir::leaf_system::LintSetting> {
    use nros_orchestration_ir::leaf_system::{LintSetting, ReasonedLint};
    rows.iter()
        .map(|(k, v)| {
            let setting = match v.split_once('|') {
                Some((level, reason)) => LintSetting::Reasoned(ReasonedLint {
                    level: level.to_string(),
                    reason: Some(reason.to_string()),
                }),
                None => LintSetting::from(*v),
            };
            ((*k).to_string(), setting)
        })
        .collect()
}

// GitHub #7966.
/// One checked row of an image's `[lints]` table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LintRow {
    /// The lint's name (a group's row is one row per member).
    pub name: String,
    /// The level it sets.
    pub level: Level,
    /// The reason the table gives, if any.
    pub reason: Option<String>,
}

impl LintRow {
    /// A row with no reason, the plain `name = "level"` form.
    #[must_use]
    pub fn plain(name: &str, level: Level) -> Self {
        Self {
            name: name.to_string(),
            level,
            reason: None,
        }
    }

    /// The row as the level resolver reads it.
    #[must_use]
    pub fn row(&self) -> nros_diagnostic_codes::Row<'_> {
        nros_diagnostic_codes::Row {
            name: &self.name,
            level: self.level,
            reason: self.reason.as_deref(),
        }
    }
}

impl Options {
    /// The `[lints]` table as the level resolver reads it.
    #[must_use]
    pub fn rows(&self) -> Vec<nros_diagnostic_codes::Row<'_>> {
        self.lints.iter().map(LintRow::row).collect()
    }
}

/// Check a `system.toml`'s `[lints]` table (`origin` names the file): every
/// name must be a lint some code has, and every level one of `allow`, `warn`,
/// `deny` or `forbid`. A misspelled lint is refused rather than ignored, so
/// a table can never silently do nothing. A reason, when the row states one,
/// must say something: a blank one is refused (GitHub #7966).
pub fn lint_table(
    raw: &BTreeMap<String, nros_orchestration_ir::leaf_system::LintSetting>,
    origin: &str,
) -> Result<Vec<LintRow>, String> {
    let known: Vec<&str> = nros_diagnostic_codes::ALL
        .iter()
        .filter(|e| e.is_live())
        .filter_map(|e| e.lint.map(|l| l.name))
        .collect();
    let mut rows = Vec::new();
    let mut groups = Vec::new();
    for (name, setting) in raw {
        let level = setting.level();
        let reason = match setting.reason() {
            Some(r) if r.trim().is_empty() => {
                return Err(format!(
                    "{origin}: `[lints] {name}` has an empty `reason`; say why the image \
                     sets it, or drop the reason"
                ));
            }
            r => r.map(str::to_string),
        };
        let l = Level::parse(level).ok_or_else(|| {
            format!(
                "{origin}: `[lints] {name} = \"{level}\"` is not a level; use \"allow\", \
                 \"warn\", \"deny\" or \"forbid\""
            )
        })?;
        // GitHub #6327 (RFC-0151 D15): a group's row sets each member that
        // has no row of its own.
        if let Some(g) = nros_diagnostic_codes::group(name) {
            groups.push((g, l, reason));
        } else if known.contains(&name.as_str()) {
            rows.push(LintRow {
                name: name.clone(),
                level: l,
                reason,
            });
        } else {
            return Err(format!(
                "{origin}: `[lints] {name}` names no lint or lint group; the groups are: {}; \
                 the lints are: {}",
                nros_diagnostic_codes::GROUPS
                    .iter()
                    .map(|g| g.name)
                    .collect::<Vec<_>>()
                    .join(", "),
                known.join(", ")
            ));
        }
    }
    for (g, l, reason) in &groups {
        for member in g.members {
            if !rows.iter().any(|r| r.name == *member) {
                rows.push(LintRow {
                    name: (*member).to_string(),
                    level: *l,
                    reason: reason.clone(),
                });
            }
        }
    }
    // GitHub #7888 -- the group's own row too, after its members: no lint is
    // named after a group, so a lookup never matches it, and a reader that
    // asks how strict the image is (`tx_overflow_accepted`) can see it.
    for (g, l, reason) in groups {
        rows.push(LintRow {
            name: g.name.to_string(),
            level: l,
            reason,
        });
    }
    Ok(rows)
}

/// One finding, coded and at its level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Its code.
    pub diag: Diag,
    /// The level this image gives it.
    pub level: Level,
    /// What it is about: a node, a callback, or `<system>`.
    pub subject: String,
    /// The derivation's reason.
    pub message: String,
    /// What to state or change to clear it, when the dimension says
    /// ([`help_for`]); the code's remedy otherwise.
    pub help: Option<&'static str>,
    /// GitHub #7966: the reason the image's `[lints]` table gives for
    /// lowering this safety refusal, when it does. The finding is then at the
    /// row's level and the image records it as an accepted assumption.
    pub accepted: Option<String>,
    /// GitHub #7966: the table lowers this safety refusal without a reason,
    /// so the row does not apply and the finding stays at `deny`.
    pub unreasoned: bool,
}

impl Diagnostic {
    /// `diag` about `subject`, at the level `table` and the integrity
    /// profile `profile_deny` give it, with how the table's row was taken.
    #[must_use]
    pub fn leveled(
        diag: Diag,
        table: &[nros_diagnostic_codes::Row<'_>],
        profile_deny: &[&str],
        subject: String,
        message: String,
        help: Option<&'static str>,
    ) -> Self {
        use nros_diagnostic_codes::Override;
        let entry = diag.entry();
        let how = nros_diagnostic_codes::profile_override(entry, table, profile_deny);
        Self {
            diag,
            level: nros_diagnostic_codes::level(entry, table, profile_deny),
            subject,
            message,
            help,
            accepted: match how {
                Some(Override::Accepted { reason, .. }) => Some(reason.to_string()),
                _ => None,
            },
            unreasoned: matches!(how, Some(Override::Unreasoned { .. })),
        }
    }
}

/// What a road prints, and whether it must stop.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// One line per diagnostic at `warn` or above, in order.
    pub lines: Vec<String>,
    /// The diagnostics at `deny` or `forbid`, rendered whole, when any.
    pub error: Option<String>,
}

impl Report {
    /// Print the lines to stderr, as every road shows a finding; the error,
    /// when there is one, for the road to stop on.
    ///
    /// # Errors
    ///
    /// The report's error: a finding at `deny` or `forbid`.
    pub fn print(&self) -> Result<(), String> {
        for line in &self.lines {
            eprintln!("{line}");
        }
        self.error.clone().map_or(Ok(()), Err)
    }
}

/// The result every road renders.
#[derive(Debug)]
pub struct Compilation {
    /// The derived schedule: the sched tasks, overrides and placements the
    /// roads emit.
    pub schedule: DerivedSchedule,
    /// Whether the image is a safety image: its contract supervises a deadline.
    pub safety: bool,
    /// The derivation's findings, coded and leveled.
    pub diagnostics: Vec<Diagnostic>,
    /// The levels the schedule was lowered through.
    pub ir: nros_rt_passes::Ir,
    /// Each pass's result, by name.
    pub results: nros_rt_passes::Results,
    /// GitHub #7888 -- whether the image refuses a publish from a thread no
    /// sched task declared after the first pass (`rt-tx-overflow` at
    /// `deny`), or only warns of it. Its premise is stated either way.
    pub tx_overflow_enforced: bool,
}

/// The lints a safety image raises to `deny`: a guarantee it relies on is
/// shown broken or unbounded, rests on a fact nobody stated, or assumes a
/// construct the board does not realize. The user's ruling of 2026-12-13
/// (RFC-0151 Q8): stop on unchecked assumptions and on build-versus-analysis
/// mismatches, accepting that every safety image stops until its premises are
/// stated. An execution time stated by hand is an unchecked assumption too,
/// so `rt-evidence` is denied. `rt-level-merge` stays a warning: a merge is
/// analysed, not assumed.
pub const SAFETY_DENY: &[&str] = &[
    "rt-unbounded-release",
    "rt-deadline-infeasible",
    "rt-premise",
    "rt-realization",
    // #6457: a safety verdict needs an execution time measured or bounded.
    "rt-evidence",
    // #6311: a hazard's FTTI provably missed, or not shown, on the realized
    // latencies (RFC-0150 S8.R5r).
    "rt-ftti",
    // #6650: an end-to-end chain with no bound, with a construct the
    // composition refuses, or bounded above its requirement (RFC-0154 D1).
    "rt-chain-unbounded",
    "rt-chain-unanalysable",
    "rt-chain-misses",
    // GitHub #6767: a deferred write's drain time is a stated claim about
    // the link; a safety image accepts it explicitly.
    "rt-link-assumption",
    // GitHub #7058, user ruling 2026-12-22: a safety image whose response
    // times nothing analysed stops.
    "rt-not-analysed",
    // GitHub #6326, nros 142's ruling: an async client with no timeout; the
    // image's own `[lints]` may accept it.
    "rt-call-unbounded",
    // GitHub #6327, RFC-0151 D15 and Q8: the `nros::analysable` group, every
    // member (`nros_diagnostic_codes::ANALYSABLE`).
    "rt-profile-interrupts",
    "rt-profile-suspension",
    "rt-profile-lock-protocol",
    "rt-profile-pass-lock",
    "rt-profile-reaction",
    "rt-profile-split-node",
    // GitHub #7888: a publish from a thread outside the declared sched tasks.
    "rt-tx-overflow",
    // GitHub #7556 follow-up (manager ruling 2026-12-23): a plain
    // subscription on a protected topic is never told about a refused frame.
    "e2e-plain-subscription",
];

pub use nros_rt_passes::{diag_for, help_for};

/// Something an image's timing evidence rests on that nothing checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Assumption {
    /// What is assumed, as the evidence states it.
    pub text: &'static str,
    /// The GitHub issue whose check will replace the assumption.
    pub issue: u32,
    /// The finding that reports it.
    pub diag: Diag,
}

// The user's ruling of 2026-12-16 on #6819: for this gap alone, a safety image
// builds with the assumption in its evidence instead of stopping (an exception
// to RFC-0151 Q8). Delete the row, and retire the code, when I(n) covers timers
// and guard conditions: it is a checked fact then.
/// What a safety image's evidence assumes and nothing checks.
pub const SAFETY_ASSUMPTIONS: &[Assumption] = &[Assumption {
    text: "no timer or guard condition is created after the first spin",
    issue: 6819,
    diag: Diag::RtLateCreation,
}];

impl Diagnostic {
    /// One line: the head, the subject and reason, and where to read more.
    #[must_use]
    pub fn line(&self) -> String {
        let e = self.diag.entry();
        let head = if self.level.is_error() {
            "error"
        } else {
            "warning"
        };
        let lint = e
            .lint
            .map(|l| format!("lint {}; ", l.name))
            .unwrap_or_default();
        format!(
            "{head}[{}]: {}: {} ({lint}explain: nros code show {})",
            e.code, self.subject, self.message, e.code
        )
    }
}

/// One assumption a compilation's evidence rests on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assumed {
    /// What is assumed.
    pub text: String,
    /// The GitHub issue whose check will replace it; `None` for an
    /// assumption the image states and no check can replace (a claim about
    /// the network).
    pub issue: Option<u32>,
    /// The finding that reports it.
    pub diag: Diag,
    /// GitHub #7966: the reason, when the image accepted the assumption
    /// itself by lowering a safety refusal in its `[lints]` table.
    pub accepted: Option<String>,
}

// GitHub #6767 -- RFC-0151 D18.
/// The assumption a deferred write's bound rests on: the link drains the
/// socket's buffer within the stated time. `None` without a deferred write.
fn link_assumption(ir: &nros_rt_passes::Ir) -> Option<Assumed> {
    let w = ir.rir.as_ref()?.rmw_write.as_ref()?;
    let d = w.deferral_us?;
    Some(Assumed {
        text: format!("the link drains the socket's buffer within {d} µs (`deferral_us`)"),
        issue: None,
        diag: Diag::RtLinkAssumption,
        accepted: None,
    })
}

// GitHub #8125.
/// What a checked arrival ceiling of a built-in service rests on: the
/// image's entry code was generated with the check, as the road that
/// generated it states, and the analysis takes the generator's word for it.
/// One per mode, naming its services; none without such a check.
fn arrival_ceiling_assumptions(ir: &nros_rt_passes::Ir) -> Vec<Assumed> {
    use nros_orchestration_ir::arrival_ceiling::CeilingMode;
    [CeilingMode::Drop, CeilingMode::Monitor]
        .into_iter()
        .filter_map(|mode| {
            let services: Vec<String> = ir
                .tir
                .tail
                .iter()
                .flat_map(|p| &p.requests)
                .filter(|r| r.ceiling == Some(mode))
                .map(|r| format!("`{}`", r.service))
                .collect();
            if services.is_empty() {
                return None;
            }
            // The ros-contract owner's addition: an enforced stream names its
            // enforcing mechanism, a realizer premise.
            let premise = match mode {
                CeilingMode::Drop => {
                    "their requests' releases count as proved, on the premise of a drop at each \
                     built-in service's arrival ceiling, enforced by the executor's per-service \
                     token bucket. A dropped request is not charged as loss against any \
                     `max_outage`: a service contract states none, and the analysis charges \
                     loss for no endpoint yet"
                }
                CeilingMode::Monitor => {
                    "their requests' releases count as monitored, by the executor's per-service \
                     token bucket at each built-in service's arrival ceiling, so only the result \
                     labelled with that assumption uses them"
                }
            };
            Some(Assumed {
                text: format!(
                    "the image's entry code was generated with the `{}` arrival-ceiling check \
                     on {}: its generator emitted the check, and the analysis does not inspect \
                     the binary. With the check's cost stated (`arrival_check_ns`), {premise}",
                    mode.stated(),
                    services.join(", ")
                ),
                issue: None,
                diag: Diag::RtNotRealized,
                accepted: None,
            })
        })
        .collect()
}

// GitHub #7888 (manager ruling 2026-12-27) -- no build can see a thread a
// Rust program spawns, so a safety image's guarantee rests on this, and the
// image enforces it at run time (the publish is refused) rather than by a
// check the build makes. Stated so the dependence is visible.
/// The premise a staged publish rests on: no thread outside the declared
/// sched tasks publishes after the first pass. Every image states it: one
/// whose `rt-tx-overflow` lint denies it enforces it at run time (the publish
/// is refused), any other only warns of it (manager ruling 2026-12-27).
fn tx_overflow_premise(enforced: bool) -> Assumed {
    let how = if enforced {
        "enforced at run time: such a publish is refused"
    } else {
        "warned at run time, not enforced"
    };
    Assumed {
        text: format!(
            "no publish from a thread outside the declared sched tasks after the first pass \
             ({how})"
        ),
        issue: None,
        diag: Diag::RtTxOverflow,
        accepted: None,
    }
}

/// The image facts the analysis reads: `facts`, plus the overflow path's
/// nested lock when the image explicitly accepts a publish from an undeclared
/// thread (`calls::tx_overflow_accepted`), and nothing added otherwise.
fn analysed_facts<'a>(
    image_safety: bool,
    opts: &Options,
    facts: &'a ImageFacts,
) -> std::borrow::Cow<'a, ImageFacts> {
    if calls::tx_overflow_accepted(image_safety, opts) {
        let mut f = facts.clone();
        f.rmw_locks
            .get_or_insert_with(Vec::new)
            .push(tx_overflow_lock());
        std::borrow::Cow::Owned(f)
    } else {
        std::borrow::Cow::Borrowed(facts)
    }
}

/// The overflow path of the publish staging slots as a lock: the executor's
/// (priority-inheriting) lock, taken by a publish from an undeclared thread,
/// held while the RMW takes its own, so it nests.
fn tx_overflow_lock() -> nros_orchestration_ir::rta::RmwLockFact {
    use nros_orchestration_ir::rta::{CallbackClass, Holder, HolderUse, LockProtocol, RmwLockFact};
    RmwLockFact {
        name: "nros.tx_overflow".into(),
        protocol: Some(LockProtocol::Inheritance),
        io: false,
        nests: Some(true),
        evidence: nros_orchestration_ir::evidence::Evidence::Derived,
        users: vec![HolderUse {
            holder: Holder::Callbacks {
                class: CallbackClass::Callbacks,
            },
            cs_us: 0,
        }],
    }
}

impl Compilation {
    /// The unchecked assumptions this image's evidence rests on. No `[lints]`
    /// row removes one: a row sets how loudly the build says it. A safety
    /// refusal the image's `[lints]` table lowers with a reason is one more,
    /// accepted by the image (GitHub #7966): one entry per lint, naming its
    /// findings' subjects.
    #[must_use]
    pub fn assumptions(&self) -> Vec<Assumed> {
        let fixed = if self.safety { SAFETY_ASSUMPTIONS } else { &[] };
        fixed
            .iter()
            .map(|a| Assumed {
                text: a.text.to_string(),
                issue: Some(a.issue),
                diag: a.diag,
                accepted: None,
            })
            .chain(link_assumption(&self.ir))
            .chain(arrival_ceiling_assumptions(&self.ir))
            .chain(Some(tx_overflow_premise(self.tx_overflow_enforced)))
            .chain(accepted_overrides(&self.diagnostics))
            .collect()
    }

    /// What `road` prints: every diagnostic not at `allow`, one line each,
    /// prefixed with the road's name, and the error when any is at `deny` or
    /// `forbid` (a refusal of the derivation is `forbid`).
    #[must_use]
    pub fn report(&self, road: &str) -> Report {
        render(road, self.safety, &self.diagnostics)
    }
}

// GitHub #7966 -- the user's ruling of 2026-12-27.
/// The safety refusals `diagnostics` show lowered with a reason, one per
/// lint in first-seen order, as accepted assumptions.
fn accepted_overrides(diagnostics: &[Diagnostic]) -> Vec<Assumed> {
    let mut out: Vec<(Diag, String, Vec<&str>)> = Vec::new();
    for d in diagnostics {
        let Some(reason) = &d.accepted else { continue };
        match out.iter_mut().find(|(diag, _, _)| *diag == d.diag) {
            Some((_, _, subjects)) => subjects.push(&d.subject),
            None => out.push((d.diag, reason.clone(), vec![&d.subject])),
        }
    }
    out.into_iter()
        .map(|(diag, reason, subjects)| {
            let e = diag.entry();
            let name = e.lint.map_or("", |l| l.name);
            Assumed {
                text: format!(
                    "the image accepts `{name}` ({}) on {}: {reason}",
                    e.code,
                    subjects.join(", ")
                ),
                issue: None,
                diag,
                accepted: Some(reason),
            }
        })
        .collect()
}

/// What `road` prints for `diagnostics`: every one not at `allow`, one line
/// each, prefixed with the road's name, then the block of safety refusals the
/// image's `[lints]` table lowers with a reason, and the error when any is at
/// `deny` or `forbid`. `safety` says the image supervises a deadline.
fn render(road: &str, safety: bool, diagnostics: &[Diagnostic]) -> Report {
    let mut out = Report::default();
    let mut errors = Vec::new();
    for d in diagnostics {
        if d.level == Level::Allow {
            continue;
        }
        out.lines.push(format!("{road}: {}", d.line()));
        if d.level.is_error() {
            let lint = d
                .diag
                .entry()
                .lint
                .filter(|l| l.default != Level::Forbid)
                .map(|l| {
                    let missing = if d.unreasoned {
                        format!(
                            "\n  note: `[lints] {}` lowers a safety refusal and gives no reason, \
                             so it does not apply; on this image a lowering must say why",
                            l.name
                        )
                    } else {
                        String::new()
                    };
                    let row = if safety {
                        format!("{} = {{ level = \"warn\", reason = \"<why>\" }}", l.name)
                    } else {
                        format!("{} = \"warn\"", l.name)
                    };
                    format!(
                        "{missing}\n  or, if it cannot be stated yet, accept it for this image \
                         in system.toml: `[lints] {row}`"
                    )
                })
                .unwrap_or_default();
            errors.push(format!(
                "{}\n  help: {}{lint}",
                d.line(),
                d.help.unwrap_or(d.diag.entry().remedy)
            ));
        }
    }
    let accepted = accepted_overrides(diagnostics);
    if !accepted.is_empty() {
        out.lines.push(format!(
            "{road}: this image overrides {} safety refusal(s) in its `[lints]` table; each is \
             an accepted assumption in the report:",
            accepted.len()
        ));
        for a in &accepted {
            out.lines.push(format!("{road}:   {}", a.text));
        }
    }
    if !errors.is_empty() {
        let why = if safety {
            "this image supervises a deadline, so "
        } else {
            ""
        };
        out.error = Some(format!(
            "{road}: {why}{} finding(s) at `deny` or `forbid` stop the build:\n{}",
            errors.len(),
            errors.join("\n")
        ));
    }
    out
}

// GitHub #6326 -- RFC-0151 M1: no uncoded refusal reaches a user.
/// The code of a refusal of the derivation. Neither is a lint, so each is
/// `forbid`: no `[lints]` row lowers a refusal.
fn refusal_diag(kind: nros_orchestration_ir::derive::RefusalKind) -> Diag {
    use nros_orchestration_ir::derive::RefusalKind;
    match kind {
        RefusalKind::Unanalysable => Diag::RtSafetyUnbounded,
        RefusalKind::UnrealizedBound => Diag::RtSafetyUnrealized,
    }
}

/// Code and level the findings: every refusal of the derivation, every
/// degradation of the lowering, then each validator's and pass's finding in
/// run order.
fn diagnostics_of(
    schedule: &DerivedSchedule,
    findings: &[nros_rt_passes::Finding],
    safety: bool,
    link: Option<Assumed>,
    opts: &Options,
) -> Vec<Diagnostic> {
    let deny: &[&str] = if safety { SAFETY_DENY } else { &[] };
    let table = opts.rows();
    let leveled = |diag: Diag, subject: String, message: String, help| {
        Diagnostic::leveled(diag, &table, deny, subject, message, help)
    };
    // A refusal of an unbounded release and the `rt-unbounded-release` lint
    // on the same callback state one fact. The refusal stops the build
    // whatever the lint's level, so the lint is not printed beside it: its
    // advice to accept it for the image could not build the image.
    let refused_unbounded = |diag: Diag, subject: &str| {
        diag == Diag::RtUnboundedRelease
            && schedule.refusals.iter().any(|r| {
                r.kind == nros_orchestration_ir::derive::RefusalKind::Unanalysable
                    && r.subject == subject
            })
    };
    let mut out = Vec::new();
    for r in &schedule.refusals {
        out.push(leveled(
            refusal_diag(r.kind),
            r.subject.clone(),
            r.reason.clone(),
            None,
        ));
    }
    for d in &schedule.degradations {
        // A dimension with no code still reaches the user, as a realization
        // finding; the test `every_dimension_has_a_code` keeps that empty.
        let diag = diag_for(d.dim).unwrap_or(Diag::RtNotRealized);
        if refused_unbounded(diag, &d.node) {
            continue;
        }
        out.push(leveled(
            diag,
            d.node.clone(),
            format!("[{}] {}", d.dim, d.reason),
            help_for(d.dim),
        ));
    }
    for f in findings {
        if refused_unbounded(f.diag, &f.subject) {
            continue;
        }
        out.push(leveled(
            f.diag,
            f.subject.clone(),
            f.message.clone(),
            f.help,
        ));
    }
    if safety {
        for a in SAFETY_ASSUMPTIONS {
            out.push(leveled(
                a.diag,
                "<system>".into(),
                format!("the timing evidence assumes, unchecked, that {}", a.text),
                None,
            ));
        }
    }
    if let Some(a) = link {
        out.push(leveled(
            a.diag,
            "<system>".into(),
            format!(
                "the timing evidence assumes, as the board states, that {}",
                a.text
            ),
            None,
        ));
    }
    out
}

/// On a safety image, the S1 refusal of every release derived later that the
/// fixed point left with no bound (none ran: none bound), added to the
/// schedule's refusals. The S1 stop skipped it because this driver follows;
/// a refusal is no lint, so an image's `[lints]` table cannot lower it, and
/// every road stops on it as on any other refusal of the derivation.
// GitHub #6812 -- 142's ruling (option b).
fn refuse_unbounded_derived_releases(
    schedule: &mut DerivedSchedule,
    results: &nros_rt_passes::Results,
) {
    let fp = results
        .get::<Option<nros_rt_passes::fixed_point::FixedPoint>>("fixed-point")
        .and_then(Option::as_ref);
    let refused = nros_orchestration_ir::derive::derived_release_refusals(&schedule.m1, |cb| {
        fp.is_none_or(|fp| !fp.bounds(cb))
    });
    schedule.refusals.extend(refused);
}

/// Compile one image's schedule.
pub fn compile(inputs: &Inputs<'_>, target: &Target<'_>, opts: &Options) -> Compilation {
    let projected;
    let plan = match target.priority_plan {
        Some(p) => p,
        None => {
            projected = PriorityPlan::for_target(target.rtos);
            &projected
        }
    };
    // GitHub #7888 -- an image that explicitly accepts a publish from an
    // undeclared thread states the overflow path as the lock it is: the
    // executor's lock held around the RMW's, a nested section, so the
    // analysis refuses its locks rather than bound them without it.
    let image_safety = !nros_orchestration_ir::derive::supervised_nodes(inputs.model).is_empty();
    let facts = analysed_facts(image_safety, opts, inputs.facts);
    let facts = &*facts;
    let (mut schedule, ir) = nros_rt_passes::lower(
        inputs.model,
        target.rtos,
        inputs.callback_groups,
        plan,
        facts,
    );
    // A validator's finding is a bug in the compiler; it is reported in the
    // same stream, before the passes that read the level.
    let mut findings = if opts.validate_levels || cfg!(debug_assertions) {
        ir.validate()
    } else {
        Vec::new()
    };
    // The registry is fixed at build time and `the_registry_is_well_formed`
    // orders it, so an order error cannot reach a user's build.
    let (results, pass_findings) = nros_rt_passes::run(nros_rt_passes::registry(), &ir)
        .unwrap_or_else(|e| panic!("the real-time passes cannot be ordered: {e}"));
    findings.extend(pass_findings);
    let safety = ir.safety;
    if safety {
        refuse_unbounded_derived_releases(&mut schedule, &results);
    }
    let mut diagnostics = diagnostics_of(&schedule, &findings, safety, link_assumption(&ir), opts);
    diagnostics.extend(not_analysed::hazards_unsupervised(inputs.model, opts));
    Compilation {
        schedule,
        safety,
        diagnostics,
        ir,
        results,
        tx_overflow_enforced: tx_overflow_denied_for(safety, opts),
    }
}

#[cfg(test)]
mod tests;

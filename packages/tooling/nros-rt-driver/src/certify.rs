// RFC-0154 D8a, the second step: run ros-contract's checker on the
// certificate a compilation wrote, and turn its answers into a verdict on
// each callback's bound.
//! Checking the per-build certificate.
//!
//! A compilation writes its certificate beside its levels
//! ([`crate::LevelsTo::certificate_path`]): one `rta-check` case per core.
//! This module runs the checker on it, keeps the checker's answers beside
//! it, and reads them back as one [`CallbackCheck`] per analysed callback:
//!
//! - **certified**: the checker answered `bounded` for every claim about the
//!   callback, and no claim's bound is above the one the analysis reports;
//! - **analysed**: the analysis bounds it, and no checker vouches for it,
//!   with the reason (the core has no case, the checker answered
//!   `unanalysable`, or no checker was run);
//! - **refused**: the checker answered `not_shown`, so the analysis's claim
//!   is reported as refused, never quietly downgraded.
//!
//! Only the checker's own answer makes a bound certified. The Rust port of
//! the checker stays differential evidence and is never consulted here.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write as _,
    path::Path,
    process::{Command, Stdio},
};

use nros_orchestration_ir::rta::{CoreCase, Outcome, STREAM, SystemCertificate};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The checker could not judge the certificate: it is the encoder's fault
/// (a case the checker cannot decode) or the tool's, and the build stops.
#[derive(Debug)]
pub enum CheckError {
    /// The checker could not be started or read.
    Run(std::io::Error),
    /// It exited with a failure, or printed an `error` line.
    Refused(String),
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Run(e) => write!(f, "running the certificate checker: {e}"),
            Self::Refused(why) => write!(f, "the certificate checker refused a case: {why}"),
        }
    }
}

impl std::error::Error for CheckError {}

/// Run `checker` on the certificate `jsonl` and return its answer lines.
/// An `error` line or a failing exit is a [`CheckError::Refused`].
pub fn run_checker(checker: &Path, jsonl: &str) -> Result<Vec<Value>, CheckError> {
    run(Command::new(checker), jsonl)
}

/// [`run_checker`] over a prepared command.
fn run(mut cmd: Command, jsonl: &str) -> Result<Vec<Value>, CheckError> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(CheckError::Run)?;
    child
        .stdin
        .take()
        .expect("piped")
        .write_all(jsonl.as_bytes())
        .map_err(CheckError::Run)?;
    let out = child.wait_with_output().map_err(CheckError::Run)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = Vec::new();
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        let v: Value = serde_json::from_str(l)
            .map_err(|e| CheckError::Refused(format!("an unreadable answer line `{l}`: {e}")))?;
        if let Some(e) = v.get("error") {
            return Err(CheckError::Refused(format!(
                "case `{}`: {e}",
                v.get("id").and_then(Value::as_str).unwrap_or("?")
            )));
        }
        lines.push(v);
    }
    if !out.status.success() {
        return Err(CheckError::Refused(format!(
            "it exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(lines)
}

/// What the checker says of one callback's bound.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum CallbackVerdict {
    /// Every claim about it is `bounded`, none above the analysis's bound.
    Certified,
    /// The analysis bounds it and no checker vouches for it.
    Analysed { why: String },
    /// The checker refused a claim about it (`not_shown`).
    Refused { case: String },
}

/// One analysed callback's verdict.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CallbackCheck {
    pub callback: String,
    pub core: Option<u32>,
    /// The analysis's bound, µs.
    pub analysis_r_us: u64,
    /// The largest bound the certificate claims for it, µs, when its core
    /// has a case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub certificate_r_us: Option<u64>,
    #[serde(flatten)]
    pub verdict: CallbackVerdict,
    // RFC-0154 D8a (format 6).
    /// For a certified bound, the stream deliveries it rests on: stated by
    /// the build, printed by the checker as assumed, never checked by it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assumes: Vec<String>,
}

/// The callback a certificate task stands for: a stream of a callback is
/// the callback.
fn callback_of(task: &str) -> &str {
    task.split_once(STREAM).map_or(task, |(c, _)| c)
}

/// The analysis's bound on a verdict, when it states one.
fn bound_of(o: &Outcome) -> Option<u64> {
    match o {
        Outcome::Meets { r_us } | Outcome::MeetsWeaklyHard { r_us, .. } => Some(*r_us),
        _ => None,
    }
}

// GitHub #6645.
/// What [`verdicts`] needs of a compilation, as plain data: each core's
/// case (its line, each claim's callback and bound), the analysis's bound
/// on each callback, the core's premises, and the system's streams. A road
/// that holds no [`crate::Compilation`] (the `nros::main!` road, whose
/// compilation ran in the macro) reads it back from the levels the
/// compilation embedded, and checks the certificate the same way.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerdictInputs {
    pub cores: Vec<CoreInputs>,
    pub system: Option<SystemInputs>,
}

/// One core of [`VerdictInputs`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreInputs {
    pub core: Option<u32>,
    /// The case, or why the core has none.
    pub case: Result<CaseInputs, String>,
    /// What a certified bound on the core rests on that no checker checks.
    pub premises: Vec<String>,
    /// Each callback the analysis bounds, with its bound, µs, in order.
    pub bounds: Vec<(String, u64)>,
}

/// A core's case: its `rta-check` line, and per claim, in task order, the
/// callback it is about and its bound, µs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaseInputs {
    pub line: String,
    pub callbacks: Vec<Option<String>>,
    pub bounds_us: Vec<u64>,
}

/// The system of the cores' cases: the core of each case, and its streams.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemInputs {
    pub cases: Vec<usize>,
    pub streams: Vec<StreamInputs>,
}

/// One stream: consumer and producer as `(case, task)`, and its delivery
/// window, µs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamInputs {
    pub consumer: (usize, usize),
    pub producer: (usize, usize),
    pub dmin: u64,
    pub dmax: u64,
}

impl VerdictInputs {
    /// The inputs of a compilation's certificate cases, the analysis's
    /// verdicts and its system certificate.
    #[must_use]
    pub fn new(
        cores: &[CoreCase],
        analysis: &[nros_orchestration_ir::rta::CoreVerdicts],
        system: Option<&SystemCertificate>,
    ) -> Self {
        Self {
            cores: cores
                .iter()
                .zip(analysis)
                .map(|(cc, cv)| CoreInputs {
                    core: cc.core,
                    case: match &cc.case {
                        Ok(c) => Ok(CaseInputs {
                            line: c.line.clone(),
                            callbacks: c.callbacks.clone(),
                            bounds_us: c.bounds_us.clone(),
                        }),
                        Err(no) => Err(no.reason.clone()),
                    },
                    premises: cc.premises.clone(),
                    bounds: cv
                        .verdicts
                        .iter()
                        .filter_map(|v| Some((v.callback.clone(), bound_of(&v.outcome)?)))
                        .collect(),
                })
                .collect(),
            system: system.map(|s| SystemInputs {
                cases: s.cases.clone(),
                streams: s
                    .streams
                    .iter()
                    .map(|st| StreamInputs {
                        consumer: (st.consumer.case, st.consumer.task),
                        producer: (st.producer.case, st.producer.task),
                        dmin: st.dmin,
                        dmax: st.dmax,
                    })
                    .collect(),
            }),
        }
    }

    /// Join the checker's `answers` (or `Err` when no checker ran, with
    /// why) with the cases and the analysis's bounds: one entry per callback
    /// the analysis bounds, in core then callback order.
    #[must_use]
    pub fn verdicts(&self, answers: Result<&[Value], &str>) -> Vec<CallbackCheck> {
        let system = self.system.as_ref();
        // The streams the checker printed as holding (format 6).
        let held: BTreeSet<usize> = match (answers, system) {
            (Ok(lines), Some(_)) => lines
                .iter()
                .filter(|v| v.get("assumed").is_some())
                .filter_map(|v| v.get("stream")?.as_u64())
                .filter_map(|k| usize::try_from(k).ok())
                .collect(),
            _ => BTreeSet::new(),
        };
        // (case id, task) -> answer.
        let answer: BTreeMap<(String, u64), Value> = match answers {
            Ok(lines) => lines
                .iter()
                .filter_map(|v| {
                    Some((
                        (v.get("id")?.as_str()?.to_string(), v.get("task")?.as_u64()?),
                        v.get("answer")?.clone(),
                    ))
                })
                .collect(),
            Err(_) => BTreeMap::new(),
        };
        let mut out = Vec::new();
        for (ci, cc) in self.cores.iter().enumerate() {
            for (callback, analysis_r_us) in &cc.bounds {
                let analysis_r_us = *analysis_r_us;
                let entry = |certificate_r_us, verdict| CallbackCheck {
                    callback: callback.clone(),
                    core: cc.core,
                    analysis_r_us,
                    certificate_r_us,
                    verdict,
                    assumes: Vec::new(),
                };
                let cert = match &cc.case {
                    Err(reason) => {
                        out.push(entry(
                            None,
                            CallbackVerdict::Analysed {
                                why: format!("its core has no certificate case: {reason}"),
                            },
                        ));
                        continue;
                    }
                    Ok(c) => c,
                };
                let id = serde_json::from_str::<Value>(&cert.line)
                    .ok()
                    .and_then(|l| l.get("id").and_then(Value::as_str).map(str::to_string))
                    .unwrap_or_default();
                let claims: Vec<(u64, u64)> = cert
                    .callbacks
                    .iter()
                    .zip(&cert.bounds_us)
                    .enumerate()
                    .filter(|(_, (n, _))| n.as_deref().map(callback_of) == Some(callback.as_str()))
                    .map(|(k, (_, r))| (k as u64, *r))
                    .collect();
                let cert_r = claims.iter().map(|(_, r)| *r).max();
                if claims.is_empty() {
                    out.push(entry(
                        None,
                        CallbackVerdict::Analysed {
                            why: "the certificate makes no claim about it".to_string(),
                        },
                    ));
                    continue;
                }
                if let Err(why) = answers {
                    out.push(entry(
                        cert_r,
                        CallbackVerdict::Analysed {
                            why: why.to_string(),
                        },
                    ));
                    continue;
                }
                let mut verdict = CallbackVerdict::Certified;
                for (k, _) in &claims {
                    match answer.get(&(id.clone(), *k)) {
                        Some(Value::String(s)) if s == "bounded" => {}
                        Some(Value::String(s)) if s == "not_shown" => {
                            verdict = CallbackVerdict::Refused { case: id.clone() };
                            break;
                        }
                        // `invalid`: the claim's numbers make no core, which
                        // the checker reports as a result rather than a refusal.
                        Some(a) => {
                            let why =
                                match (a.as_str(), a.get("unanalysable").and_then(Value::as_str)) {
                                    (Some(s), _) => s.to_string(),
                                    (_, Some(w)) => format!("unanalysable {w}"),
                                    _ => a.to_string(),
                                };
                            verdict = CallbackVerdict::Analysed {
                                why: format!("the checker answered {why}"),
                            };
                        }
                        None => {
                            verdict = CallbackVerdict::Analysed {
                                why: "the checker gave no answer for its claim".to_string(),
                            };
                        }
                    }
                }
                if verdict == CallbackVerdict::Certified
                    && cert_r.is_some_and(|r| r > analysis_r_us)
                {
                    verdict = CallbackVerdict::Analysed {
                        why: format!(
                            "the certificate proves only {} us, a weaker bound than the \
                             analysis's {analysis_r_us} us",
                            cert_r.unwrap_or(0)
                        ),
                    };
                }
                let certified = verdict == CallbackVerdict::Certified;
                let mut check = entry(cert_r, verdict);
                if certified && let Some(sys) = system {
                    let ks: Vec<usize> = claims
                        .iter()
                        .filter_map(|(k, _)| usize::try_from(*k).ok())
                        .collect();
                    check.assumes = self.assumptions(sys, &held, ci, &ks);
                }
                // GitHub #6307: a certified bound on an inflated or mitigated
                // core rests on the board's statement of its shared hardware,
                // which no checker checks.
                if certified {
                    check.assumes.extend(cc.premises.iter().cloned());
                }
                out.push(check);
            }
        }
        out
    }

    /// The held streams the claims `ks` of core `core` rest on: each stream
    /// into the same case at the claim's level or a more urgent one, and,
    /// through its producer's claim, every stream that one rests on.
    fn assumptions(
        &self,
        sys: &SystemInputs,
        held: &BTreeSet<usize>,
        core: usize,
        ks: &[usize],
    ) -> Vec<String> {
        let Some(case) = sys.cases.iter().position(|&c| c == core) else {
            return Vec::new();
        };
        let cert_of = |c: usize| self.cores[sys.cases[c]].case.as_ref().ok();
        let mut todo: Vec<(usize, usize)> = ks.iter().map(|&t| (case, t)).collect();
        let mut seen = BTreeSet::new();
        let mut used = BTreeSet::new();
        while let Some((c, t)) = todo.pop() {
            if !seen.insert((c, t)) {
                continue;
            }
            let Some(cert) = cert_of(c) else { continue };
            let Some(level) = level_of(&cert.line, t) else {
                continue;
            };
            for (k, s) in sys.streams.iter().enumerate() {
                if !held.contains(&k) || s.consumer.0 != c {
                    continue;
                }
                if level_of(&cert.line, s.consumer.1).is_some_and(|l| l <= level) {
                    used.insert(k);
                    todo.push(s.producer);
                }
            }
        }
        let name = |c: usize, t: usize| {
            cert_of(c)
                .and_then(|cert| cert.callbacks.get(t).cloned().flatten())
                .map_or_else(|| "?".to_string(), |n| callback_of(&n).to_string())
        };
        used.into_iter()
            .map(|k| {
                let s = &sys.streams[k];
                format!(
                    "`{}` takes each message of `{}` {}..{} us after `{}` emits it",
                    name(s.consumer.0, s.consumer.1),
                    name(s.producer.0, s.producer.1),
                    s.dmin,
                    s.dmax,
                    name(s.producer.0, s.producer.1),
                )
            })
            .collect()
    }
}

/// Join the checker's `answers` (or `None` when no checker ran, with why)
/// with the certificate's `cores` and the analysis's `verdicts`: one entry
/// per callback the analysis bounds, in core then callback order.
#[must_use]
pub fn verdicts(
    cores: &[CoreCase],
    analysis: &[nros_orchestration_ir::rta::CoreVerdicts],
    system: Option<&SystemCertificate>,
    answers: Result<&[Value], &str>,
) -> Vec<CallbackCheck> {
    VerdictInputs::new(cores, analysis, system).verdicts(answers)
}

// GitHub #6645 -- shared by a compilation's own check and by the levels a
// compilation embedded.
/// Check the certificate `jsonl` (written beside the levels in `to`) with
/// `checker`, keep its answers beside it, and write the verdict on each
/// callback's bound. With no checker, every bound is analysed, naming how
/// to get one, and any answers an earlier run kept are removed.
pub fn check_into(
    inputs: &VerdictInputs,
    jsonl: &str,
    to: &crate::LevelsTo,
    checker: Option<&Path>,
) -> Result<Vec<CallbackCheck>, CheckError> {
    let io = CheckError::Run;
    let checks = match checker {
        Some(c) => {
            let answers = run_checker(c, jsonl)?;
            let text: String = answers.iter().map(|a| format!("{a}\n")).collect();
            std::fs::write(to.answers_path(), text).map_err(io)?;
            inputs.verdicts(Ok(&answers))
        }
        None => {
            match std::fs::remove_file(to.answers_path()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
                _ => {}
            }
            inputs.verdicts(Err(
                "no certificate checker was run: provision ros-contract's `rta-check` with \
                 `nros setup --tool rta-check`",
            ))
        }
    };
    let text = serde_json::to_string_pretty(&checks).expect("serialisable") + "\n";
    std::fs::write(to.verdicts_path(), text).map_err(io)?;
    Ok(checks)
}

/// The level a case line states for task `t`.
fn level_of(line: &str, t: usize) -> Option<u64> {
    serde_json::from_str::<Value>(line).ok()?["facts"]["tasks"][t]["level"].as_u64()
}

#[cfg(test)]
mod tests {
    use nros_orchestration_ir::{
        evidence::Evidence,
        rta::{CoreCertificate, CoreVerdicts, NoCase, Verdict},
    };
    use serde_json::json;

    use super::*;

    fn met(callback: &str, r_us: u64) -> Verdict {
        Verdict {
            callback: callback.into(),
            rule: "S7.R1",
            outcome: Outcome::Meets { r_us },
            evidence: Evidence::Measured,
            gaps: Vec::new(),
            findings: Vec::new(),
            runs: Vec::new(),
            weakest: None,
        }
    }

    /// One core whose case claims `a` (two streams, 5 and 6 us), `b` (4 us)
    /// and a backend-free task that is no callback; the analysis bounds `a`
    /// at 7 us and `b` at 3 us.
    fn fixture() -> (Vec<CoreCase>, Vec<CoreVerdicts>) {
        let a2 = format!("a{STREAM}2");
        let cores = vec![CoreCase {
            core: None,
            case: Ok(CoreCertificate {
                line: json!({ "id": "core-0" }).to_string(),
                callbacks: vec![Some("a".into()), Some(a2), Some("b".into()), None],
                bounds_us: vec![5, 6, 4, 1],
                feeds: vec![None; 4],
            }),
            premises: Vec::new(),
        }];
        let analysis = vec![CoreVerdicts {
            core: None,
            verdicts: vec![met("a", 7), met("b", 3)],
            backend: Vec::new(),
        }];
        (cores, analysis)
    }

    fn answer(task: u64, a: Value) -> Value {
        json!({ "id": "core-0", "task": task, "answer": a })
    }

    fn of<'c>(checks: &'c [CallbackCheck], name: &str) -> &'c CallbackCheck {
        checks.iter().find(|c| c.callback == name).expect(name)
    }

    #[test]
    fn a_bound_every_claim_shows_at_or_below_is_certified() {
        let (cores, analysis) = fixture();
        let answers: Vec<Value> = (0..4).map(|k| answer(k, json!("bounded"))).collect();
        let checks = verdicts(&cores, &analysis, None, Ok(&answers));
        let a = of(&checks, "a");
        assert_eq!(a.verdict, CallbackVerdict::Certified, "{a:?}");
        assert_eq!(a.certificate_r_us, Some(6), "the largest of its streams");
        // `b`'s certificate bound is above the analysis's: not certified.
        let b = of(&checks, "b");
        assert!(
            matches!(&b.verdict, CallbackVerdict::Analysed { why } if why.contains("4 us")),
            "{b:?}"
        );
    }

    // GitHub #6307: a certified bound names the core's interference premise
    // among what it assumes; an uncertified one has nothing to assume.
    #[test]
    fn a_certified_bound_assumes_its_cores_interference_premise() {
        let (mut cores, analysis) = fixture();
        cores[0].premises = vec!["every execution time on this core is inflated".into()];
        let answers: Vec<Value> = (0..4).map(|k| answer(k, json!("bounded"))).collect();
        let checks = verdicts(&cores, &analysis, None, Ok(&answers));
        let a = of(&checks, "a");
        assert_eq!(a.verdict, CallbackVerdict::Certified);
        assert_eq!(a.assumes, cores[0].premises);
        assert!(of(&checks, "b").assumes.is_empty(), "not certified");
    }

    #[test]
    fn a_refused_or_unanalysable_claim_is_reported_never_certified() {
        let (cores, analysis) = fixture();
        let answers = vec![
            answer(0, json!("bounded")),
            answer(1, json!("not_shown")),
            answer(2, json!({ "unanalysable": "releases" })),
            answer(3, json!("bounded")),
        ];
        let checks = verdicts(&cores, &analysis, None, Ok(&answers));
        assert_eq!(
            of(&checks, "a").verdict,
            CallbackVerdict::Refused {
                case: "core-0".into()
            }
        );
        assert!(
            matches!(&of(&checks, "b").verdict,
                CallbackVerdict::Analysed { why } if why.contains("unanalysable releases")),
            "{checks:?}"
        );
    }

    #[test]
    fn with_no_checker_or_no_case_every_bound_is_analysed_naming_why() {
        let (cores, analysis) = fixture();
        let checks = verdicts(&cores, &analysis, None, Err("no checker"));
        assert!(checks.iter().all(
            |c| matches!(&c.verdict, CallbackVerdict::Analysed { why } if why == "no checker")
        ));
        let none = vec![CoreCase {
            core: None,
            case: Err(NoCase {
                reason: "`x` states no minimum inter-arrival".into(),
            }),
            premises: Vec::new(),
        }];
        let checks = verdicts(&none, &analysis, None, Ok(&[]));
        assert!(checks.iter().all(|c| matches!(&c.verdict,
            CallbackVerdict::Analysed { why } if why.contains("`x` states no minimum"))));
    }

    /// A subscription on core 1 fed by a timer on core 0, stated as one
    /// system and answered by the in-tree port: its bound is certified, and
    /// the verdict names the delivery it rests on; the timer's rests on
    /// nothing.
    #[test]
    fn a_certified_stream_names_the_delivery_it_rests_on() {
        use nros_orchestration_ir::{
            callback_record::Feed,
            rta::{
                CERTIFICATE_PRODUCER, Task, core_certificate, system_certificate,
                test_support::{core, task},
            },
            rta_check::check_lines,
        };
        let a = core(vec![Task {
            tick_released: true,
            ..task("/a/tick", 0, 0, 2_000, 10_000, 10_000)
        }]);
        let a_cert = core_certificate(&a, "core-0", CERTIFICATE_PRODUCER).expect("a case");
        let r = a_cert.bounds_us[0];
        let mut sub = task("/b/sub", 0, 0, 1_000, 10_000, 10_000);
        sub.arrival.as_mut().expect("an arrival").jitter_us = r + 500;
        sub.fed_by = Some(Feed {
            producer: "/a/tick".into(),
            dmin_us: 0,
            dmax_us: 500,
        });
        let b_cert =
            core_certificate(&core(vec![sub]), "core-1", CERTIFICATE_PRODUCER).expect("a case");
        let r_b = b_cert.bounds_us[0];
        let cores = vec![
            CoreCase {
                core: Some(0),
                case: Ok(a_cert),
                premises: Vec::new(),
            },
            CoreCase {
                core: Some(1),
                case: Ok(b_cert),
                premises: Vec::new(),
            },
        ];
        let sys = system_certificate(&cores, "system", CERTIFICATE_PRODUCER).expect("a stream");
        let answers = check_lines(&sys.line);
        let analysis = vec![
            CoreVerdicts {
                core: Some(0),
                verdicts: vec![met("/a/tick", r)],
                backend: Vec::new(),
            },
            CoreVerdicts {
                core: Some(1),
                verdicts: vec![met("/b/sub", r_b)],
                backend: Vec::new(),
            },
        ];
        let checks = verdicts(&cores, &analysis, Some(&sys), Ok(&answers));
        let sub = of(&checks, "/b/sub");
        assert_eq!(sub.verdict, CallbackVerdict::Certified, "{answers:?}");
        assert_eq!(
            sub.assumes,
            vec!["`/b/sub` takes each message of `/a/tick` 0..500 us after `/a/tick` emits it"]
        );
        let tick = of(&checks, "/a/tick");
        assert_eq!(tick.verdict, CallbackVerdict::Certified);
        assert!(tick.assumes.is_empty(), "{tick:?}");
    }

    /// A stand-in checker: `sh -c` running a script that prints `out` and
    /// exits `code`. The script is an argument, not a file, so a test leaves
    /// nothing behind and holds no written descriptor another test's fork
    /// could inherit.
    fn checker(out: &str, code: i32) -> Command {
        let mut c = Command::new("sh");
        c.arg("-c").arg(format!(
            "cat >/dev/null\nprintf '%s\\n' '{out}'\nexit {code}\n"
        ));
        c
    }

    #[test]
    fn the_checker_is_run_and_an_error_line_or_a_failing_exit_stops_the_build() {
        let ok = checker(r#"{"id":"core-0","task":0,"answer":"bounded"}"#, 0);
        let lines = run(ok, "{}\n").expect("answers");
        assert_eq!(lines, vec![answer(0, json!("bounded"))]);

        let err = checker(r#"{"id":"core-0","error":"facts.tasks: missing"}"#, 1);
        let e = run(err, "{}\n").unwrap_err();
        assert!(e.to_string().contains("facts.tasks: missing"), "{e}");

        let fail = checker("", 3);
        assert!(matches!(run(fail, "{}\n"), Err(CheckError::Refused(_))));
    }
}

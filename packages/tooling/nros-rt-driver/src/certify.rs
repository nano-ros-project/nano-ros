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
    collections::BTreeMap,
    io::Write as _,
    path::Path,
    process::{Command, Stdio},
};

use nros_orchestration_ir::rta::{CoreCase, Outcome, STREAM};
use serde::Serialize;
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

/// Join the checker's `answers` (or `None` when no checker ran, with why)
/// with the certificate's `cores` and the analysis's `verdicts`: one entry
/// per callback the analysis bounds, in core then callback order.
#[must_use]
pub fn verdicts(
    cores: &[CoreCase],
    analysis: &[nros_orchestration_ir::rta::CoreVerdicts],
    answers: Result<&[Value], &str>,
) -> Vec<CallbackCheck> {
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
    for (cc, cv) in cores.iter().zip(analysis) {
        for v in &cv.verdicts {
            let Some(analysis_r_us) = bound_of(&v.outcome) else {
                continue;
            };
            let entry = |certificate_r_us, verdict| CallbackCheck {
                callback: v.callback.clone(),
                core: cc.core,
                analysis_r_us,
                certificate_r_us,
                verdict,
            };
            let cert = match &cc.case {
                Err(no) => {
                    out.push(entry(
                        None,
                        CallbackVerdict::Analysed {
                            why: format!("its core has no certificate case: {}", no.reason),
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
                .filter(|(_, (n, _))| n.as_deref().map(callback_of) == Some(v.callback.as_str()))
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
                        let why = match (a.as_str(), a.get("unanalysable").and_then(Value::as_str))
                        {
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
            if verdict == CallbackVerdict::Certified && cert_r.is_some_and(|r| r > analysis_r_us) {
                verdict = CallbackVerdict::Analysed {
                    why: format!(
                        "the certificate proves {} us, above the analysis's {analysis_r_us} us",
                        cert_r.unwrap_or(0)
                    ),
                };
            }
            out.push(entry(cert_r, verdict));
        }
    }
    out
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
            }),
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
        let checks = verdicts(&cores, &analysis, Ok(&answers));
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

    #[test]
    fn a_refused_or_unanalysable_claim_is_reported_never_certified() {
        let (cores, analysis) = fixture();
        let answers = vec![
            answer(0, json!("bounded")),
            answer(1, json!("not_shown")),
            answer(2, json!({ "unanalysable": "releases" })),
            answer(3, json!("bounded")),
        ];
        let checks = verdicts(&cores, &analysis, Ok(&answers));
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
        let checks = verdicts(&cores, &analysis, Err("no checker"));
        assert!(checks.iter().all(
            |c| matches!(&c.verdict, CallbackVerdict::Analysed { why } if why == "no checker")
        ));
        let none = vec![CoreCase {
            core: None,
            case: Err(NoCase {
                reason: "`x` states no minimum inter-arrival".into(),
            }),
        }];
        let checks = verdicts(&none, &analysis, Ok(&[]));
        assert!(checks.iter().all(|c| matches!(&c.verdict,
            CallbackVerdict::Analysed { why } if why.contains("`x` states no minimum"))));
    }

    /// A stand-in checker: `sh` running a script that prints `out` and
    /// exits `code` (a script, not an executable file, so no test holds a
    /// written descriptor another test's fork could inherit).
    fn checker(name: &str, out: &str, code: i32) -> Command {
        let dir = std::env::temp_dir().join(format!("nros-certify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(
            &p,
            format!("cat >/dev/null\nprintf '%s\\n' '{out}'\nexit {code}\n"),
        )
        .unwrap();
        let mut c = Command::new("sh");
        c.arg(p);
        c
    }

    #[test]
    fn the_checker_is_run_and_an_error_line_or_a_failing_exit_stops_the_build() {
        let ok = checker("ok", r#"{"id":"core-0","task":0,"answer":"bounded"}"#, 0);
        let lines = run(ok, "{}\n").expect("answers");
        assert_eq!(lines, vec![answer(0, json!("bounded"))]);

        let err = checker(
            "err",
            r#"{"id":"core-0","error":"facts.tasks: missing"}"#,
            1,
        );
        let e = run(err, "{}\n").unwrap_err();
        assert!(e.to_string().contains("facts.tasks: missing"), "{e}");

        let fail = checker("fail", "", 3);
        assert!(matches!(run(fail, "{}\n"), Err(CheckError::Refused(_))));
    }
}

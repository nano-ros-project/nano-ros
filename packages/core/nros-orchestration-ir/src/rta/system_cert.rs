// RFC-0154 D8a (format 6, rlm #165; format 13, rlm #206).
//! One image's certificate as a system: every core's case, and a stream for
//! each subscription stream an in-image callback feeds.
//!
//! The line is format 13, whose streams are judged jointly: every stream is
//! assumed, and the checker then requires each hop to pass with a positive
//! producer bound and the stream graph to be anchored in stated releases.
//! That proves a subscription fed by a timer on its own level of one core,
//! whose bound reads the subscription's releases. Where the joint check
//! fails, the checker answers the system as format 6 (streams built up
//! from none), so writing 13 never proves less than writing 6.
//!
//! A stream is written only when it can hold: its producer has a claim in
//! some case of the system, and the two tasks state one period. Otherwise it
//! is left out with the reason, and the consumer stays `"unproved"`, as in
//! the core's own case: the checker would refuse it anyway, and a stream
//! nobody could prove says nothing.

use serde_json::Value;

use super::{CoreCase, CoreCertificate};
use crate::rta_check::{End, JOINT_SYSTEM_FORMAT, Producer, Stream, SystemOut};

/// An image's certificate as one system line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemCertificate {
    /// The system line (format 13).
    pub line: String,
    /// For each case of the system, the place of its core in the
    /// [`CoreCase`] list it was built from.
    pub cases: Vec<usize>,
    /// The streams written, in the line's order.
    pub streams: Vec<Stream>,
    /// Each stream left out, and why.
    pub left_out: Vec<String>,
}

/// The period a case line states for task `t`.
fn period(case: &Value, t: usize) -> Option<u64> {
    case["facts"]["tasks"][t]["period"].as_u64()
}

/// The system of `cores`' cases with its streams; `None` when no stream
/// can be written, so the per-core cases say all there is.
#[must_use]
pub fn system_certificate(
    cores: &[CoreCase],
    id: &str,
    producer: Producer<'_>,
) -> Option<SystemCertificate> {
    let (cases, certs): (Vec<usize>, Vec<&CoreCertificate>) = cores
        .iter()
        .enumerate()
        .filter_map(|(k, c)| c.case.as_ref().ok().map(|cert| (k, cert)))
        .unzip();
    let values: Vec<Value> = certs
        .iter()
        .map(|c| serde_json::from_str(&c.line).expect("a case line is JSON"))
        .collect();
    let mut streams = Vec::new();
    let mut left_out = Vec::new();
    for (ci, cert) in certs.iter().enumerate() {
        for (t, feed) in cert.feeds.iter().enumerate() {
            let Some(feed) = feed else { continue };
            let consumer = cert.callbacks[t].as_deref().unwrap_or("?");
            let found = certs.iter().enumerate().find_map(|(pj, p)| {
                p.callbacks
                    .iter()
                    .position(|n| n.as_deref() == Some(feed.producer.as_str()))
                    .map(|q| (pj, q))
            });
            let Some((pj, q)) = found else {
                left_out.push(format!(
                    "`{consumer}`: its producer `{}` has no case in this certificate",
                    feed.producer
                ));
                continue;
            };
            let (pc, pp) = (period(&values[ci], t), period(&values[pj], q));
            if pc.is_none() || pc != pp {
                left_out.push(format!(
                    "`{consumer}`: its period differs from its producer `{}`'s",
                    feed.producer
                ));
                continue;
            }
            streams.push(Stream {
                consumer: End { case: ci, task: t },
                producer: End { case: pj, task: q },
                best: 0,
                dmin: feed.dmin_us,
                dmax: feed.dmax_us,
            });
        }
    }
    if streams.is_empty() {
        return None;
    }
    let line = SystemOut {
        format: JOINT_SYSTEM_FORMAT,
        id: id.to_string(),
        cases: values,
        streams: streams.clone(),
    }
    .to_line(producer);
    Some(SystemCertificate {
        line,
        cases,
        streams,
        left_out,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        super::{
            CoreCase, Task, core_certificate,
            test_support::{core, task},
        },
        system_certificate,
    };
    use crate::{
        callback_record::Feed,
        rta_check::{Producer, check_lines},
    };

    const P: Producer<'static> = Producer {
        name: "nano-ros system test",
        version: "0",
    };

    /// `/a/tick`, a 10 ms timer alone on core 0, publishes what
    /// `/b/sub` on core 1 takes, delivered within `dmax`; the subscription
    /// states the jitter `jitter`.
    fn pair(dmax: u64, jitter: u64) -> (Vec<CoreCase>, u64) {
        let producer = Task {
            tick_released: true,
            ..task("/a/tick", 0, 0, 2_000, 10_000, 10_000)
        };
        let a = core(vec![producer]);
        let a_cert = core_certificate(&a, "core-0", P).expect("a case");
        let r = a_cert.bounds_us[0];
        let mut sub = task("/b/sub", 0, 0, 1_000, 10_000, 10_000);
        sub.arrival.as_mut().expect("an arrival").jitter_us = jitter;
        sub.fed_by = Some(Feed {
            producer: "/a/tick".into(),
            dmin_us: 0,
            dmax_us: dmax,
        });
        let b = core(vec![sub]);
        let cores = vec![
            CoreCase {
                core: Some(0),
                case: Ok(a_cert),
                premises: Vec::new(),
            },
            CoreCase {
                core: Some(1),
                case: core_certificate(&b, "core-1", P),
                premises: Vec::new(),
            },
        ];
        (cores, r)
    }

    fn answer_of(out: &[serde_json::Value], id: &str) -> serde_json::Value {
        out.iter()
            .find(|v| v["id"] == id && v.get("task").is_some())
            .map(|v| v["answer"].clone())
            .expect(id)
    }

    /// The subscription's jitter covers its producer's bound plus the
    /// delivery: the stream holds, the subscription's bound is proved, and
    /// the delivery is printed as assumed.
    #[test]
    fn a_stream_fed_by_an_in_image_timer_is_proved() {
        let (_, r) = pair(500, 0);
        // The jitter the fixed point charges: the producer's own (0), its
        // response, and the delivery.
        let (cores, _) = pair(500, r + 500);
        let sys = system_certificate(&cores, "img", P).expect("a stream");
        assert_eq!(sys.streams.len(), 1, "{:?}", sys.left_out);
        let out = check_lines(&sys.line);
        assert_eq!(answer_of(&out, "core-0"), json!("bounded"));
        assert_eq!(answer_of(&out, "core-1"), json!("bounded"), "{out:?}");
        assert!(
            out.iter()
                .any(|v| v["id"] == "img" && v["assumed"] == json!({"dmin": 0, "dmax": 500})),
            "{out:?}"
        );
    }

    /// One microsecond of jitter short: the stream does not hold, and the
    /// subscription's releases stay unproved. This is also what catches an
    /// encoder that drops the delivery's spread (writes `dmax` as `dmin`):
    /// with no spread the short jitter would be enough.
    #[test]
    fn a_stream_one_microsecond_of_jitter_short_is_refused() {
        let (_, r) = pair(500, 0);
        let (cores, _) = pair(500, r + 500 - 1);
        let sys = system_certificate(&cores, "img", P).expect("a stream");
        let out = check_lines(&sys.line);
        assert_eq!(
            answer_of(&out, "core-1"),
            json!({"unanalysable": "releases"}),
            "{out:?}"
        );
        assert!(out.iter().all(|v| v.get("assumed").is_none()), "{out:?}");
    }

    /// A timer and the subscription it feeds on one level of one core: the
    /// timer's bound reads the subscription's releases, so format 6 (which
    /// builds streams from none) never lets the stream hold. The joint check
    /// of format 13 does, the hop's numbers being consistent; the same line
    /// as format 6 refuses it.
    #[test]
    fn a_timer_and_its_subscription_on_one_level_are_proved_jointly() {
        let producer = Task {
            tick_released: true,
            ..task("/a/tick", 0, 0, 2_000, 10_000, 10_000)
        };
        let mut sub = task("/a/sub", 0, 0, 1_000, 10_000, 10_000);
        sub.arrival.as_mut().expect("an arrival").jitter_us = 6_000;
        sub.fed_by = Some(Feed {
            producer: "/a/tick".into(),
            dmin_us: 0,
            dmax_us: 500,
        });
        let cores = vec![CoreCase {
            core: Some(0),
            case: core_certificate(&core(vec![producer, sub]), "core-0", P),
            premises: Vec::new(),
        }];
        let sys = system_certificate(&cores, "img", P).expect("a stream");
        assert_eq!(sys.streams.len(), 1, "{:?}", sys.left_out);
        let out = check_lines(&sys.line);
        assert!(
            out.iter()
                .any(|v| v["id"] == "img" && v["joint"] == "holds"),
            "{out:?}"
        );
        let answers: Vec<_> = out.iter().filter(|v| v.get("task").is_some()).collect();
        assert_eq!(answers.len(), 2, "{out:?}");
        assert!(answers.iter().all(|v| v["answer"] == "bounded"), "{out:?}");
        // The same system as format 6: the subscription stays unproved.
        let mut six: serde_json::Value = serde_json::from_str(&sys.line).unwrap();
        six["format"] = json!(6);
        let out6 = check_lines(&six.to_string());
        assert!(
            out6.iter()
                .any(|v| v["answer"] == json!({"unanalysable": "releases"})),
            "{out6:?}"
        );
    }

    /// A producer at another period is not written as a stream.
    #[test]
    fn a_stream_whose_periods_differ_is_left_out() {
        let (mut cores, _) = pair(500, 0);
        let mut sub = task("/b/sub", 0, 0, 1_000, 20_000, 20_000);
        sub.fed_by = Some(Feed {
            producer: "/a/tick".into(),
            dmin_us: 0,
            dmax_us: 500,
        });
        cores[1].case = core_certificate(&core(vec![sub]), "core-1", P);
        assert!(system_certificate(&cores, "img", P).is_none());
    }
}

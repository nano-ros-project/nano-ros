//! Issue 1233 — the runtime take buffer for a CARGO LEAF, over its CLOSURE.
//!
//! # What was missing
//!
//! `NROS_EXECUTOR_SUBSCRIPTION_BUFFER_BYTES` sizes `RX_BUF`, which is a const generic on
//! every entity and is also `DEFAULT_TX_BUF`. It is derived in
//! `cmake/NanoRosMessageBounds.cmake` and travelled the RESOLVER road only, so
//! a cargo leaf took the 1024-byte crate default for a number its own
//! `generated/` tree can answer — and, because `nros-node`'s arena model reads
//! the same knob, so did its arena.
//!
//! # Why it is not part of the payload-class join
//!
//! [`crate::leaf_payload_classes`] derives over what the leaf SUBSCRIBES to.
//! This one may not: the CMake derivation states the rule at the site
//! (BASIS closure, always. Narrowing this one is the under-derivation.) and
//! the reason is structural — one global size serves every entity, the C/C++
//! path is type-erased, and `DEFAULT_TX_BUF` aliases it, so a type this image
//! only PUBLISHES still has to fit. Deriving it from the subscribed set would
//! produce a buffer that is smaller than the image's largest message and fails
//! as `BufferTooSmall` at runtime rather than at build time.
//!
//! The leaf's closure is its `generated/` tree: `nros sync` writes one package
//! per message dependency, each carrying the bound inventory codegen emitted.
//!
//! # Refusing
//!
//! A missing or empty table keeps the crate default, which is the same
//! direction the CMake lane refuses in: the default is a SIZE that may be too
//! small, but it is the size the leaf already had, and inventing a smaller one
//! from a partial table is how a working image starts dropping messages.
//!
//! # An open type in the closure
//!
//! A type with no derived bound (`unbounded`, or `unresolved`) does NOT refuse
//! the buffer (GitHub #8010). No finite buffer holds an unbounded type, so the
//! refusal never protected one; what it did was drop every image that links
//! one -- `std_msgs` brings thirteen array types (`UInt8MultiArray` and its siblings) along with `Header` --
//! to the crate default, below the image's own bounded subscriptions. The
//! buffer is the largest BOUNDED type floored at the crate default
//! ([`CRATE_DEFAULT_BYTES`]), so it is never smaller than the refusal gave,
//! and the open types are reported ([`TakeBuffer::open_report`]): a warning
//! for one the image subscribes to, which can still be too large for the
//! buffer at run time, and a note for one it only links.

use std::path::Path;

use rosidl_codegen::bounds::BoundState;

/// `nros-node`'s builtin `NROS_EXECUTOR_SUBSCRIPTION_BUFFER_BYTES`: what an
/// image runs with when nothing derives or states the buffer. The floor of a
/// derivation over a closure with open types, so that derivation is never
/// smaller than the refusal it replaced. A unit test pins it to the build
/// script's literal.
pub const CRATE_DEFAULT_BYTES: usize = 1024;

/// The take buffer for one leaf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeBuffer {
    /// The size, in bytes: the largest `rx` bound in the closure, floored at
    /// [`CRATE_DEFAULT_BYTES`] when `open` is not empty.
    Derived {
        bytes: usize,
        /// The closure's types with no derived bound, as `name (tag)`.
        open: Vec<OpenType>,
    },
    /// Not sized here. The reason is reported once, at sync.
    Refused { reason: String },
}

/// A closure type with no derived bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenType {
    /// `pkg/msg/Type`.
    pub name: String,
    /// `BoundState::tag()`: `unbounded` or `unresolved`.
    pub tag: &'static str,
}

/// What to say about a derivation's open types.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OpenReport {
    /// Open types the image subscribes to: a sample larger than the buffer
    /// is dropped at run time. Worth a warning naming the knob.
    pub subscribed: Vec<String>,
    /// Open types the image only links. A note.
    pub linked: Vec<String>,
    /// The subscribed set was not known, so every open type is in `linked`
    /// and nothing could be ruled out.
    pub subscribed_unknown: bool,
}

impl TakeBuffer {
    pub fn tag(&self) -> &'static str {
        match self {
            TakeBuffer::Derived { .. } => "derived",
            TakeBuffer::Refused { .. } => "refused",
        }
    }

    /// The derived size, if any.
    pub fn bytes(&self) -> Option<usize> {
        match self {
            TakeBuffer::Derived { bytes, .. } => Some(*bytes),
            TakeBuffer::Refused { .. } => None,
        }
    }

    /// Split the open types by whether the image subscribes to them.
    /// `subscribed` is the image's received type names (`pkg/msg/Type`), or
    /// `None` when the road could not resolve them.
    pub fn open_report(&self, subscribed: Option<&[String]>) -> OpenReport {
        let TakeBuffer::Derived { open, .. } = self else {
            return OpenReport::default();
        };
        let mut r = OpenReport {
            subscribed_unknown: subscribed.is_none() && !open.is_empty(),
            ..OpenReport::default()
        };
        for t in open {
            let shown = format!("{} ({})", t.name, t.tag);
            if subscribed.is_some_and(|s| s.iter().any(|n| n == &t.name)) {
                r.subscribed.push(shown);
            } else {
                r.linked.push(shown);
            }
        }
        r
    }
}

impl OpenReport {
    /// The warning for open types the image subscribes to, if there are any.
    pub fn warning(&self, bytes: usize) -> Option<String> {
        (!self.subscribed.is_empty()).then(|| {
            format!(
                "the take buffer is {bytes} B, sized over the bounded types; {} type(s) this \
                 image SUBSCRIBES to carry no derived bound, so a sample past {bytes} B is \
                 dropped at run time: {}. Bound the member in its `.msg` (`string<=64`) or cap \
                 it `inline` in the package's `nros-codegen.toml`, or state \
                 `executor.subscription_buffer_bytes`.",
                self.subscribed.len(),
                self.subscribed.join(", ")
            )
        })
    }

    /// The quiet note for open types the image only links, if there are any.
    pub fn note(&self) -> Option<String> {
        (!self.linked.is_empty()).then(|| {
            format!(
                "{} linked type(s) carry no derived bound and are left out of the take \
                 buffer{}: {}",
                self.linked.len(),
                if self.subscribed_unknown {
                    " (the image's subscribed types were not known here)"
                } else {
                    "; the image does not subscribe to them"
                },
                self.linked.join(", ")
            )
        })
    }
}

/// Report a derivation's open types once: a warning for the ones `subscribed`
/// names, a build note for the rest. `who` prefixes both.
///
/// One build derives an image's take buffer on more than one road (the entry's
/// environment and the image's pool knobs) and, for a cross image, again for
/// its host census, so the same finding reaches here several times. Each
/// distinct finding is said once per process.
pub fn report_open(take: &TakeBuffer, subscribed: Option<&[String]>, who: &str) {
    let Some(bytes) = take.bytes() else {
        return;
    };
    let r = take.open_report(subscribed);
    if let Some(w) = r.warning(bytes)
        && first_time(&w)
    {
        eprintln!("warning: {who}: {w}");
    }
    if let Some(n) = r.note()
        && first_time(&n)
    {
        crate::build_notes::detail(format!("{who}: {n}"));
    }
}

/// Whether `finding` has not been reported yet in this process.
fn first_time(finding: &str) -> bool {
    static SAID: std::sync::Mutex<std::collections::BTreeSet<String>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    SAID.lock()
        .map(|mut said| said.insert(finding.to_string()))
        .unwrap_or(true)
}

/// The closure derivation for a leaf on disk.
pub fn take_buffer_for_leaf(leaf: &Path) -> TakeBuffer {
    derive(|| crate::leaf_payload_classes::leaf_bound_inventory(leaf))
}

/// The take buffer over tables the caller found: a workspace image's own
/// message closure (issue 2298,
/// [`crate::leaf_payload_classes::image_closure_bound_tables`]).
pub fn take_buffer_over(tables: &[std::path::PathBuf]) -> TakeBuffer {
    derive(|| crate::leaf_payload_classes::bound_inventory_from_tables(tables))
}

/// The derivation proper, with its input supplied — so a test can state a bound
/// table without a directory.
pub fn derive(bounds: impl FnOnce() -> Result<Vec<(String, BoundState)>, String>) -> TakeBuffer {
    let table = match bounds() {
        Ok(t) => t,
        Err(reason) => return TakeBuffer::Refused { reason },
    };

    // NO TABLE IS NOT AN ANSWER. `large_count = 0` is a legitimate answer for
    // the payload classes because "this leaf receives nothing" is a fact about
    // the leaf; "this leaf links no priced type" is a fact about what sync
    // could READ, and a leaf with no message dependency still publishes and
    // receives the built-in types through the raw entity API at `RX_BUF`.
    if table.is_empty() {
        return TakeBuffer::Refused {
            reason: "this leaf has no priced types in `generated/`, so there is no closure to \
                     size the take buffer over"
                .to_string(),
        };
    }

    let mut max_rx = 0usize;
    let mut open: Vec<OpenType> = Vec::new();
    for (type_name, bound) in &table {
        match bound {
            BoundState::Bounded { rx, .. } => max_rx = max_rx.max(*rx),
            // GitHub #8010 -- an open type is left out and reported, and the
            // maximum is floored at the crate default below. The CMake lane
            // (`NanoRosMessageBounds.cmake`) states the same rule.
            _ => open.push(OpenType {
                name: type_name.clone(),
                tag: bound.tag(),
            }),
        }
    }
    let bytes = if open.is_empty() {
        max_rx
    } else {
        max_rx.max(CRATE_DEFAULT_BYTES)
    };
    TakeBuffer::Derived { bytes, open }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounded(rx: usize) -> BoundState {
        BoundState::Bounded { rx, tx: rx }
    }

    #[test]
    fn largest_rx_in_the_closure_wins_not_the_subscribed_one() {
        // The 8192 type is the one a leaf might only PUBLISH. A subscribed
        // basis would answer 512 and under-size `DEFAULT_TX_BUF`.
        let t = derive(|| {
            Ok(vec![
                ("a/msg/Small".into(), bounded(512)),
                ("a/msg/Big".into(), bounded(8192)),
            ])
        });
        assert_eq!(
            t,
            TakeBuffer::Derived {
                bytes: 8192,
                open: vec![]
            }
        );
    }

    fn open(reason: &str) -> BoundState {
        BoundState::Unbounded {
            reason: reason.into(),
        }
    }

    /// GitHub #8010 -- the closure std_msgs brings: a bounded 3616 B list the
    /// image subscribes to, beside unbounded types it only links. The buffer
    /// is the list's bound, and only the linked types are noted.
    #[test]
    fn an_unbounded_linked_type_leaves_the_bounded_maximum_standing() {
        let t = derive(|| {
            Ok(vec![
                ("sgss/msg/TrackList".into(), bounded(3616)),
                ("std_msgs/msg/Header".into(), open("frame_id")),
                ("std_msgs/msg/UInt8MultiArray".into(), open("data")),
            ])
        });
        assert_eq!(t.bytes(), Some(3616));
        let subscribed = vec!["sgss/msg/TrackList".to_string()];
        let r = t.open_report(Some(&subscribed));
        assert!(r.subscribed.is_empty(), "{r:?}");
        assert_eq!(r.linked.len(), 2);
        assert!(r.warning(3616).is_none());
        let note = r.note().expect("the linked types are noted");
        assert!(note.contains("std_msgs/msg/Header (unbounded)"), "{note}");
    }

    /// Small bounded types with an open one: floored at the crate default, so
    /// the derivation is never smaller than the refusal it replaced.
    #[test]
    fn with_an_open_type_the_buffer_is_never_below_the_crate_default() {
        let t = derive(|| {
            Ok(vec![
                ("a/msg/Small".into(), bounded(512)),
                ("a/msg/Open".into(), open("data")),
            ])
        });
        assert_eq!(t.bytes(), Some(CRATE_DEFAULT_BYTES));
        // With no open type the bounded maximum stands, below the default.
        let t = derive(|| Ok(vec![("a/msg/Small".into(), bounded(512))]));
        assert_eq!(t.bytes(), Some(512));
    }

    /// An open type the image SUBSCRIBES to is a warning naming it and the
    /// knob; an unknown subscribed set says so in the note.
    #[test]
    fn a_finding_is_said_once_per_process() {
        let finding = "take-buffer finding seen by a_finding_is_said_once_per_process";
        assert!(first_time(finding));
        assert!(!first_time(finding));
        assert!(first_time("a different take-buffer finding"));
    }

    #[test]
    fn a_subscribed_open_type_is_a_warning_and_a_linked_one_a_note() {
        let t = derive(|| {
            Ok(vec![
                ("a/msg/Big".into(), bounded(2048)),
                ("a/msg/Open".into(), open("data")),
                ("a/msg/Other".into(), open("data")),
            ])
        });
        let subscribed = vec!["a/msg/Open".to_string()];
        let r = t.open_report(Some(&subscribed));
        let w = r.warning(2048).expect("a subscribed open type warns");
        assert!(w.contains("a/msg/Open (unbounded)"), "{w}");
        assert!(w.contains("executor.subscription_buffer_bytes"), "{w}");
        assert!(!w.contains("a/msg/Other"), "{w}");
        assert_eq!(r.linked, vec!["a/msg/Other (unbounded)".to_string()]);
        let r = t.open_report(None);
        assert!(r.warning(2048).is_none());
        assert!(r.note().unwrap().contains("were not known"));
    }

    /// The floor is the crate's builtin, read from the build script that
    /// states it, so the two cannot drift.
    #[test]
    fn the_floor_is_nros_node_s_builtin() {
        let script = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../core/nros-node/build.rs"),
        )
        .expect("nros-node's build script");
        let i = script
            .find("\"NROS_EXECUTOR_SUBSCRIPTION_BUFFER_BYTES\",")
            .expect("the knob's rung");
        let rung = &script[i..i + 200];
        assert!(
            rung.contains(&format!("{CRATE_DEFAULT_BYTES},")),
            "nros-node's builtin moved; update CRATE_DEFAULT_BYTES: {rung}"
        );
    }

    #[test]
    fn an_empty_table_refuses_rather_than_answering_zero() {
        let t = derive(|| Ok(Vec::new()));
        assert_eq!(t.tag(), "refused");
    }

    #[test]
    fn a_read_error_is_the_refusal_reason() {
        let t = derive(|| Err("reading x: boom".into()));
        let TakeBuffer::Refused { reason } = t else {
            panic!("a table that did not read must refuse");
        };
        assert_eq!(reason, "reading x: boom");
    }
}

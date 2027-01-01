//! Which topics this image receives or sends as E2E companion frames, and the
//! Data ID each carries.
//!
//! A stock ROS 2 publisher carries no nano-ros E2E header; a library preloaded
//! into it publishes each message again as a companion frame on
//! `/si/e2e<topic>` (see [`nros_rmw::companion`]). A subscription on a topic
//! named here subscribes to that companion topic instead, and its backend
//! unwraps and verifies each frame and delivers the original message on the
//! original topic: the application's code does not change.
//!
//! A publisher on a topic named here sends every sample twice: on the topic
//! as itself, for every stock subscriber, and as a companion frame on the
//! companion topic, for a receiver that checks frames.
//!
//! The table is set once, before the first subscription or publisher is
//! created, and is read by every executor in the process. Companion frames
//! need the `safety-e2e` feature ([`ENABLED`]); without it, a subscription or
//! publisher on a topic the table names is refused, never opened on the
//! original topic alone.
// GitHub #7325. Fed from the per-topic E2E declaration once its home is
// settled; until then an image sets it in code.

use core::sync::atomic::{AtomicPtr, Ordering};

// GitHub #7719 -- the image-wide sink every companion frame that is not valid
// is reported to, so an application reaches it beside the table.
#[cfg(feature = "safety-e2e")]
pub use nros_rmw::companion::{
    CompanionFault, FaultHook, FaultHookClaimed, FrameFault, Judged, Verdict, set_fault_hook,
};

/// One topic received as companion frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompanionTopic {
    /// The original topic, fully resolved (`/planning/scenario_planning/trajectory`).
    pub topic: &'static str,
    /// The Data ID its frames carry.
    pub data_id: u16,
    /// What a plain subscription on this topic gets ([`PlainSubscription`]).
    pub plain: PlainSubscription,
}

impl CompanionTopic {
    /// A row whose plain subscriptions are warned about, the default.
    #[must_use]
    pub const fn new(topic: &'static str, data_id: u16) -> Self {
        Self {
            topic,
            data_id,
            plain: PlainSubscription::Warn,
        }
    }

    /// This row, with plain subscriptions on it handled as `plain` says.
    #[must_use]
    pub const fn with_plain(self, plain: PlainSubscription) -> Self {
        Self { plain, ..self }
    }
}

/// What a PLAIN subscription on a companion topic gets: one registered without
/// the safety form, so its callback is handed verified payloads and never told
/// that a frame was refused.
///
/// The build decides it per topic, from the image's lint level for
/// `e2e-plain-subscription` (NROS-0067): a safety image denies it, others warn,
/// the image's `[lints]` table may change either, and a subscriber that states
/// `e2e: required` admits it only once the image's fault sink is installed. A subscription with the safety
/// form is never affected.
// GitHub #7556 follow-up (manager ruling 2026-12-23).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum PlainSubscription {
    /// Created, and a warning naming the topic is logged once.
    #[default]
    Warn = 0,
    /// Refused: creating it fails with
    /// [`NodeError::PlainCompanionSubscription`](crate::executor::NodeError::PlainCompanionSubscription).
    Deny = 1,
    /// Created, with nothing logged.
    Allow = 2,
    /// Created only if the image's fault sink is installed when the
    /// subscription is registered
    /// ([`set_fault_hook`], or
    /// `rclc_e2e_companion_set_fault_callback` in C), so every sample withheld
    /// from it, and every frame refused, is reported there; refused
    /// otherwise. What a topic a subscriber requires (`e2e: required`) gets.
    DenyWithoutSink = 3,
}

impl PlainSubscription {
    /// The level a C table row states (`0` warn, `1` deny, `2` allow); any
    /// other value denies, the strict reading of a value nothing wrote.
    #[must_use]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Warn,
            2 => Self::Allow,
            3 => Self::DenyWithoutSink,
            _ => Self::Deny,
        }
    }
}

/// What the table says about one topic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompanionRow {
    /// The Data ID its frames carry.
    pub data_id: u16,
    /// What a plain subscription on it gets.
    pub plain: PlainSubscription,
}

/// The topics an image receives as companion frames.
#[derive(Debug)]
pub struct CompanionTable {
    /// One row per topic.
    pub topics: &'static [CompanionTopic],
}

/// Whether this build can receive companion frames (`safety-e2e`). Code
/// generated from a contract that protects a topic asserts it at compile time.
pub const ENABLED: bool = cfg!(feature = "safety-e2e");

static TABLE: AtomicPtr<CompanionTable> = AtomicPtr::new(core::ptr::null_mut());

/// Set the companion table. Subscriptions created before this call are not
/// affected, so call it before creating any.
pub fn set_companion_table(table: &'static CompanionTable) {
    TABLE.store(
        table as *const CompanionTable as *mut CompanionTable,
        Ordering::Release,
    );
}

/// A companion table held elsewhere, asked by topic: what a C or C++ image
/// registers, over its own static array, so no row is copied.
pub type CompanionLookup = fn(&str) -> Option<CompanionRow>;

static LOOKUP: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());

/// Set a companion lookup, asked after the table
/// ([`set_companion_table`]) for a topic the table does not name. The same
/// rule applies: set it before creating any subscription.
pub fn set_companion_lookup(lookup: Option<CompanionLookup>) {
    LOOKUP.store(
        lookup.map_or(core::ptr::null_mut(), |f| f as *mut ()),
        Ordering::Release,
    );
}

/// The Data ID `topic` (fully resolved) is received with as companion frames,
/// `None` when it is received as itself.
pub fn companion_data_id(topic: &str) -> Option<u16> {
    companion_row(topic).map(|row| row.data_id)
}

/// The table's row for `topic` (fully resolved), `None` when it is received
/// as itself.
pub fn companion_row(topic: &str) -> Option<CompanionRow> {
    let p = TABLE.load(Ordering::Acquire);
    if !p.is_null() {
        // SAFETY: only `set_companion_table` stores here, and only a `'static`
        // reference.
        let table = unsafe { &*p };
        if let Some(row) = table.topics.iter().find(|row| row.topic == topic) {
            return Some(CompanionRow {
                data_id: row.data_id,
                plain: row.plain,
            });
        }
    }
    let f = LOOKUP.load(Ordering::Acquire);
    if f.is_null() {
        return None;
    }
    // SAFETY: only `set_companion_lookup` stores here, and only a
    // `CompanionLookup` cast to a pointer; a fn pointer round-trips through
    // `*mut ()` on every target this crate builds for.
    let lookup: CompanionLookup = unsafe { core::mem::transmute::<*mut (), CompanionLookup>(f) };
    lookup(topic)
}

/// `name` resolved against namespace `ns` (an absolute name is kept), the key
/// the table is read by. A name past 256 bytes is cut, and so matches no row.
// Read by `open_subscription`, which only exists where an executor has a
// session (a backend, or the test mock).
#[allow(dead_code)]
pub(crate) fn resolved_topic(ns: &str, name: &str) -> heapless::String<256> {
    let mut resolved = heapless::String::<256>::new();
    let _ = if name.starts_with('/') {
        resolved.push_str(name)
    } else {
        core::fmt::write(
            &mut resolved,
            format_args!("{}/{}", ns.trim_end_matches('/'), name),
        )
        .map_err(|_| ())
    };
    resolved
}

/// Refuse a polling subscription on a topic the table names: its handle's
/// buffer is sized for the message, not for a companion frame. Use a
/// callback subscription (the executor's) for a companion topic.
#[allow(dead_code)] // as `resolved_topic`
pub(crate) fn refuse_polling(ns: &str, name: &str) -> Result<(), crate::executor::NodeError> {
    match companion_data_id(&resolved_topic(ns, name)) {
        Some(_) => Err(crate::executor::NodeError::Transport(
            nros_rmw::TransportError::Unsupported,
        )),
        None => Ok(()),
    }
}

/// The Data ID a publisher on `ns`/`name` sends companion frames with: the
/// table's row for its resolved topic, `Ok(None)` when the table does not name
/// it, and `Err(())` when it does and this build has no `safety-e2e` (the
/// frames cannot be sent, and publishing the topic alone would leave every
/// protected receiver without one).
///
/// Out of line on purpose: it holds the resolved topic's 256 B buffer and
/// calls nothing that reaches a backend, so that buffer stays out of the
/// executor's call cycles and out of [`create_publisher`]'s frame.
// GitHub #7382, #8214.
#[allow(dead_code)] // as `resolved_topic`
#[inline(never)]
fn publisher_data_id(ns: &str, name: &str) -> Result<Option<u16>, ()> {
    match companion_data_id(&resolved_topic(ns, name)) {
        None => Ok(None),
        #[cfg(feature = "safety-e2e")]
        Some(data_id) => Ok(Some(data_id)),
        #[cfg(not(feature = "safety-e2e"))]
        Some(_) => Err(()),
    }
}

/// Why [`create_publisher`] opened no publisher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublisherOpenError<E> {
    /// The companion table names the topic and this build cannot send
    /// companion frames (no `safety-e2e`): refused rather than opened on the
    /// topic alone, which would leave every protected receiver without one.
    CompanionUnsupported,
    /// The backend refused the publisher.
    Backend(E),
}

impl PublisherOpenError<nros_rmw::TransportError> {
    /// The transport error a caller reports: `Unsupported` for a companion
    /// topic this build cannot serve, else the backend's.
    #[must_use]
    pub fn transport(self) -> nros_rmw::TransportError {
        match self {
            Self::CompanionUnsupported => nros_rmw::TransportError::Unsupported,
            Self::Backend(e) => e,
        }
    }
}

/// Create the backend publisher for `topic` on `session`: THE one place a
/// publisher of any language surface (the Rust executor, C and C++) is opened,
/// so a topic the companion table names also goes out as E2E companion frames
/// whichever surface created it.
///
/// # Errors
///
/// [`PublisherOpenError::CompanionUnsupported`] for a companion topic without
/// `safety-e2e`; [`PublisherOpenError::Backend`] for the backend's refusal.
// GitHub #8214 -- the C and C++ publishers called the session directly and
// never asked the table, so their `e2e: required` subscribers starved.
//
// Over the image's one concrete session, not generic over `Session`: a
// generic function is instantiated again in every crate that calls it, and
// nros-node, nros-c and nros-cpp each calling it put two copies of its
// 832 B frame in the C talker's largest call cycle, which the FreeRTOS
// stack-floor walk counts function by function.
#[cfg(any(has_rmw, test))]
pub fn create_publisher(
    session: &mut crate::session::ConcreteSession,
    topic: &nros_rmw::TopicInfo<'_>,
    qos: nros_rmw::QoSProfile,
) -> Result<
    crate::session::RmwPublisher,
    PublisherOpenError<<crate::session::ConcreteSession as nros_rmw::Session>::Error>,
> {
    use nros_rmw::Session as _;
    let opened = match publisher_data_id(topic.namespace, topic.name) {
        Err(()) => return Err(PublisherOpenError::CompanionUnsupported),
        Ok(None) => session.create_publisher(topic, qos),
        // The topic also goes out as companion frames: the backend sends
        // every sample as itself and, as a frame, on its companion topic.
        #[cfg(feature = "safety-e2e")]
        Ok(Some(data_id)) => {
            session.create_publisher(&topic.clone().with_companion_data_id(data_id), qos)
        }
        #[cfg(not(feature = "safety-e2e"))]
        Ok(Some(_)) => return Err(PublisherOpenError::CompanionUnsupported),
    };
    opened.map_err(PublisherOpenError::Backend)
}

/// The companion message type every companion topic carries.
pub const COMPANION_TYPE_NAME: &str = nros_rmw::companion_layout::TYPE_NAME;

/// The type hash a companion subscription is created with: Humble's
/// placeholder. The ROS edition is the backend's build choice, so a backend
/// that keys on the hash states its edition's own
/// ([`nros_rmw::type_hash::edition_hash`]).
pub const COMPANION_TYPE_HASH: &str = nros_rmw::type_hash::PLACEHOLDER;

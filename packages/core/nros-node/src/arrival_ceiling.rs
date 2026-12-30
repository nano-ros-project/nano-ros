//! The arrival ceiling of the built-in parameter and lifecycle services, as
//! the image states it (`[builtin_services]` in its `system.toml`, or the
//! contract's arrival curve with the platform file's `arrival_ceiling`): a
//! generated entry installs one row per (node, built-in service) whose
//! requests are held to a limit, before any service is created
//! ([`set_arrival_ceiling_rows`]).
//!
//! The executor checks each request it takes from such a service against a
//! token bucket of the row's period and burst, in integer microseconds on its
//! own monotonic clock:
//!
//! - [`CeilingMode::Monitor`]: the request is served either way. One over the
//!   ceiling is counted (`Executor::arrival_ceiling_over_count` reads the
//!   count) and logged once per run of such requests.
//! - [`CeilingMode::Drop`]: a request over the ceiling is taken and refused,
//!   and its handler does not run. `set_parameters` and
//!   `set_parameters_atomically` answer it with `successful = false` and a
//!   reason; every other built-in service sends no reply and releases the
//!   request's reply slot (`ServiceTrait::discard_request`), so the client sees
//!   a timeout rather than an answer that would read as real data.
//!
//! A backend that cannot release a taken request without answering it
//! (`ServiceTrait::discards_requests` false) cannot drop one, so a `drop` row
//! on such a backend refuses the service's creation, naming the service and
//! the backend.
//!
//! No row installed, no check: the request path then reads one null pointer.
// GitHub #8125. The rows are `nros_orchestration_ir::arrival_ceiling`'s, the
// same rows the analysis reads to count the request streams' releases as
// proved (drop) or monitored (monitor).

use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

/// How a row holds its service's requests to the ceiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CeilingMode {
    /// Serve every request; count and log one over the ceiling.
    Monitor = 0,
    /// Refuse a request over the ceiling without running its handler.
    Drop = 1,
}

/// A row's [`ArrivalCeilingRow::source`] when the limit is the contract's own
/// `arrival_curve`: a refused request's log then says to raise that, not a
/// `system.toml` table.
// The generator writes the same text (`nros_orchestration_ir::arrival_ceiling::
// SOURCE_CONTRACT`); the C/C++ entry passes it as a string.
pub const SOURCE_CONTRACT: &str = "the contract";

/// One built-in service whose requests are held to a ceiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArrivalCeilingRow {
    /// The node, fully qualified (`/ns/node`).
    pub node_fqn: &'static str,
    /// The built-in service's name under the node (`set_parameters`).
    pub service: &'static str,
    pub mode: CeilingMode,
    /// The bucket's period: one token per this many microseconds (at least
    /// 1).
    pub period_us: u64,
    /// The bucket's depth: requests that may arrive back to back (at least
    /// 1).
    pub burst: u32,
    /// Where the limit was stated: the `system.toml` table that set its
    /// numbers (`[builtin_services]`), or [`SOURCE_CONTRACT`]. The log of a
    /// request over the limit names it.
    pub source: &'static str,
}

impl ArrivalCeilingRow {
    /// Whether this row names the resolved service name `name`
    /// (`<node_fqn>/<service>`).
    fn names(&self, name: &str) -> bool {
        name.strip_prefix(self.node_fqn)
            .and_then(|rest| rest.strip_prefix('/'))
            == Some(self.service)
    }
}

/// A rate given as a token period in microseconds, shown in requests per
/// second: `5`, `0.5`, `2.5`, to a thousandth.
struct PerSecond(u64);

impl core::fmt::Display for PerSecond {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let period = self.0.max(1);
        // Thousandths of a request per second, rounded to nearest.
        let milli = 1_000_000_000u64.saturating_add(period / 2) / period;
        let (whole, frac) = (milli / 1000, milli % 1000);
        if frac == 0 {
            write!(f, "{whole}")
        } else if frac % 100 == 0 {
            write!(f, "{whole}.{}", frac / 100)
        } else if frac % 10 == 0 {
            write!(f, "{whole}.{:02}", frac / 10)
        } else {
            write!(f, "{whole}.{frac:03}")
        }
    }
}

/// The log line of a request over its row's limit: served (`monitor`) or
/// refused (`drop`), with what to raise and where.
pub struct OverLimit<'a>(pub &'a ArrivalCeilingRow);

impl core::fmt::Display for OverLimit<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let r = self.0;
        write!(
            f,
            "service {}/{}: request {}, above its limit of {} per second with a burst of {}. ",
            r.node_fqn,
            r.service,
            match r.mode {
                CeilingMode::Monitor => "served",
                CeilingMode::Drop => "refused",
            },
            PerSecond(r.period_us),
            r.burst
        )?;
        if r.source == SOURCE_CONTRACT {
            write!(
                f,
                "Raise the contract's `arrival_curve` for it (or state the limit under \
                 `[builtin_services]` in system.toml instead)."
            )
        } else {
            write!(
                f,
                "Raise `rate_hz` / `burst` under {} in system.toml.",
                r.source
            )
        }
    }
}

#[cfg(all(
    any(feature = "param-services", feature = "lifecycle-services"),
    any(has_rmw, test)
))]
/// Where to state `monitor` instead of `drop` for a row's service.
struct MonitorInstead<'a>(&'a ArrivalCeilingRow);

#[cfg(all(
    any(feature = "param-services", feature = "lifecycle-services"),
    any(has_rmw, test)
))]
impl core::fmt::Display for MonitorInstead<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if self.0.source == SOURCE_CONTRACT {
            write!(
                f,
                "State `monitor` for it in the platform file's `arrival_ceiling`"
            )
        } else {
            write!(
                f,
                "State `limit = \"monitor\"` for it under {} in system.toml",
                self.0.source
            )
        }
    }
}

static ROWS_PTR: AtomicPtr<ArrivalCeilingRow> = AtomicPtr::new(core::ptr::null_mut());
static ROWS_LEN: AtomicUsize = AtomicUsize::new(0);

/// Install the image's rows. Services created before this call keep no
/// ceiling, so call it before creating any; a second call replaces the first
/// for services created after it.
pub fn set_arrival_ceiling_rows(rows: &'static [ArrivalCeilingRow]) {
    ROWS_PTR.store(core::ptr::null_mut(), Ordering::Release);
    ROWS_LEN.store(rows.len(), Ordering::Release);
    ROWS_PTR.store(rows.as_ptr() as *mut ArrivalCeilingRow, Ordering::Release);
}

/// The installed rows.
fn installed_rows() -> &'static [ArrivalCeilingRow] {
    let rows = ROWS_PTR.load(Ordering::Acquire);
    if rows.is_null() {
        return &[];
    }
    // SAFETY: only `set_arrival_ceiling_rows` stores here, from a `'static`
    // slice of `ROWS_LEN` rows, the length stored before the pointer.
    unsafe { core::slice::from_raw_parts(rows, ROWS_LEN.load(Ordering::Acquire)) }
}

/// The row for the resolved service name `name`, if one is installed.
#[must_use]
pub fn arrival_ceiling_row(name: &str) -> Option<&'static ArrivalCeilingRow> {
    installed_rows().iter().find(|r| r.names(name))
}

/// Refuse a built-in service the installed rows ask to drop requests from,
/// on a backend that cannot release a taken request without answering it:
/// such a request would hold its reply slot for good. Called right after the
/// service is created; `backend` is the session's implementation identifier.
#[cfg(all(
    any(feature = "param-services", feature = "lifecycle-services"),
    any(has_rmw, test)
))]
pub(crate) fn refuse_undiscardable(
    name: &str,
    discards: bool,
    backend: Option<&str>,
) -> Result<(), nros_rmw::TransportError> {
    match arrival_ceiling_row(name) {
        Some(row) if row.mode == CeilingMode::Drop && !discards => {
            nros_log::log_error!(
                nros_log::get_logger("nros"),
                "service {}: its limit refuses a request over it (drop), and the RMW backend \
                 {} cannot release a request without answering it, so a dropped request would \
                 hold its reply slot for good. The service is not created. {}, or use a \
                 backend that can drop a request.",
                name,
                backend.unwrap_or("of this image"),
                MonitorInstead(row)
            );
            Err(nros_rmw::TransportError::InvalidConfig)
        }
        _ => Ok(()),
    }
}

#[cfg(all(
    any(feature = "param-services", feature = "lifecycle-services"),
    any(has_rmw, test)
))]
/// What the check says about one taken request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Run the handler.
    Serve,
    /// Refuse it without running the handler.
    Refuse,
}

#[cfg(all(
    any(feature = "param-services", feature = "lifecycle-services"),
    any(has_rmw, test)
))]
/// Where a slot's row lookup stands.
#[derive(Clone, Copy, Debug)]
enum Lookup {
    /// Not looked up yet: the first request looks it up.
    Pending,
    /// The service has no row.
    None,
    Row(&'static ArrivalCeilingRow),
    // GitHub #8125.
    /// Its row says `drop` and its backend cannot release a request it does
    /// not answer: the service is not served at all.
    Refused,
}

#[cfg(all(
    any(feature = "param-services", feature = "lifecycle-services"),
    any(has_rmw, test)
))]
/// The check's state for one built-in service of one node: its row, looked
/// up once, and its bucket.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slot {
    lookup: Lookup,
    /// The bucket's theoretical arrival time (GCRA), µs on the executor's
    /// clock: a request conforms when it arrives no earlier than this minus
    /// the burst's tolerance.
    tat_us: u64,
    over: u32,
    /// A request over the ceiling was the last one seen, so the next one over
    /// it continues that run and is not logged again.
    in_episode: bool,
    /// The service's row asks for a check and the executor has no clock: said
    /// once.
    no_clock_said: bool,
}

#[cfg(all(
    any(feature = "param-services", feature = "lifecycle-services"),
    any(has_rmw, test)
))]
impl Slot {
    /// A slot that has not looked its row up yet.
    pub(crate) const NEW: Self = Self {
        lookup: Lookup::Pending,
        tat_us: 0,
        over: 0,
        in_episode: false,
        no_clock_said: false,
    };

    /// Requests that arrived over the ceiling so far, served (monitor) or
    /// refused (drop).
    #[must_use]
    pub(crate) fn over_ceiling(&self) -> u32 {
        self.over
    }

    /// The slot's row, looked up from the resolved service name `name` on
    /// the first call. `discards` is whether the service's backend can
    /// release a request it does not answer.
    ///
    /// A `drop` row on a backend that cannot fails closed here, whatever
    /// order the rows and the service were set up in: the service is
    /// [refused](Self::refused) and never takes a request, so none can hold
    /// a reply slot. Creating the service already refuses it when the rows
    /// are installed first; this covers rows installed after it.
    pub(crate) fn row(&mut self, name: &str, discards: bool) -> Option<&'static ArrivalCeilingRow> {
        if let Lookup::Pending = self.lookup {
            self.lookup = match arrival_ceiling_row(name) {
                Some(r) if r.mode == CeilingMode::Drop && !discards => {
                    nros_log::log_error!(
                        nros_log::get_logger("nros"),
                        "service {}: its limit refuses a request over it (drop), and its RMW \
                         backend cannot release a request without answering it, so a dropped \
                         request would hold its reply slot for good. The service is not \
                         served. {}, or use a backend that can drop a request.",
                        name,
                        MonitorInstead(r)
                    );
                    Lookup::Refused
                }
                Some(r) => Lookup::Row(r),
                None => Lookup::None,
            };
        }
        match self.lookup {
            Lookup::Row(r) => Some(r),
            _ => None,
        }
    }

    /// Whether the service is refused: its row asks to drop and its backend
    /// cannot ([`Self::row`]). A refused service takes no request.
    pub(crate) fn refused(&self) -> bool {
        matches!(self.lookup, Lookup::Refused)
    }

    /// Whether a request arriving at `now_us` conforms to the bucket of `row`,
    /// taking a token when it does.
    fn conforms(&mut self, row: &ArrivalCeilingRow, now_us: u64) -> bool {
        let period = row.period_us.max(1);
        let tolerance = period.saturating_mul(u64::from(row.burst.max(1)) - 1);
        if now_us.saturating_add(tolerance) < self.tat_us {
            return false;
        }
        self.tat_us = self.tat_us.max(now_us).saturating_add(period);
        true
    }

    /// Check one request just taken from the slot's service, at the
    /// executor's `clock`. With no row, or none looked up yet
    /// ([`Self::row`]), [`Verdict::Serve`] and nothing else.
    ///
    /// Without a clock the bucket cannot run: a monitored request is served
    /// uncounted, a dropped one is refused, and either is said once.
    pub(crate) fn check(&mut self, clock: Option<fn() -> u64>) -> Verdict {
        let Lookup::Row(row) = self.lookup else {
            return Verdict::Serve;
        };
        let Some(now_us) = clock.map(|c| c()) else {
            if !self.no_clock_said {
                self.no_clock_said = true;
                nros_log::log_error!(
                    nros_log::get_logger("nros"),
                    "service {}/{}: its arrival ceiling cannot be checked, the executor has \
                     no clock; {}",
                    row.node_fqn,
                    row.service,
                    match row.mode {
                        CeilingMode::Monitor => "its requests are served unchecked",
                        CeilingMode::Drop => "every request to it is refused",
                    }
                );
            }
            return match row.mode {
                CeilingMode::Monitor => Verdict::Serve,
                CeilingMode::Drop => {
                    self.over = self.over.saturating_add(1);
                    Verdict::Refuse
                }
            };
        };
        if self.conforms(row, now_us) {
            self.in_episode = false;
            return Verdict::Serve;
        }
        self.over = self.over.saturating_add(1);
        if !self.in_episode {
            self.in_episode = true;
            // Once per run of requests over the limit.
            nros_log::log_warn!(nros_log::get_logger("nros"), "{}", OverLimit(row));
        }
        match row.mode {
            CeilingMode::Monitor => Verdict::Serve,
            CeilingMode::Drop => Verdict::Refuse,
        }
    }
}

#[cfg(all(
    any(feature = "param-services", feature = "lifecycle-services"),
    any(has_rmw, test)
))]
#[cfg(all(
    any(feature = "param-services", feature = "lifecycle-services"),
    any(has_rmw, test)
))]
impl crate::executor::Executor<'_> {
    /// How many requests to the built-in parameter or lifecycle service
    /// `service` (its resolved name, `/ns/node/set_parameters`) arrived over
    /// the arrival ceiling its row states, served (monitor) or refused (drop).
    /// `None` when the executor serves no such service.
    pub fn arrival_ceiling_over_count(&self, service: &str) -> Option<u32> {
        #[cfg(feature = "param-services")]
        if let Some(params) = self.params.as_deref()
            && let Some(n) = params.services.iter().find_map(|s| s.over_ceiling(service))
        {
            return Some(n);
        }
        #[cfg(feature = "lifecycle-services")]
        if let Some(n) = self
            .lifecycle
            .iter()
            .find_map(|e| e.state.services.over_ceiling(service))
        {
            return Some(n);
        }
        None
    }
}

/// One slot per built-in service of a set.
#[cfg(all(
    any(feature = "param-services", feature = "lifecycle-services"),
    any(has_rmw, test)
))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slots<const N: usize>(pub(crate) [Slot; N]);

#[cfg(all(
    any(feature = "param-services", feature = "lifecycle-services"),
    any(has_rmw, test)
))]
impl<const N: usize> Slots<N> {
    pub(crate) const NEW: Self = Self([Slot::NEW; N]);
}

// GitHub #8125 -- the rows the unit tests of the services read. The table is
// the process's, so every test's rows are installed once, together, each on
// a node no other test names.
#[cfg(test)]
#[cfg(any(feature = "param-services", feature = "lifecycle-services"))]
pub(crate) fn install_test_rows() {
    const fn row(
        node_fqn: &'static str,
        service: &'static str,
        mode: CeilingMode,
    ) -> ArrivalCeilingRow {
        ArrivalCeilingRow {
            node_fqn,
            service,
            mode,
            period_us: 1_000,
            burst: 1,
            source: SOURCE_CONTRACT,
        }
    }
    static ROWS: [ArrivalCeilingRow; 9] = [
        row("/ac_monitor", "set_parameters", CeilingMode::Monitor),
        row("/ac_drop", "set_parameters", CeilingMode::Drop),
        row("/ac_drop", "set_parameters_atomically", CeilingMode::Drop),
        row("/ac_drop", "get_parameters", CeilingMode::Drop),
        row("/ac_nodiscard", "get_parameters", CeilingMode::Drop),
        row("/ac_lc", "get_state", CeilingMode::Drop),
        row("/ac_late", "get_parameters", CeilingMode::Drop),
        row("/ac_lc_late", "get_state", CeilingMode::Drop),
        row("/ac_lc_cs", "change_state", CeilingMode::Drop),
    ];
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| set_arrival_ceiling_rows(&ROWS));
}

#[cfg(test)]
#[cfg(any(feature = "param-services", feature = "lifecycle-services"))]
mod tests {
    use super::*;

    const fn row(mode: CeilingMode, period_us: u64, burst: u32) -> ArrivalCeilingRow {
        ArrivalCeilingRow {
            node_fqn: "/n",
            service: "get_state",
            mode,
            period_us,
            burst,
            source: SOURCE_CONTRACT,
        }
    }

    fn slot(r: &'static ArrivalCeilingRow) -> Slot {
        Slot {
            lookup: Lookup::Row(r),
            ..Slot::NEW
        }
    }

    #[test]
    fn a_row_names_its_service_under_its_node_and_nothing_else() {
        let r = row(CeilingMode::Monitor, 1, 1);
        assert!(r.names("/n/get_state"));
        assert!(!r.names("/n/get_states"));
        assert!(!r.names("/nn/get_state"));
        assert!(!r.names("/n2/get_state"));
    }

    #[test]
    fn the_log_says_the_limit_in_requests_per_second_and_where_to_raise_it() {
        let stated = ArrivalCeilingRow {
            node_fqn: "/robot/my_node",
            service: "change_state",
            mode: CeilingMode::Drop,
            period_us: 200_000,
            burst: 2,
            source: "[builtin_services.nodes.\"/robot/my_node\".services.change_state]",
        };
        assert_eq!(
            std::format!("{}", OverLimit(&stated)),
            "service /robot/my_node/change_state: request refused, above its limit of 5 per \
             second with a burst of 2. Raise `rate_hz` / `burst` under \
             [builtin_services.nodes.\"/robot/my_node\".services.change_state] in system.toml."
        );
        let monitored = ArrivalCeilingRow {
            mode: CeilingMode::Monitor,
            source: "[image.stub.builtin_services]",
            ..stated
        };
        assert_eq!(
            std::format!("{}", OverLimit(&monitored)),
            "service /robot/my_node/change_state: request served, above its limit of 5 per \
             second with a burst of 2. Raise `rate_hz` / `burst` under \
             [image.stub.builtin_services] in system.toml."
        );
        let contract = ArrivalCeilingRow {
            source: SOURCE_CONTRACT,
            period_us: 100_000,
            burst: 1,
            ..stated
        };
        assert_eq!(
            std::format!("{}", OverLimit(&contract)),
            "service /robot/my_node/change_state: request refused, above its limit of 10 per \
             second with a burst of 1. Raise the contract's `arrival_curve` for it (or state \
             the limit under `[builtin_services]` in system.toml instead)."
        );
        for (period_us, shown) in [
            (2_000_000, "0.5"),
            (400_000, "2.5"),
            (333_334, "3"),
            (40_000, "25"),
            (1, "1000000"),
            (800_000, "1.25"),
            (3_000_000, "0.333"),
        ] {
            assert_eq!(
                std::format!("{}", PerSecond(period_us)),
                shown,
                "{period_us}"
            );
        }
    }

    #[test]
    fn a_burst_of_one_admits_one_request_per_period() {
        static R: ArrivalCeilingRow = row(CeilingMode::Drop, 100, 1);
        let mut s = slot(&R);
        assert!(s.conforms(&R, 1_000));
        assert!(!s.conforms(&R, 1_099), "one period has not passed");
        assert!(s.conforms(&R, 1_100));
        assert!(s.conforms(&R, 5_000), "an idle stretch earns no burst");
        assert!(!s.conforms(&R, 5_000));
    }

    #[test]
    fn a_burst_admits_that_many_back_to_back_then_one_per_period() {
        static R: ArrivalCeilingRow = row(CeilingMode::Drop, 100, 3);
        let mut s = slot(&R);
        assert!(s.conforms(&R, 1_000));
        assert!(s.conforms(&R, 1_000));
        assert!(s.conforms(&R, 1_000));
        assert!(!s.conforms(&R, 1_000), "a fourth back to back is over");
        assert!(s.conforms(&R, 1_100));
    }

    #[test]
    fn a_drop_row_refuses_a_service_whose_backend_cannot_release_a_request() {
        install_test_rows();
        assert_eq!(
            refuse_undiscardable("/ac_drop/get_parameters", false, Some("rmw_uorb")),
            Err(nros_rmw::TransportError::InvalidConfig)
        );
        assert_eq!(
            refuse_undiscardable("/ac_drop/get_parameters", true, None),
            Ok(())
        );
        assert_eq!(
            refuse_undiscardable("/ac_monitor/set_parameters", false, None),
            Ok(()),
            "a monitored request is always answered"
        );
        assert_eq!(
            refuse_undiscardable("/elsewhere/get_parameters", false, None),
            Ok(()),
            "no row, no check"
        );
    }
}

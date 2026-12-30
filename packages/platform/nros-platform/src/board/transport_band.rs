//! The transport-band premise, checked at boot.
//!
//! The real-time certificate assumes every executor level runs strictly below
//! the transport band: the RMW's receive task (zenoh-pico's executor thread),
//! the board's network poll task and, on a TX-batching build, zenoh-pico's
//! batch flush task (`zpico_flush`, the holder of a deferred retry). A level that meets or passes the band's
//! lowest member can starve the receive drain, and the analysis no longer
//! describes the image.
//!
//! One check serves every runner. The Rust runners call
//! [`check_transport_band`]; the C runners call
//! [`nros_sched_task_transport_band_check`], which reads the same two facts
//! from the same place:
//!
//! - **Whether the image is a safety image** (its contract supervises a
//!   deadline). The generated entry declares it before the runner starts
//!   ([`declare_safety_image`] / `nros_image_declare_safety`). Nothing
//!   declares it on any other image, so the default is "not a safety image".
//! - **The band**, stated by whoever creates the transport tasks: the board
//!   entry states the read and poll tasks ([`state_transport_band`] /
//!   `nros_sched_task_state_transport_band`), and zenoh-pico's shim states the
//!   flush task when its build creates one ([`state_transport_flush`] /
//!   `nros_sched_task_state_transport_flush`).
//!
//! On a safety image a level at or above the band REFUSES the boot, and so
//! does a band nobody stated: the premise cannot be shown to hold. On any
//! other image the check only reports, because a level that preempts transport
//! on purpose is a legitimate design there.

use core::{
    ffi::c_char,
    fmt,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};

/// The transport tasks' priorities, in the kernel's own raw units. `None` for
/// a task this image does not create.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransportBand {
    /// The RMW receive task (zenoh-pico's executor thread, which also runs the
    /// lease).
    pub read: Option<u32>,
    /// The board's network poll task.
    pub poll: Option<u32>,
    /// zenoh-pico's batch flush task (`zpico_flush`), on a build that creates
    /// one (TX batching on a multi-threaded port).
    pub flush: Option<u32>,
}

impl TransportBand {
    /// The band's lowest member: the first task a level would starve. `None`
    /// when the image creates no transport task, so there is nothing a level
    /// could starve.
    #[must_use]
    pub fn floor(&self) -> Option<u32> {
        [self.read, self.poll, self.flush]
            .into_iter()
            .flatten()
            .min()
    }
}

/// What [`check_transport_band`] decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandVerdict {
    /// Every level is below the band, or there is no band to starve.
    Holds,
    /// Levels meet the band and the image is not a safety image: reported,
    /// the boot goes on.
    Reported {
        /// How many levels meet the band.
        offenders: usize,
    },
    /// A safety image whose premise does not hold: the caller must not start.
    Refused {
        /// How many levels meet the band (0 when the band was not stated).
        offenders: usize,
    },
}

impl BandVerdict {
    /// Whether the caller must stop the boot.
    #[must_use]
    pub const fn refuses(&self) -> bool {
        matches!(self, BandVerdict::Refused { .. })
    }
}

/// Whether a level at `priority` meets the band whose floor is `floor`.
/// Bigger is more urgent, as on FreeRTOS: the premise is `priority < floor`.
#[must_use]
pub const fn meets_band(priority: i64, floor: u32) -> bool {
    priority >= floor as i64
}

/// Check the premise over `levels`, `(name, raw priority)` each, and say what
/// was found through `out` (one call per line).
///
/// `band` is `None` when nobody stated it. `safety_image` selects refusal over
/// report.
pub fn check_transport_band<'a, I>(
    levels: I,
    band: Option<TransportBand>,
    safety_image: bool,
    out: &mut dyn FnMut(fmt::Arguments<'_>),
) -> BandVerdict
where
    I: IntoIterator<Item = (&'a str, i64)>,
{
    let Some(band) = band else {
        if safety_image {
            out(format_args!(
                "nros: safety image refused to start: this board entry did not state its \
                 transport band, so the premise that every executor level runs below it \
                 cannot be checked"
            ));
            return BandVerdict::Refused { offenders: 0 };
        }
        return BandVerdict::Holds;
    };
    let Some(floor) = band.floor() else {
        return BandVerdict::Holds;
    };
    let read = Opt(band.read);
    let poll = Opt(band.poll);
    let flush = Opt(band.flush);
    let mut offenders = 0usize;
    for (name, priority) in levels {
        if !meets_band(priority, floor) {
            continue;
        }
        if offenders == 0 {
            if safety_image {
                out(format_args!(
                    "nros: safety image refused to start: an executor level meets the \
                     transport band (raw kernel priorities)"
                ));
            } else {
                out(format_args!(
                    "nros: sched task priority meets the transport band (raw kernel priorities):"
                ));
            }
            out(format_args!(
                "  transport: zenoh_read {read}, net_poll {poll}, zpico_flush {flush} (floor {floor})"
            ));
        }
        offenders += 1;
        out(format_args!(
            "  level `{name}` at {priority} >= {floor} — it PREEMPTS transport I/O"
        ));
    }
    if offenders == 0 {
        return BandVerdict::Holds;
    }
    if safety_image {
        out(format_args!(
            "  The real-time certificate assumes every executor level runs below {floor}. \
             Lower each level named above below {floor}, or raise the transport band."
        ));
        BandVerdict::Refused { offenders }
    } else {
        out(format_args!(
            "  Intended? then nothing to do. If NOT intended: starving the RX drain stalls \
             publishers on retransmission, which costs far more than the deadline it was \
             meant to protect."
        ));
        BandVerdict::Reported { offenders }
    }
}

/// `Some(n)` prints `n`, `None` prints `none`.
struct Opt(Option<u32>);

impl fmt::Display for Opt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(n) => write!(f, "{n}"),
            None => f.write_str("none"),
        }
    }
}

// ---------------------------------------------------------------------------
// The image's two boot facts. Written before the scheduler starts, read once
// by the runner; a load/store atomic is all either needs.
// ---------------------------------------------------------------------------

static SAFETY_IMAGE: AtomicBool = AtomicBool::new(false);
static BAND_STATED: AtomicBool = AtomicBool::new(false);
/// `ABSENT` for a task the image does not create.
static BAND_READ: AtomicU32 = AtomicU32::new(ABSENT);
static BAND_POLL: AtomicU32 = AtomicU32::new(ABSENT);
static BAND_FLUSH: AtomicU32 = AtomicU32::new(ABSENT);
const ABSENT: u32 = u32::MAX;

/// Declare this image a safety image. Called by the generated entry, never by
/// hand; it cannot be undone.
pub fn declare_safety_image() {
    SAFETY_IMAGE.store(true, Ordering::Release);
}

/// Whether the entry declared this image a safety image.
#[must_use]
pub fn is_safety_image() -> bool {
    SAFETY_IMAGE.load(Ordering::Acquire)
}

/// State the board entry's half of the transport band, the read and poll
/// tasks, with the priorities it gives them. `band.flush` is not the entry's
/// to state and is ignored here: the flush task's creator states it with
/// [`state_transport_flush`].
pub fn state_transport_band(band: TransportBand) {
    BAND_READ.store(band.read.unwrap_or(ABSENT), Ordering::Relaxed);
    BAND_POLL.store(band.poll.unwrap_or(ABSENT), Ordering::Relaxed);
    BAND_STATED.store(true, Ordering::Release);
}

/// State the batch flush task's priority. Called by the code that decides it
/// (zenoh-pico's shim), only on a build that creates the task; the last call
/// wins.
pub fn state_transport_flush(priority: u32) {
    BAND_FLUSH.store(priority, Ordering::Relaxed);
}

/// The band last stated, or `None` when the board entry stated none. The
/// flush member is present only when its creator stated it.
#[must_use]
pub fn stated_transport_band() -> Option<TransportBand> {
    if !BAND_STATED.load(Ordering::Acquire) {
        return None;
    }
    let get = |a: &AtomicU32| match a.load(Ordering::Relaxed) {
        ABSENT => None,
        n => Some(n),
    };
    Some(TransportBand {
        read: get(&BAND_READ),
        poll: get(&BAND_POLL),
        flush: get(&BAND_FLUSH),
    })
}

// ---------------------------------------------------------------------------
// The C runners' surface.
// ---------------------------------------------------------------------------

/// [`declare_safety_image`], for a generated C/C++ entry.
#[unsafe(no_mangle)]
pub extern "C" fn nros_image_declare_safety() {
    declare_safety_image();
}

/// [`state_transport_band`], for a C board entry. A negative priority means
/// the image does not create that task.
#[unsafe(no_mangle)]
pub extern "C" fn nros_sched_task_state_transport_band(read: i32, poll: i32) {
    let opt = |p: i32| u32::try_from(p).ok();
    state_transport_band(TransportBand {
        read: opt(read),
        poll: opt(poll),
        flush: None,
    });
}

/// [`state_transport_flush`], for zenoh-pico's shim. A negative priority
/// states nothing.
#[unsafe(no_mangle)]
pub extern "C" fn nros_sched_task_state_transport_flush(priority: i32) {
    if let Ok(p) = u32::try_from(priority) {
        state_transport_flush(p);
    }
}

/// The check for a C runner, over its sched task table: `n` rows `stride`
/// bytes apart, with `first_name` and `first_priority` pointing at row 0's
/// `name` and `priority` fields. Reads the band and the safety declaration
/// from the stated facts. Each report line goes to `write` (NUL-terminated,
/// newline included), when it is not null.
///
/// Returns 0 when the boot may go on (the premise holds, or a non-safety image
/// was reported) and -1 when it must not.
///
/// # Safety
/// `first_name` and `first_priority` must address `n` rows `stride` bytes
/// apart, each `name` null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_sched_task_transport_band_check(
    first_name: *const *const c_char,
    first_priority: *const i64,
    stride: usize,
    n: usize,
    write: Option<unsafe extern "C" fn(*const c_char)>,
) -> i32 {
    let rows = (0..n).map(|i| {
        // SAFETY: the caller states `n` rows `stride` bytes apart.
        let (name, priority) = unsafe {
            let name = *first_name
                .cast::<u8>()
                .add(i * stride)
                .cast::<*const c_char>();
            let priority = first_priority
                .cast::<u8>()
                .add(i * stride)
                .cast::<i64>()
                .read_unaligned();
            (name, priority)
        };
        let name = if name.is_null() {
            "?"
        } else {
            // SAFETY: a non-null name is NUL-terminated (the caller's contract).
            unsafe { core::ffi::CStr::from_ptr(name) }
                .to_str()
                .unwrap_or("?")
        };
        (name, priority)
    });
    let mut out = |args: fmt::Arguments<'_>| {
        if let Some(w) = write {
            let mut line = Line::new();
            let _ = fmt::write(&mut line, args);
            // SAFETY: `line` ends in a NUL (`Line::as_c`).
            unsafe { w(line.as_c()) };
        }
    };
    let verdict = check_transport_band(rows, stated_transport_band(), is_safety_image(), &mut out);
    if verdict.refuses() { -1 } else { 0 }
}

/// One report line for a C writer: truncated to fit, then `\n` and a NUL.
struct Line {
    buf: [u8; 256],
    len: usize,
}

impl Line {
    const fn new() -> Self {
        Self {
            buf: [0; 256],
            len: 0,
        }
    }

    fn as_c(&mut self) -> *const c_char {
        let end = self.len.min(self.buf.len() - 2);
        self.buf[end] = b'\n';
        self.buf[end + 1] = 0;
        self.buf.as_ptr().cast()
    }
}

impl fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let room = (self.buf.len() - 2).saturating_sub(self.len);
        let take = s.len().min(room);
        self.buf[self.len..self.len + take].copy_from_slice(&s.as_bytes()[..take]);
        self.len += take;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern crate std;
    use std::{string::String, vec::Vec};

    const BAND: TransportBand = TransportBand {
        read: Some(4),
        poll: Some(5),
        flush: None,
    };

    fn run(
        levels: &[(&str, i64)],
        band: Option<TransportBand>,
        safety: bool,
    ) -> (BandVerdict, Vec<String>) {
        let mut lines = Vec::new();
        let v = check_transport_band(levels.iter().copied(), band, safety, &mut |a| {
            lines.push(std::format!("{a}"))
        });
        (v, lines)
    }

    #[test]
    fn the_floor_is_the_lowest_member_present() {
        assert_eq!(BAND.floor(), Some(4));
        assert_eq!(
            TransportBand {
                read: None,
                poll: Some(2),
                flush: None,
            }
            .floor(),
            Some(2)
        );
        assert_eq!(
            TransportBand {
                read: None,
                poll: None,
                flush: None,
            }
            .floor(),
            None
        );
    }

    #[test]
    fn a_flush_task_below_read_and_poll_moves_the_floor() {
        let with_flush = TransportBand {
            flush: Some(3),
            ..BAND
        };
        assert_eq!(with_flush.floor(), Some(3));
        // A level at 3 holds without the flush task and meets the band with it.
        assert_eq!(
            run(&[("ctrl", 3), ("lo", 1)], Some(BAND), true).0,
            BandVerdict::Holds
        );
        let (v, lines) = run(&[("ctrl", 3), ("lo", 1)], Some(with_flush), true);
        assert_eq!(v, BandVerdict::Refused { offenders: 1 });
        let text = lines.join("\n");
        assert!(
            text.contains("zenoh_read 4, net_poll 5, zpico_flush 3 (floor 3)"),
            "{text}"
        );
        // A flush task above the others leaves the floor where it was.
        let high = TransportBand {
            flush: Some(6),
            ..BAND
        };
        assert_eq!(high.floor(), Some(4));
        // The flush task alone is still a band.
        let only = TransportBand {
            read: None,
            poll: None,
            flush: Some(2),
        };
        assert_eq!(only.floor(), Some(2));
    }

    #[test]
    fn no_flush_task_keeps_the_two_member_band() {
        let (v, lines) = run(&[("ctrl", 4), ("lo", 1)], Some(BAND), false);
        assert_eq!(v, BandVerdict::Reported { offenders: 1 });
        assert!(
            lines
                .iter()
                .any(|l| l.contains("zenoh_read 4, net_poll 5, zpico_flush none (floor 4)")),
            "{lines:?}"
        );
    }

    #[test]
    fn a_level_below_the_band_holds() {
        for safety in [false, true] {
            let (v, lines) = run(&[("hi", 3), ("lo", 1)], Some(BAND), safety);
            assert_eq!(v, BandVerdict::Holds);
            assert!(lines.is_empty(), "{lines:?}");
        }
    }

    #[test]
    fn a_level_equal_to_the_floor_meets_the_band() {
        let (v, lines) = run(&[("hi", 4), ("lo", 1)], Some(BAND), false);
        assert_eq!(v, BandVerdict::Reported { offenders: 1 });
        assert!(
            lines.iter().any(|l| l.contains("`hi` at 4 >= 4")),
            "{lines:?}"
        );
    }

    #[test]
    fn a_level_above_the_band_is_reported_on_a_plain_image() {
        let (v, _) = run(&[("hi", 6), ("mid", 4), ("lo", 1)], Some(BAND), false);
        assert_eq!(v, BandVerdict::Reported { offenders: 2 });
        assert!(!v.refuses());
    }

    #[test]
    fn a_safety_image_with_a_level_at_the_band_refuses_and_names_it() {
        let (v, lines) = run(&[("ctrl", 4), ("lo", 1)], Some(BAND), true);
        assert_eq!(v, BandVerdict::Refused { offenders: 1 });
        let text = lines.join("\n");
        assert!(text.contains("safety image refused to start"), "{text}");
        assert!(text.contains("`ctrl` at 4"), "{text}");
        assert!(
            text.contains("zenoh_read 4, net_poll 5, zpico_flush none (floor 4)"),
            "{text}"
        );
    }

    #[test]
    fn a_safety_image_with_no_stated_band_refuses() {
        let (v, lines) = run(&[("lo", 1)], None, true);
        assert_eq!(v, BandVerdict::Refused { offenders: 0 });
        assert!(lines[0].contains("did not state its transport band"));
        assert_eq!(run(&[("lo", 1)], None, false).0, BandVerdict::Holds);
    }

    #[test]
    fn no_transport_task_means_nothing_to_starve() {
        let none = TransportBand {
            read: None,
            poll: None,
            flush: None,
        };
        assert_eq!(run(&[("hi", 7)], Some(none), true).0, BandVerdict::Holds);
    }

    /// The C surface reads the stated facts. One test owns the process-wide
    /// statics, so the order of the steps is the order of the test.
    #[test]
    fn the_c_check_reads_the_stated_band_and_the_safety_declaration() {
        #[repr(C)]
        struct Row {
            name: *const c_char,
            pad: usize,
            priority: i64,
        }
        let rows = [
            Row {
                name: c"ctrl".as_ptr(),
                pad: 0,
                priority: 4,
            },
            Row {
                name: c"lo".as_ptr(),
                pad: 0,
                priority: 1,
            },
        ];
        let check = || unsafe {
            nros_sched_task_transport_band_check(
                &rows[0].name,
                &rows[0].priority,
                core::mem::size_of::<Row>(),
                rows.len(),
                None,
            )
        };
        // Not a safety image, no band: nothing to say.
        assert_eq!(check(), 0);
        nros_sched_task_state_transport_band(4, -1);
        assert_eq!(
            stated_transport_band(),
            Some(TransportBand {
                read: Some(4),
                poll: None,
                flush: None,
            })
        );
        // A level at the band on a plain image: reported, the boot goes on.
        assert_eq!(check(), 0);
        nros_image_declare_safety();
        assert!(is_safety_image());
        // The same table on a safety image refuses.
        assert_eq!(check(), -1);
        // And holds once the band is above every level.
        nros_sched_task_state_transport_band(5, 6);
        assert_eq!(check(), 0);
        // A negative flush priority states nothing.
        nros_sched_task_state_transport_flush(-1);
        assert_eq!(stated_transport_band().unwrap().flush, None);
        assert_eq!(check(), 0);
        // The flush task, stated by its creator, joins the band: at 4 it is
        // the floor, and `ctrl` at 4 meets it again.
        nros_sched_task_state_transport_flush(4);
        assert_eq!(
            stated_transport_band(),
            Some(TransportBand {
                read: Some(5),
                poll: Some(6),
                flush: Some(4),
            })
        );
        assert_eq!(check(), -1);
        // A board restating its own half leaves the flush member alone.
        nros_sched_task_state_transport_band(5, 6);
        assert_eq!(stated_transport_band().unwrap().flush, Some(4));
        assert_eq!(check(), -1);
    }

    #[test]
    fn a_c_line_is_truncated_and_terminated() {
        let mut l = Line::new();
        let long: String = core::iter::repeat_n('x', 400).collect();
        let _ = fmt::Write::write_str(&mut l, &long);
        let p = l.as_c();
        let s = unsafe { core::ffi::CStr::from_ptr(p) }.to_str().unwrap();
        assert_eq!(s.len(), 255);
        assert!(s.ends_with('\n'));
    }
}

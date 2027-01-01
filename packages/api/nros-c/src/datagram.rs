// Design: RFC-0162.
//! Datagram senders in C: the table a generated C or C++ entry installs, and
//! the application's calls, declared in `<rclc/datagram.h>`.

use core::{
    cell::UnsafeCell,
    ffi::{CStr, c_char},
};

use nros_node::datagram::{
    DatagramBootError, DatagramSenderRow, MAX_DATAGRAM_SENDERS, install_datagram_senders,
    nros_node_datagram_lookup, nros_node_datagram_send,
};
use portable_atomic::{AtomicBool, Ordering};

use crate::{
    error::{RCL_RET_ERROR, RCL_RET_INVALID_ARGUMENT, RCL_RET_OK, RCLC_RET_FULL, rcl_ret_t},
    node::rcl_node_t,
};

/// One UDP datagram sender an image declares in `system.toml`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct rclc_datagram_sender_row_t {
    /// The bare name of the node that owns it.
    pub node: *const c_char,
    /// The name the node looks it up by.
    pub name: *const c_char,
    /// The largest payload one send accepts, in bytes.
    pub max_payload: u32,
    /// The destination's IPv4 address.
    pub address: [u8; 4],
    /// The destination's UDP port.
    pub port: u16,
}

/// Open the sockets of the image's datagram senders, once, before the first
/// spin. The generated entry calls it; application code does not.
///
/// Returns `RCL_RET_OK`, or `RCL_RET_ERROR` with the reason logged: too many
/// rows, a name that is not UTF-8, a second call, a platform without a
/// non-blocking UDP send, or a destination or socket that did not open.
///
/// # Safety
/// `rows` points to `count` rows, each `node` and `name` a NUL-terminated
/// string, and the strings live for the rest of the process.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_datagram_senders_install(
    rows: *const rclc_datagram_sender_row_t,
    count: usize,
) -> rcl_ret_t {
    // SAFETY: this fn's own contract.
    let installed = unsafe { install(rows, count) };
    match installed {
        Ok(()) => RCL_RET_OK,
        Err(why) => {
            // The entry stops right after this, before any board funnel has
            // installed a sink.
            crate::log::ensure_default_sinks();
            nros_log::log_error!(nros_log::get_logger("nros"), "{}", why);
            RCL_RET_ERROR
        }
    }
}

/// A node's handle on one of its declared datagram senders.
///
/// Zero-initialise it, then call `rclc_datagram_sender_init`. A zeroed value is
/// no sender and sends nothing. It owns nothing, so it may be copied and needs
/// no fini: the socket belongs to the image.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct rclc_datagram_sender_t {
    /// Private: which sender this is; 0 is none.
    pub slot: i32,
}

/// Look up the sender `name` that `system.toml` declares for `node`.
///
/// Opens nothing. Returns `RCL_RET_OK`; `RCL_RET_ERROR` when the node declares
/// no sender of that name, which leaves `sender` sending nothing; or
/// `RCL_RET_INVALID_ARGUMENT` on a NULL argument.
///
/// # Safety
/// Each non-null argument is valid: `sender` writable, `node` a node, `name` a
/// NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_datagram_sender_init(
    sender: *mut rclc_datagram_sender_t,
    node: *const rcl_node_t,
    name: *const c_char,
) -> rcl_ret_t {
    if sender.is_null() || node.is_null() || name.is_null() {
        return RCL_RET_INVALID_ARGUMENT;
    }
    // SAFETY: all three are non-null and valid per this fn's contract, and a
    // node's name buffer is NUL-terminated.
    unsafe {
        let index = nros_node_datagram_lookup((*node).name.as_ptr().cast(), name);
        (*sender).slot = index + 1;
        if index < 0 { RCL_RET_ERROR } else { RCL_RET_OK }
    }
}

/// Send `len` bytes at `buf` as one datagram, without blocking and without
/// retrying.
///
/// Returns `RCL_RET_OK`; `RCLC_RET_FULL` when the send would block (the
/// datagram is dropped and counted); `RCL_RET_INVALID_ARGUMENT` when `len` is
/// over the sender's `max_payload`, `sender` is NULL, or `buf` is NULL with a
/// non-zero `len`; or `RCL_RET_ERROR` on any other failure, a sender that was
/// never found included.
///
/// # Safety
/// `sender` is NULL or a zeroed or initialised sender, and `buf` is NULL or
/// points at `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rclc_datagram_send(
    sender: *const rclc_datagram_sender_t,
    buf: *const u8,
    len: usize,
) -> rcl_ret_t {
    if sender.is_null() || (buf.is_null() && len != 0) {
        return RCL_RET_INVALID_ARGUMENT;
    }
    // SAFETY: `sender` is non-null and readable, and `buf` holds `len` bytes,
    // per this fn's contract.
    let sent = unsafe { nros_node_datagram_send((*sender).slot.saturating_sub(1), buf, len) };
    match sent {
        0 => RCL_RET_OK,
        1 => RCLC_RET_FULL,
        2 => RCL_RET_INVALID_ARGUMENT,
        _ => RCL_RET_ERROR,
    }
}

/// Why [`rclc_datagram_senders_install`] refused the rows.
enum Refused {
    Null,
    Name { index: usize },
    Boot(DatagramBootError),
}

impl core::fmt::Display for Refused {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Null => f.write_str("datagram senders: the row array is NULL"),
            Self::Name { index } => write!(
                f,
                "datagram sender #{index}: `node` and `name` must be UTF-8 strings"
            ),
            Self::Boot(e) => e.fmt(f),
        }
    }
}

const NO_ROW: DatagramSenderRow = DatagramSenderRow {
    node: "",
    name: "",
    max_payload: 0,
    address: [0; 4],
    port: 0,
};

/// The installed table keeps its rows for the life of the process, and the C
/// rows are not in the runtime's layout, so they are copied here.
struct Rows {
    claimed: AtomicBool,
    rows: UnsafeCell<[DatagramSenderRow; MAX_DATAGRAM_SENDERS]>,
}

// SAFETY: `rows` is written and lent out only by the one caller that moved
// `claimed` from false to true, and it stays true while a table refers to it.
unsafe impl Sync for Rows {}

static ROWS: Rows = Rows {
    claimed: AtomicBool::new(false),
    rows: UnsafeCell::new([NO_ROW; MAX_DATAGRAM_SENDERS]),
};

/// # Safety
/// As [`rclc_datagram_senders_install`].
unsafe fn install(rows: *const rclc_datagram_sender_row_t, count: usize) -> Result<(), Refused> {
    if count > MAX_DATAGRAM_SENDERS {
        return Err(Refused::Boot(DatagramBootError::TooMany { count }));
    }
    let rows: &[rclc_datagram_sender_row_t] = if count == 0 {
        &[]
    } else if rows.is_null() {
        return Err(Refused::Null);
    } else {
        // SAFETY: non-null, and `count` rows per this fn's contract.
        unsafe { core::slice::from_raw_parts(rows, count) }
    };
    let mut copied = [NO_ROW; MAX_DATAGRAM_SENDERS];
    for (index, (to, from)) in copied.iter_mut().zip(rows).enumerate() {
        // SAFETY: each string is NUL-terminated and lives as long as the
        // process, per this fn's contract.
        let (node, name) = unsafe { (text(from.node), text(from.name)) };
        let (Some(node), Some(name)) = (node, name) else {
            return Err(Refused::Name { index });
        };
        *to = DatagramSenderRow {
            node,
            name,
            max_payload: from.max_payload,
            address: from.address,
            port: from.port,
        };
    }
    ROWS.claimed
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .map_err(|_| Refused::Boot(DatagramBootError::AlreadyInstalled))?;
    // SAFETY: this caller holds the claim, so nothing else reads or writes
    // `ROWS.rows`.
    let stored: &'static [DatagramSenderRow] = unsafe {
        *ROWS.rows.get() = copied;
        &(&*ROWS.rows.get())[..rows.len()]
    };
    install_datagram_senders(stored).map_err(|e| {
        // A refused install keeps no rows.
        ROWS.claimed.store(false, Ordering::Release);
        Refused::Boot(e)
    })
}

/// # Safety
/// `p` is NULL or a NUL-terminated string that lives as long as the process.
unsafe fn text(p: *const c_char) -> Option<&'static str> {
    if p.is_null() {
        return None;
    }
    // SAFETY: non-null, per this fn's contract.
    unsafe { CStr::from_ptr(p) }.to_str().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        node: &'static core::ffi::CStr,
        name: &'static core::ffi::CStr,
    ) -> rclc_datagram_sender_row_t {
        rclc_datagram_sender_row_t {
            node: node.as_ptr(),
            name: name.as_ptr(),
            max_payload: 64,
            address: [127, 0, 0, 1],
            port: 9,
        }
    }

    /// One test: the installed table is the process's.
    #[test]
    fn the_c_rows_are_installed_once() {
        // SAFETY: every call below passes the rows it counts, with static
        // strings.
        unsafe {
            assert_eq!(
                rclc_datagram_senders_install(core::ptr::null(), 1),
                RCL_RET_ERROR
            );
            let many = [row(c"gateway", c"panel"); 9];
            assert_eq!(
                rclc_datagram_senders_install(many.as_ptr(), 9),
                RCL_RET_ERROR
            );
            let bad = [row(c"gateway", c"\xff")];
            assert_eq!(
                rclc_datagram_senders_install(bad.as_ptr(), 1),
                RCL_RET_ERROR
            );
            let two = [row(c"gateway", c"panel"), row(c"logger", c"panel")];
            assert_eq!(rclc_datagram_senders_install(two.as_ptr(), 2), RCL_RET_OK);
            assert_eq!(
                rclc_datagram_senders_install(two.as_ptr(), 2),
                RCL_RET_ERROR
            );
        }
        assert!(nros_node::datagram::datagram_sender("logger", "panel").is_some());
        assert!(nros_node::datagram::datagram_sender("logger", "other").is_none());
    }
}

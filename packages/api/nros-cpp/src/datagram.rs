// Design: RFC-0162.
//! The FFI under `rclcpp::DatagramSender` (`<rclcpp/datagram.hpp>`).

use core::ffi::c_char;

use nros_node::datagram::{nros_node_datagram_lookup, nros_node_datagram_send};

use crate::{
    NROS_CPP_RET_ERROR, NROS_CPP_RET_FULL, NROS_CPP_RET_INVALID_ARGUMENT, NROS_CPP_RET_OK,
    nros_cpp_node_t, nros_cpp_ret_t,
};

/// The sender `name` that `system.toml` declares for `node`: its index, or -1
/// when there is none or an argument is NULL. Opens nothing.
///
/// # Safety
/// `node` is NULL or a node, and `name` is NULL or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_datagram_lookup(
    node: *const nros_cpp_node_t,
    name: *const c_char,
) -> i32 {
    if node.is_null() {
        return -1;
    }
    // SAFETY: `node` is non-null and its name buffer NUL-terminated; `name` is
    // per this fn's contract, and the lookup refuses NULL.
    unsafe { nros_node_datagram_lookup((*node).name.as_ptr().cast(), name) }
}

/// Send `len` bytes at `buf` through the sender at `index`, without blocking
/// and without retrying.
///
/// Returns `NROS_CPP_RET_OK`, `NROS_CPP_RET_FULL` when the send would block
/// (the datagram is dropped and counted), `NROS_CPP_RET_INVALID_ARGUMENT` when
/// `len` is over the sender's `max_payload` or `buf` is NULL with a non-zero
/// `len`, or `NROS_CPP_RET_ERROR` on any other failure.
///
/// # Safety
/// `buf` is NULL or points at `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_datagram_send(
    index: i32,
    buf: *const u8,
    len: usize,
) -> nros_cpp_ret_t {
    if buf.is_null() && len != 0 {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    }
    // SAFETY: this fn's own contract.
    match unsafe { nros_node_datagram_send(index, buf, len) } {
        0 => NROS_CPP_RET_OK,
        1 => NROS_CPP_RET_FULL,
        2 => NROS_CPP_RET_INVALID_ARGUMENT,
        _ => NROS_CPP_RET_ERROR,
    }
}

#[cfg(test)]
mod tests {
    use core::ffi::c_void;
    use std::sync::atomic::{AtomicU8, Ordering};

    use super::*;
    use nros_node::datagram::{DatagramSenderRow, DatagramUdpOps, install_datagram_senders};
    use nros_platform_api::{PlatformUdp, UdpTrySend};

    static OUTCOME: AtomicU8 = AtomicU8::new(0);

    struct Fake;

    impl PlatformUdp for Fake {
        fn create_endpoint(_: *mut c_void, _: *const u8, _: *const u8) -> i8 {
            0
        }
        fn free_endpoint(_: *mut c_void) {}
        fn open(_: *mut c_void, _: *const c_void, _: u32) -> i8 {
            0
        }
        fn close(_: *mut c_void) {}
        fn read(_: *const c_void, _: *mut u8, _: usize) -> usize {
            0
        }
        fn read_exact(_: *const c_void, _: *mut u8, _: usize) -> usize {
            0
        }
        fn send(_: *const c_void, _: *const u8, _: usize, _: *const c_void) -> usize {
            0
        }
        fn set_recv_timeout(_: *const c_void, _: u32) {}
        fn try_send_supported() -> bool {
            true
        }
        fn try_send(_: *const c_void, _: &[u8], _: *const c_void) -> UdpTrySend {
            match OUTCOME.load(Ordering::Relaxed) {
                0 => UdpTrySend::Sent,
                1 => UdpTrySend::Full,
                _ => UdpTrySend::Error,
            }
        }
    }

    static ROWS: [DatagramSenderRow; 1] = [DatagramSenderRow {
        node: "gateway",
        name: "panel",
        max_payload: 8,
        address: [192, 0, 2, 10],
        port: 30501,
    }];

    fn node(name: &str) -> nros_cpp_node_t {
        // SAFETY: all-zero is a valid `nros_cpp_node_t`: null pointers, empty
        // strings, no overrides.
        let mut node: nros_cpp_node_t = unsafe { core::mem::zeroed() };
        node.name[..name.len()].copy_from_slice(name.as_bytes());
        node
    }

    /// One test: the installed table is the process's.
    #[test]
    fn every_result_maps_to_its_code() {
        install_datagram_senders(&ROWS, DatagramUdpOps::of::<Fake>()).unwrap();
        let gateway = node("gateway");
        let other = node("logger");
        let bytes = [1_u8; 9];
        // SAFETY: every pointer below is NULL or points at a live value, and
        // each length is within `bytes`.
        unsafe {
            let find = |n: *const nros_cpp_node_t, name: &core::ffi::CStr| {
                nros_cpp_datagram_lookup(n, name.as_ptr())
            };
            let send = |i: i32, len: usize| nros_cpp_datagram_send(i, bytes.as_ptr(), len);

            assert_eq!(find(&gateway, c"nothing"), -1);
            assert_eq!(find(&other, c"panel"), -1, "another node's sender");
            assert_eq!(find(core::ptr::null(), c"panel"), -1);
            assert_eq!(nros_cpp_datagram_lookup(&gateway, core::ptr::null()), -1);
            assert_eq!(send(-1, 1), NROS_CPP_RET_ERROR);

            let tx = find(&gateway, c"panel");
            assert!(tx >= 0);
            assert_eq!(send(tx, 8), NROS_CPP_RET_OK);
            assert_eq!(send(tx, 9), NROS_CPP_RET_INVALID_ARGUMENT);
            assert_eq!(
                nros_cpp_datagram_send(tx, core::ptr::null(), 0),
                NROS_CPP_RET_OK
            );
            assert_eq!(
                nros_cpp_datagram_send(tx, core::ptr::null(), 1),
                NROS_CPP_RET_INVALID_ARGUMENT
            );

            OUTCOME.store(1, Ordering::Relaxed);
            assert_eq!(send(tx, 1), NROS_CPP_RET_FULL);
            OUTCOME.store(2, Ordering::Relaxed);
            assert_eq!(send(tx, 1), NROS_CPP_RET_ERROR);
        }
    }
}

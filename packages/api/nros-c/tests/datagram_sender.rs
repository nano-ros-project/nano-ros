//! The C datagram sender: every result of `rclc_datagram_send`, and the lookup
//! of an undeclared name, over a platform whose send answers what the test
//! asks for.
// GitHub #8263. Its own binary: the sender table is the process's.

use core::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicU8, Ordering};

use nros_c::{
    RCL_RET_ERROR, RCL_RET_INVALID_ARGUMENT, RCL_RET_OK, RCLC_RET_FULL,
    rcl_get_zero_initialized_node, rcl_node_t, rclc_datagram_send, rclc_datagram_sender_init,
    rclc_datagram_sender_t,
};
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

fn node(name: &str) -> rcl_node_t {
    let mut node = rcl_get_zero_initialized_node();
    node.name[..name.len()].copy_from_slice(name.as_bytes());
    node.name_len = name.len();
    node
}

#[test]
fn every_result_maps_to_its_code() {
    install_datagram_senders(&ROWS, DatagramUdpOps::of::<Fake>()).unwrap();
    let gateway = node("gateway");
    let other = node("logger");
    let panel: *const c_char = c"panel".as_ptr();
    let mut tx = rclc_datagram_sender_t::default();
    let bytes = [1_u8; 9];

    // SAFETY: every pointer below is NULL or points at a live value, and each
    // length is within `bytes`.
    unsafe {
        let send =
            |tx: &rclc_datagram_sender_t, len: usize| rclc_datagram_send(tx, bytes.as_ptr(), len);
        assert_eq!(send(&tx, 1), RCL_RET_ERROR, "never initialised");

        assert_eq!(
            rclc_datagram_sender_init(&mut tx, &gateway, c"nothing".as_ptr()),
            RCL_RET_ERROR
        );
        assert_eq!(send(&tx, 1), RCL_RET_ERROR, "a failed init sends nothing");
        assert_eq!(
            rclc_datagram_sender_init(&mut tx, &other, panel),
            RCL_RET_ERROR,
            "another node's sender"
        );

        assert_eq!(
            rclc_datagram_sender_init(core::ptr::null_mut(), &gateway, panel),
            RCL_RET_INVALID_ARGUMENT
        );
        assert_eq!(
            rclc_datagram_sender_init(&mut tx, core::ptr::null(), panel),
            RCL_RET_INVALID_ARGUMENT
        );
        assert_eq!(
            rclc_datagram_sender_init(&mut tx, &gateway, core::ptr::null()),
            RCL_RET_INVALID_ARGUMENT
        );

        assert_eq!(
            rclc_datagram_sender_init(&mut tx, &gateway, panel),
            RCL_RET_OK
        );
        assert_eq!(send(&tx, 8), RCL_RET_OK);
        assert_eq!(send(&tx, 9), RCL_RET_INVALID_ARGUMENT, "over max_payload");
        assert_eq!(
            rclc_datagram_send(&tx, core::ptr::null(), 0),
            RCL_RET_OK,
            "an empty datagram needs no buffer"
        );
        assert_eq!(
            rclc_datagram_send(&tx, core::ptr::null(), 1),
            RCL_RET_INVALID_ARGUMENT
        );
        assert_eq!(
            rclc_datagram_send(core::ptr::null(), bytes.as_ptr(), 1),
            RCL_RET_INVALID_ARGUMENT
        );

        OUTCOME.store(1, Ordering::Relaxed);
        assert_eq!(send(&tx, 1), RCLC_RET_FULL);
        OUTCOME.store(2, Ordering::Relaxed);
        assert_eq!(send(&tx, 1), RCL_RET_ERROR);
    }
}

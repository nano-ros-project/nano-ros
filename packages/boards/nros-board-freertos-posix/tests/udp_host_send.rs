//! The board's UDP send functions, linked from the board's own platform
//! objects: a datagram leaves through a host socket and a `std` receiver reads
//! it. The receive side of the UDP surface is not offered on this board.
//!
//! Builds only with the `udp-probe` feature, because linking needs the board's
//! kernel build (`FREERTOS_PORT=GCC_POSIX`, `FREERTOS_CONFIG_DIR`); run it with
//! `just freertos test-udp-send`.

use core::ffi::c_void;
use std::{net::UdpSocket, time::Duration};

// Links the board crate, and with it the C objects its `build.rs` compiles.
use nros_board_freertos_posix as _;

unsafe extern "C" {
    fn nros_platform_udp_create_endpoint(ep: *mut c_void, addr: *const u8, port: *const u8) -> i8;
    fn nros_platform_udp_free_endpoint(ep: *mut c_void);
    fn nros_platform_udp_open(sock: *mut c_void, ep: *const c_void, timeout_ms: u32) -> i8;
    fn nros_platform_udp_close(sock: *mut c_void);
    fn nros_platform_udp_send(
        sock: *const c_void,
        buf: *const u8,
        len: usize,
        ep: *const c_void,
    ) -> usize;
    fn nros_platform_udp_try_send(
        sock: *const c_void,
        buf: *const u8,
        len: usize,
        ep: *const c_void,
    ) -> i8;
    fn nros_platform_udp_listen(sock: *mut c_void, ep: *const c_void, timeout_ms: u32) -> i8;
    fn nros_platform_udp_read(sock: *const c_void, buf: *mut u8, len: usize) -> usize;
}

#[test]
fn datagrams_reach_a_host_receiver() {
    let receiver = UdpSocket::bind("127.0.0.1:0").expect("bind receiver");
    receiver
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    let port = format!("{}\0", receiver.local_addr().expect("addr").port());

    // The port's storage: one pointer for an endpoint, one `int` for a socket.
    let mut endpoint = [0usize; 1];
    let mut socket = [-1i32; 1];
    let ep = endpoint.as_mut_ptr().cast::<c_void>();
    let sock = socket.as_mut_ptr().cast::<c_void>();
    let mut got = [0u8; 64];

    // SAFETY: `ep` and `sock` point at live storage of the sizes the port uses,
    // the strings are NUL-terminated, every buffer length is its slice's own,
    // and close and free each run once, after the last use.
    unsafe {
        assert_eq!(
            nros_platform_udp_create_endpoint(ep, c"127.0.0.1".as_ptr().cast(), port.as_ptr()),
            0
        );
        assert_eq!(nros_platform_udp_open(sock, ep, 0), 0);

        assert_eq!(
            nros_platform_udp_try_send(sock, b"try".as_ptr(), 3, ep),
            0,
            "try_send must report sent"
        );
        let n = receiver.recv(&mut got).expect("try_send datagram");
        assert_eq!(&got[..n], b"try");

        assert_eq!(nros_platform_udp_send(sock, b"send".as_ptr(), 4, ep), 4);
        let n = receiver.recv(&mut got).expect("send datagram");
        assert_eq!(&got[..n], b"send");

        // Send-only board: nothing listens or reads.
        assert_eq!(nros_platform_udp_listen(sock, ep, 0), -1);
        assert_eq!(
            nros_platform_udp_read(sock, got.as_mut_ptr(), got.len()),
            usize::MAX
        );

        nros_platform_udp_close(sock);
        nros_platform_udp_free_endpoint(ep);
    }
}

#[test]
fn try_send_with_null_arguments_is_an_error_not_unsupported() {
    // The boot-time support query: an implementation answers an error other
    // than "unsupported" (-2) and sends nothing.
    // SAFETY: null arguments are the documented query; the port refuses them
    // before reading anything.
    let code = unsafe {
        nros_platform_udp_try_send(core::ptr::null(), core::ptr::null(), 0, core::ptr::null())
    };
    assert_eq!(code, -1);
}

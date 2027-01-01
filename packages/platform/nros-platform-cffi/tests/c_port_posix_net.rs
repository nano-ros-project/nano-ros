//! Phase 121.6.posix-c — runtime tests against the POSIX C net port.
//!
//! Drives a TCP loopback round-trip and a UDP loopback round-trip
//! through the canonical `nros_platform_*` symbols defined in
//! `../nros-platform-posix/src/net.c`. Multicast paths are
//! intentionally stubbed and not exercised here.

#![cfg(feature = "posix-c-port")]

use core::ffi::c_void;
use std::{mem::MaybeUninit, thread, time::Duration};

// Force the nros-platform-cffi rlib into the test binary so cargo
// honours its `cargo:rustc-link-lib=static=nros_platform_posix`
// directive. Without this the linker drops the static lib and the
// extern "C" references below stay unresolved.
#[allow(unused_imports)]
use nros_platform_cffi::CffiPlatform;

#[repr(C)]
struct PosixEndpoint {
    iptcp: *mut c_void,
}

#[repr(C)]
struct PosixSocket {
    fd: i32,
}

/// A port the kernel has just told us is free, NUL-terminated for the C API.
///
/// issue 0855 — the two tests used to name literals (`56301`, `56302`), and
/// both sat inside this host's ephemeral range (`/proc/sys/net/ipv4/
/// ip_local_port_range` = 32768–60999). The kernel hands those numbers out to
/// anything asking for an ephemeral port, so an unrelated process — a ROS
/// `component_node` from someone else's run, in the case that found this —
/// reds the test with `nros_platform_udp_listen` returning `-1`, which reads
/// as a product failure in the platform port.
///
/// Binding port 0 and reading `local_addr()` back asks the kernel for a port
/// nobody holds instead of asserting one. `SO_REUSEADDR` is deliberately not
/// set on the probe: the answer is only useful if it means "free". The
/// remaining window is between the probe closing and the C port binding —
/// microseconds, against "as long as that other process lives".
///
/// A fixed port outside the ephemeral range was the alternative and is worse:
/// it swaps a rare collision with any process for a permanent one with
/// anything else that picks the same constant, and there is no registry to
/// check a constant against.
fn free_port(proto: &str) -> Vec<u8> {
    let port = match proto {
        "udp" => std::net::UdpSocket::bind("127.0.0.1:0")
            .expect("probe udp bind")
            .local_addr()
            .expect("probe udp local_addr")
            .port(),
        _ => std::net::TcpListener::bind("127.0.0.1:0")
            .expect("probe tcp bind")
            .local_addr()
            .expect("probe tcp local_addr")
            .port(),
    };
    format!("{port}\0").into_bytes()
}

unsafe extern "C" {
    fn nros_platform_tcp_create_endpoint(ep: *mut c_void, addr: *const u8, port: *const u8) -> i8;
    fn nros_platform_tcp_free_endpoint(ep: *mut c_void);
    fn nros_platform_tcp_open(sock: *mut c_void, ep: *const c_void, timeout_ms: u32) -> i8;
    fn nros_platform_tcp_open_within(
        sock: *mut c_void,
        endpoint: *const c_void,
        timeout_ms: u32,
        connect_timeout_ms: i32,
    ) -> i8;
    fn nros_platform_tcp_listen(sock: *mut c_void, ep: *const c_void) -> i8;
    fn nros_platform_tcp_close(sock: *mut c_void);
    fn nros_platform_tcp_read(sock: *const c_void, buf: *mut u8, len: usize) -> usize;
    fn nros_platform_tcp_read_exact(sock: *const c_void, buf: *mut u8, len: usize) -> usize;
    fn nros_platform_tcp_send(sock: *const c_void, buf: *const u8, len: usize) -> usize;
    fn nros_platform_socket_accept(sock_in: *const c_void, sock_out: *mut c_void) -> i8;

    fn nros_platform_udp_create_endpoint(ep: *mut c_void, addr: *const u8, port: *const u8) -> i8;
    fn nros_platform_udp_free_endpoint(ep: *mut c_void);
    fn nros_platform_udp_open(sock: *mut c_void, ep: *const c_void, timeout_ms: u32) -> i8;
    fn nros_platform_udp_listen(sock: *mut c_void, ep: *const c_void, timeout_ms: u32) -> i8;
    fn nros_platform_udp_close(sock: *mut c_void);
    fn nros_platform_udp_read(sock: *const c_void, buf: *mut u8, len: usize) -> usize;
    fn nros_platform_udp_set_recv_timeout(sock: *const c_void, timeout_ms: u32);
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

    fn nros_platform_network_poll();
}

const ERR: usize = usize::MAX;

#[test]
fn tcp_loopback_roundtrip() {
    let addr = b"127.0.0.1\0";
    let port = free_port("tcp");

    unsafe {
        let mut ep = MaybeUninit::<PosixEndpoint>::zeroed();
        assert_eq!(
            nros_platform_tcp_create_endpoint(
                ep.as_mut_ptr() as *mut c_void,
                addr.as_ptr(),
                port.as_ptr(),
            ),
            0,
        );

        let mut server = MaybeUninit::<PosixSocket>::zeroed();
        assert_eq!(
            nros_platform_tcp_listen(
                server.as_mut_ptr() as *mut c_void,
                ep.as_ptr() as *const c_void,
            ),
            0,
        );

        let server_addr = server.as_mut_ptr() as usize;
        let ep_addr = ep.as_ptr() as usize;
        let accepted_thread = thread::spawn(move || {
            let server = server_addr as *const c_void;
            let mut con = MaybeUninit::<PosixSocket>::zeroed();
            assert_eq!(
                nros_platform_socket_accept(server, con.as_mut_ptr() as *mut c_void),
                0,
            );
            let mut buf = [0u8; 5];
            let n =
                nros_platform_tcp_read(con.as_ptr() as *const c_void, buf.as_mut_ptr(), buf.len());
            assert_ne!(n, ERR);
            assert_eq!(&buf[..n], b"hello"[..n].as_ref());
            nros_platform_tcp_close(con.as_mut_ptr() as *mut c_void);
            (ep_addr, server_addr)
        });

        // Brief grace so the accept thread is parked in accept() before
        // we connect.
        thread::sleep(Duration::from_millis(20));

        let mut client = MaybeUninit::<PosixSocket>::zeroed();
        assert_eq!(
            nros_platform_tcp_open(
                client.as_mut_ptr() as *mut c_void,
                ep.as_ptr() as *const c_void,
                1000,
            ),
            0,
        );

        let payload = b"hello";
        let sent = nros_platform_tcp_send(
            client.as_ptr() as *const c_void,
            payload.as_ptr(),
            payload.len(),
        );
        assert_eq!(sent, payload.len());

        nros_platform_tcp_close(client.as_mut_ptr() as *mut c_void);

        let _ = accepted_thread.join();

        nros_platform_tcp_close(server.as_mut_ptr() as *mut c_void);
        nros_platform_tcp_free_endpoint(ep.as_mut_ptr() as *mut c_void);
    }
}

// Issue 2779.
/// A peer that closes the connection is END-OF-STREAM to a read, not "nothing
/// yet": `nros_platform_tcp_read` returns `NROS_PLATFORM_NET_SOCKET_EOF`, which
/// zenoh-pico closes the session on (and reconnects). A 0 here left a client
/// whose router died polling the dead socket forever. Data the peer sent before
/// closing is still read first.
#[test]
fn tcp_read_reports_end_of_stream_after_the_peers_data() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = format!("{}\0", listener.local_addr().expect("addr").port()).into_bytes();
    let addr = b"127.0.0.1\0";
    let server = thread::spawn(move || {
        let (mut con, _) = listener.accept().expect("accept");
        con.write_all(b"bye").expect("write");
        // Dropping the stream sends the FIN.
    });

    unsafe {
        let mut ep = MaybeUninit::<PosixEndpoint>::zeroed();
        assert_eq!(
            nros_platform_tcp_create_endpoint(
                ep.as_mut_ptr() as *mut c_void,
                addr.as_ptr(),
                port.as_ptr(),
            ),
            0,
        );
        let mut client = MaybeUninit::<PosixSocket>::zeroed();
        assert_eq!(
            nros_platform_tcp_open(
                client.as_mut_ptr() as *mut c_void,
                ep.as_ptr() as *const c_void,
                1000,
            ),
            0,
        );
        server.join().expect("server");

        let sock = client.as_ptr() as *const c_void;
        let mut buf = [0u8; 16];
        let n = nros_platform_tcp_read(sock, buf.as_mut_ptr(), buf.len());
        assert_eq!(&buf[..n], b"bye", "the peer's data comes before its close");
        let eof = nros_platform_tcp_read(sock, buf.as_mut_ptr(), buf.len());
        assert_eq!(
            eof,
            nros_platform_api::NET_SOCKET_EOF,
            "a read after the peer closed must be end-of-stream (got {eof})"
        );
        assert_ne!(eof, ERR);
        assert_eq!(
            nros_platform_tcp_read_exact(sock, buf.as_mut_ptr(), 4),
            nros_platform_api::NET_SOCKET_EOF,
            "read_exact passes end-of-stream through"
        );

        nros_platform_tcp_close(client.as_mut_ptr() as *mut c_void);
        nros_platform_tcp_free_endpoint(ep.as_mut_ptr() as *mut c_void);
    }
}

/// Issue 2438 — the bounded open still CONNECTS: the non-blocking connect and
/// its poll must not turn a listening peer into a failure.
#[test]
fn tcp_open_within_connects_to_a_listener() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = format!("{}\0", listener.local_addr().expect("addr").port()).into_bytes();
    unsafe {
        let mut ep = MaybeUninit::<PosixEndpoint>::zeroed();
        assert_eq!(
            nros_platform_tcp_create_endpoint(
                ep.as_mut_ptr() as *mut c_void,
                c"127.0.0.1".as_ptr().cast::<u8>(),
                port.as_ptr(),
            ),
            0,
        );
        let mut client = MaybeUninit::<PosixSocket>::zeroed();
        assert_eq!(
            nros_platform_tcp_open_within(
                client.as_mut_ptr() as *mut c_void,
                ep.as_ptr() as *const c_void,
                1000,
                2000,
            ),
            0,
            "a bounded open to a listening peer must connect"
        );
        nros_platform_tcp_close(client.as_mut_ptr() as *mut c_void);
        nros_platform_tcp_free_endpoint(ep.as_mut_ptr() as *mut c_void);
    }
}

/// Issue 2438 — a peer that drops the SYN ends the bounded open at its bound,
/// not at the kernel's SYN retries (about 130 s on Linux). 192.0.2.1 is
/// TEST-NET-1 (RFC 5737), routed nowhere. A host with no route fails the
/// connect at once instead, which still meets the upper bound asserted here.
#[test]
fn tcp_open_within_gives_up_on_a_syn_dropping_peer_at_its_bound() {
    unsafe {
        let mut ep = MaybeUninit::<PosixEndpoint>::zeroed();
        assert_eq!(
            nros_platform_tcp_create_endpoint(
                ep.as_mut_ptr() as *mut c_void,
                c"192.0.2.1".as_ptr().cast::<u8>(),
                c"7447".as_ptr().cast::<u8>(),
            ),
            0,
        );
        let mut client = MaybeUninit::<PosixSocket>::zeroed();
        let started = std::time::Instant::now();
        let rc = nros_platform_tcp_open_within(
            client.as_mut_ptr() as *mut c_void,
            ep.as_ptr() as *const c_void,
            1000,
            300,
        );
        let took = started.elapsed();
        assert_eq!(rc, -1, "nothing answers at 192.0.2.1:7447");
        assert!(
            took < Duration::from_secs(3),
            "the 300 ms bound took {took:?}: the connect waited out the kernel's SYN retries"
        );
        nros_platform_tcp_free_endpoint(ep.as_mut_ptr() as *mut c_void);
    }
}

/// Issue 2389 — `nros_platform_tcp_send` to a peer that keeps the connection
/// open and stops reading never blocks for ever: each call waits at most about
/// the socket's timeout and returns what the stack took, `0` once the buffers
/// are full. It used to be a plain blocking `send()`, which is how a router
/// that stopped reading wedged a zenoh session for good.
#[test]
fn tcp_send_to_a_peer_that_stops_reading_returns_within_its_timeout() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = format!("{}\0", listener.local_addr().expect("addr").port()).into_bytes();
    unsafe {
        let mut ep = MaybeUninit::<PosixEndpoint>::zeroed();
        assert_eq!(
            nros_platform_tcp_create_endpoint(
                ep.as_mut_ptr() as *mut c_void,
                c"127.0.0.1".as_ptr().cast::<u8>(),
                port.as_ptr(),
            ),
            0,
        );
        let mut client = MaybeUninit::<PosixSocket>::zeroed();
        assert_eq!(
            nros_platform_tcp_open(
                client.as_mut_ptr() as *mut c_void,
                ep.as_ptr() as *const c_void,
                200,
            ),
            0,
        );
        // Accepted and held open, never read.
        let (_held, _) = listener.accept().expect("accept");

        let chunk = vec![0x5au8; 64 * 1024];
        let started = std::time::Instant::now();
        let mut full_after = None;
        // Loopback buffers are several MiB at most; 4096 x 64 KiB = 256 MiB
        // is far past them, so the loop ends on a `0`, never on the count.
        for _ in 0..4096 {
            let call = std::time::Instant::now();
            let n = nros_platform_tcp_send(
                client.as_ptr() as *const c_void,
                chunk.as_ptr(),
                chunk.len(),
            );
            let took = call.elapsed();
            assert_ne!(n, ERR, "a full window is not a broken connection");
            assert!(
                took < Duration::from_secs(2),
                "one send took {took:?} against a 200 ms socket timeout"
            );
            if n == 0 {
                full_after = Some(started.elapsed());
                break;
            }
        }
        assert!(
            full_after.is_some(),
            "256 MiB went into a socket whose peer reads nothing"
        );
        nros_platform_tcp_close(client.as_mut_ptr() as *mut c_void);
        nros_platform_tcp_free_endpoint(ep.as_mut_ptr() as *mut c_void);
    }
}

#[test]
fn udp_loopback_roundtrip() {
    let addr = b"127.0.0.1\0";
    let port = free_port("udp");

    unsafe {
        let mut ep = MaybeUninit::<PosixEndpoint>::zeroed();
        assert_eq!(
            nros_platform_udp_create_endpoint(
                ep.as_mut_ptr() as *mut c_void,
                addr.as_ptr(),
                port.as_ptr(),
            ),
            0,
        );

        let mut server = MaybeUninit::<PosixSocket>::zeroed();
        assert_eq!(
            nros_platform_udp_listen(
                server.as_mut_ptr() as *mut c_void,
                ep.as_ptr() as *const c_void,
                100,
            ),
            0,
        );

        let mut client = MaybeUninit::<PosixSocket>::zeroed();
        assert_eq!(
            nros_platform_udp_open(
                client.as_mut_ptr() as *mut c_void,
                ep.as_ptr() as *const c_void,
                100,
            ),
            0,
        );

        let payload = b"ping";
        let sent = nros_platform_udp_send(
            client.as_ptr() as *const c_void,
            payload.as_ptr(),
            payload.len(),
            ep.as_ptr() as *const c_void,
        );
        assert_eq!(sent, payload.len());

        let mut buf = [0u8; 4];
        let n = nros_platform_udp_read(
            server.as_ptr() as *const c_void,
            buf.as_mut_ptr(),
            buf.len(),
        );
        assert_ne!(n, ERR);
        assert_eq!(&buf[..n], &payload[..n]);

        nros_platform_udp_close(client.as_mut_ptr() as *mut c_void);
        nros_platform_udp_close(server.as_mut_ptr() as *mut c_void);
        nros_platform_udp_free_endpoint(ep.as_mut_ptr() as *mut c_void);
    }
}

/// GitHub #7919 -- a timed receive after a 0 ms one waits again. The 0 ms
/// setter switched the socket to non-blocking and the timed one never switched
/// it back, so XRCE's wait for data (a timed receive, after the 0 ms receive
/// every publish makes) returned EAGAIN at once: a ~1 kHz poll.
///
/// A LOWER bound, on the host clock (GL-0082): an upper bound alone passes for
/// a receive that does not wait at all, which is the defect.
#[test]
fn a_timed_receive_after_a_zero_ms_one_waits_its_timeout() {
    const WAIT_MS: u32 = 300;
    let addr = b"127.0.0.1\0";
    let port = free_port("udp");

    unsafe {
        let mut ep = MaybeUninit::<PosixEndpoint>::zeroed();
        assert_eq!(
            nros_platform_udp_create_endpoint(
                ep.as_mut_ptr() as *mut c_void,
                addr.as_ptr(),
                port.as_ptr(),
            ),
            0,
        );
        let mut sock = MaybeUninit::<PosixSocket>::zeroed();
        assert_eq!(
            nros_platform_udp_listen(
                sock.as_mut_ptr() as *mut c_void,
                ep.as_ptr() as *const c_void,
                100,
            ),
            0,
        );
        let s = sock.as_ptr() as *const c_void;
        let mut buf = [0u8; 4];

        // Nothing is sent: both reads find no datagram.
        nros_platform_udp_set_recv_timeout(s, 0);
        let start = std::time::Instant::now();
        nros_platform_udp_read(s, buf.as_mut_ptr(), buf.len());
        let polled = start.elapsed();
        assert!(
            polled < Duration::from_millis(u64::from(WAIT_MS)),
            "a 0 ms receive returns at once, took {polled:?}"
        );

        nros_platform_udp_set_recv_timeout(s, WAIT_MS);
        let start = std::time::Instant::now();
        nros_platform_udp_read(s, buf.as_mut_ptr(), buf.len());
        let waited = start.elapsed();
        assert!(
            waited >= Duration::from_millis(u64::from(WAIT_MS) * 9 / 10),
            "a {WAIT_MS} ms receive after a 0 ms one returned after {waited:?}: \
             the socket stayed non-blocking"
        );
        assert!(
            waited < Duration::from_secs(10),
            "a {WAIT_MS} ms receive must still return, took {waited:?}"
        );

        nros_platform_udp_close(sock.as_mut_ptr() as *mut c_void);
        nros_platform_udp_free_endpoint(ep.as_mut_ptr() as *mut c_void);
    }
}

#[test]
fn network_poll_is_noop() {
    // No assertion — just confirm the symbol exists + the call doesn't crash.
    unsafe { nros_platform_network_poll() };
}

#[test]
fn udp_try_send_delivers_one_datagram() {
    let receiver = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind");
    receiver
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("read timeout");
    let port = format!("{}\0", receiver.local_addr().expect("addr").port()).into_bytes();
    let payload: Vec<u8> = (0..100).collect();

    // SAFETY: the endpoint and socket storage have the C port's layouts and
    // outlive every call; the strings are NUL-terminated.
    unsafe {
        let mut ep = MaybeUninit::<PosixEndpoint>::zeroed();
        assert_eq!(
            nros_platform_udp_create_endpoint(
                ep.as_mut_ptr() as *mut c_void,
                c"127.0.0.1".as_ptr().cast::<u8>(),
                port.as_ptr(),
            ),
            0,
        );
        let mut client = MaybeUninit::<PosixSocket>::zeroed();
        assert_eq!(
            nros_platform_udp_open(
                client.as_mut_ptr() as *mut c_void,
                ep.as_ptr() as *const c_void,
                100,
            ),
            0,
        );

        assert_eq!(
            nros_platform_udp_try_send(
                client.as_ptr() as *const c_void,
                payload.as_ptr(),
                payload.len(),
                ep.as_ptr() as *const c_void,
            ),
            nros_platform_api::UDP_TRY_SEND_SENT,
        );
        let mut buf = [0u8; 256];
        let n = receiver.recv(&mut buf).expect("datagram arrives");
        assert_eq!(&buf[..n], &payload[..]);

        // One datagram, not more.
        receiver.set_nonblocking(true).expect("nonblocking");
        assert!(receiver.recv(&mut buf).is_err());

        nros_platform_udp_close(client.as_mut_ptr() as *mut c_void);
        nros_platform_udp_free_endpoint(ep.as_mut_ptr() as *mut c_void);
    }
}

/// A send that would block answers FULL, at once.
///
/// UDP over loopback cannot show this: the kernel releases a datagram's send
/// buffer as it transmits, so the sender's buffer never fills. An `AF_UNIX`
/// datagram socket whose peer reads nothing does fill, and the C function
/// takes any descriptor and `addrinfo`, so this drives its real full path.
#[cfg(target_os = "linux")]
#[test]
fn udp_try_send_reports_full_when_buffer_full() {
    use std::os::{
        fd::AsRawFd,
        unix::{ffi::OsStrExt, net::UnixDatagram},
    };

    let path = std::env::temp_dir().join(format!("nros-try-send-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let _receiver = UnixDatagram::bind(&path).expect("bind receiver");
    let sender = UnixDatagram::unbound().expect("sender");

    // SAFETY: `sockaddr_un` and `addrinfo` are plain C structs, valid zeroed.
    let mut addr: libc::sockaddr_un = unsafe { core::mem::zeroed() };
    // SAFETY: as above.
    let mut ai: libc::addrinfo = unsafe { core::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    let bytes = path.as_os_str().as_bytes();
    assert!(bytes.len() < addr.sun_path.len(), "temp path too long");
    for (dst, src) in addr.sun_path.iter_mut().zip(bytes) {
        *dst = *src as libc::c_char;
    }
    ai.ai_addr = (&raw mut addr).cast();
    ai.ai_addrlen = core::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;

    let ep = PosixEndpoint {
        iptcp: (&raw mut ai).cast(),
    };
    // A blocking descriptor: only the call itself may keep it from waiting.
    let sock = PosixSocket {
        fd: sender.as_raw_fd(),
    };
    let payload = [0u8; 100];
    let full = (0..10_000).any(|_| {
        // SAFETY: `sock`, `ep` and everything `ep` points at outlive the call.
        let rc = unsafe {
            nros_platform_udp_try_send(
                (&raw const sock).cast(),
                payload.as_ptr(),
                payload.len(),
                (&raw const ep).cast(),
            )
        };
        assert!(
            rc == nros_platform_api::UDP_TRY_SEND_SENT
                || rc == nros_platform_api::UDP_TRY_SEND_FULL,
            "unexpected answer {rc}"
        );
        rc == nros_platform_api::UDP_TRY_SEND_FULL
    });
    let _ = std::fs::remove_file(&path);
    assert!(full, "10 000 unread datagrams never reported FULL");
}

#[test]
fn udp_try_send_reports_an_error_for_an_oversize_datagram() {
    // SAFETY: as in `udp_try_send_delivers_one_datagram`.
    unsafe {
        let mut ep = MaybeUninit::<PosixEndpoint>::zeroed();
        assert_eq!(
            nros_platform_udp_create_endpoint(
                ep.as_mut_ptr() as *mut c_void,
                c"127.0.0.1".as_ptr().cast::<u8>(),
                c"9".as_ptr().cast::<u8>(),
            ),
            0,
        );
        let mut client = MaybeUninit::<PosixSocket>::zeroed();
        assert_eq!(
            nros_platform_udp_open(
                client.as_mut_ptr() as *mut c_void,
                ep.as_ptr() as *const c_void,
                100,
            ),
            0,
        );
        let big = vec![0u8; 70_000];
        let rc = nros_platform_udp_try_send(
            client.as_ptr() as *const c_void,
            big.as_ptr(),
            big.len(),
            ep.as_ptr() as *const c_void,
        );
        assert!(rc < 0 && rc != nros_platform_api::UDP_TRY_SEND_UNSUPPORTED);
        nros_platform_udp_close(client.as_mut_ptr() as *mut c_void);
        nros_platform_udp_free_endpoint(ep.as_mut_ptr() as *mut c_void);
    }
}

/// The trait over the C ABI: a port that implements the send says so, without
/// sending anything.
#[test]
fn udp_try_send_supported_is_true_for_the_posix_port() {
    use nros_platform_api::PlatformUdp;
    assert!(<CffiPlatform as PlatformUdp>::try_send_supported());
}

/// Each answer survives the trip through the C return value.
#[test]
fn udp_try_send_answers_round_trip_through_the_c_codes() {
    use nros_platform_api::UdpTrySend;
    for answer in [
        UdpTrySend::Sent,
        UdpTrySend::Full,
        UdpTrySend::Unsupported,
        UdpTrySend::Error,
    ] {
        assert_eq!(UdpTrySend::from_code(answer.code()), answer);
    }
}

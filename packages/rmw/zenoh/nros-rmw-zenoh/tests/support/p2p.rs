//! The two ends of a point-to-point link between two test processes, over a
//! pair of Unix datagram sockets (the IVC and RPMsg host mocks both carry
//! frames that way). Shared by `point_to_point_peer` and
//! `oversize_sample_drop`, which re-run their own binary as the second peer.

use std::{
    os::{fd::AsRawFd, unix::net::UnixDatagram},
    path::Path,
    thread,
    time::{Duration, Instant},
};

/// Bind `mine` and connect it to `theirs` once `theirs` exists.
pub fn socket_end(mine: &Path, theirs: &Path) -> UnixDatagram {
    let sock = UnixDatagram::bind(mine).expect("bind this end's socket");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !theirs.exists() {
        assert!(
            Instant::now() < deadline,
            "the other end never bound {}",
            theirs.display()
        );
        thread::sleep(Duration::from_millis(10));
    }
    sock.connect(theirs)
        .expect("connect to the other end's socket");
    sock
}

/// Wait until the connecting end's first frame (its handshake) is queued on
/// the listening end's socket, without taking it.
///
/// GitHub #8127 -- the listening end of a point-to-point link runs the
/// acceptor half of the handshake once, at open, and waits one accept timeout
/// (1 s) for it (RFC-0134 D2); the connecting end waits its much longer
/// connect timeout for the reply. Opened first, the listener failed the open
/// whenever the other process took longer than that second to open, which a
/// loaded gate host did. Opened after this returns, its handshake is already
/// waiting. Bounds setup only, so it is long.
pub fn wait_for_the_connecting_end(sock: &UnixDatagram) {
    sock.set_read_timeout(Some(Duration::from_secs(60)))
        .expect("set a read timeout on this end's socket");
    unsafe extern "C" {
        fn recv(fd: i32, buf: *mut u8, len: usize, flags: i32) -> isize;
    }
    // `MSG_PEEK` (2 on Linux and the BSDs): the frame stays queued for the
    // link to read. `UnixDatagram::peek` is not stable yet.
    const MSG_PEEK: i32 = 2;
    let mut probe = [0u8; 1];
    // SAFETY: `sock` owns an open datagram socket for the whole call, and
    // `probe` is a live, writable buffer of the length passed. A datagram
    // longer than the buffer is truncated only in this peeked copy.
    let n = unsafe { recv(sock.as_raw_fd(), probe.as_mut_ptr(), probe.len(), MSG_PEEK) };
    assert!(
        n >= 0,
        "the connecting end never sent its handshake within 60 s: {}",
        std::io::Error::last_os_error()
    );
    sock.set_read_timeout(None)
        .expect("clear the read timeout on this end's socket");
}

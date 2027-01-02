// Design: RFC-0162.

//! Datagram senders: declared, send-only, non-blocking UDP outputs.
//!
//! An image declares its senders, one destination each. Boot code hands the
//! rows to [`install_datagram_senders`] before the first spin, which opens
//! every socket. A node then asks for one of its own by name and sends one
//! datagram per call. A send never blocks and never retries: on
//! [`SendError::Full`] the datagram is dropped and counted.
//!
//! Nothing here opens a socket after install, so a lookup of an undeclared
//! name finds nothing.

use core::{
    cell::UnsafeCell,
    ffi::{CStr, c_char, c_void},
    fmt::{self, Write as _},
};

use nros_platform_api::{PlatformUdp, UdpTrySend};
use portable_atomic::{AtomicU8, AtomicU32, Ordering};

/// The most senders one image can declare.
pub const MAX_DATAGRAM_SENDERS: usize = 8;

/// One declared sender.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DatagramSenderRow {
    /// The bare name of the node that owns it.
    pub node: &'static str,
    /// The name the node looks it up by.
    pub name: &'static str,
    /// The largest payload one send accepts, in bytes.
    pub max_payload: u32,
    /// The destination's IPv4 address.
    pub address: [u8; 4],
    /// The destination's UDP port.
    pub port: u16,
}

/// Why [`install_datagram_senders`] refused the image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatagramBootError {
    /// A table is already installed; it stays as it was.
    AlreadyInstalled,
    /// More rows than [`MAX_DATAGRAM_SENDERS`].
    TooMany {
        /// The number of rows given.
        count: usize,
    },
    /// This platform port has no non-blocking UDP send.
    Unsupported {
        /// The first sender's node.
        node: &'static str,
        /// The first sender's name.
        sender: &'static str,
    },
    /// The platform refused the destination.
    Endpoint {
        /// The sender's node.
        node: &'static str,
        /// The sender's name.
        sender: &'static str,
    },
    /// The socket could not be opened.
    Open {
        /// The sender's node.
        node: &'static str,
        /// The sender's name.
        sender: &'static str,
    },
}

impl fmt::Display for DatagramBootError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::AlreadyInstalled => f.write_str("the datagram senders are already installed"),
            Self::TooMany { count } => write!(
                f,
                "{count} datagram senders declared, an image holds {MAX_DATAGRAM_SENDERS}"
            ),
            Self::Unsupported { node, sender } => write!(
                f,
                "datagram sender `{sender}` of node `{node}`: this platform has no \
                 non-blocking UDP send"
            ),
            Self::Endpoint { node, sender } => write!(
                f,
                "datagram sender `{sender}` of node `{node}`: the destination was refused"
            ),
            Self::Open { node, sender } => write!(
                f,
                "datagram sender `{sender}` of node `{node}`: the socket did not open"
            ),
        }
    }
}

impl core::error::Error for DatagramBootError {}

/// Why a send put nothing on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    /// The send would have blocked. The datagram is dropped and counted.
    Full,
    /// The payload is over the sender's `max_payload`.
    Oversize,
    /// Any other failure.
    Io,
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Full => "the send would block; the datagram was dropped",
            Self::Oversize => "the payload is over the sender's max_payload",
            Self::Io => "the datagram send failed",
        })
    }
}

impl core::error::Error for SendError {}

/// A declared sender, found by [`datagram_sender`].
#[derive(Clone, Copy, Debug)]
pub struct DatagramSender {
    index: u8,
}

impl DatagramSender {
    /// Send `bytes` as one datagram, without blocking and without retrying.
    pub fn send(&self, bytes: &[u8]) -> Result<(), SendError> {
        TABLE.send(usize::from(self.index), bytes)
    }

    /// How many datagrams this sender has dropped on [`SendError::Full`],
    /// stopping at `u32::MAX`.
    pub fn dropped_full(&self) -> u32 {
        TABLE.dropped_full(usize::from(self.index))
    }
}

/// Install the image's senders and open every socket through `ops`. Call it
/// once, before the first spin.
///
/// On an error nothing stays open and no table is installed. A second call
/// after a success is refused and changes nothing.
pub fn install_datagram_senders(
    rows: &'static [DatagramSenderRow],
    ops: DatagramUdpOps,
) -> Result<(), DatagramBootError> {
    TABLE.install(rows, ops)
}

/// The platform's UDP functions a sender table calls.
///
/// The generated entry of an image that declares a sender passes
/// [`DatagramUdpOps::PLATFORM`]. Nothing else names the platform's UDP
/// functions, so an image without senders links none of them.
#[derive(Clone, Copy, Debug)]
pub struct DatagramUdpOps {
    /// `nros_platform_udp_create_endpoint`.
    pub create_endpoint: unsafe extern "C" fn(*mut c_void, *const u8, *const u8) -> i8,
    /// `nros_platform_udp_free_endpoint`.
    pub free_endpoint: unsafe extern "C" fn(*mut c_void),
    /// `nros_platform_udp_open`.
    pub open: unsafe extern "C" fn(*mut c_void, *const c_void, u32) -> i8,
    /// `nros_platform_udp_close`.
    pub close: unsafe extern "C" fn(*mut c_void),
    /// `nros_platform_udp_try_send`.
    pub try_send: unsafe extern "C" fn(*const c_void, *const u8, usize, *const c_void) -> i8,
}

impl DatagramUdpOps {
    /// The linked platform port's C functions. A `const`, so the references
    /// land only in the code that names it.
    pub const PLATFORM: Self = Self {
        create_endpoint: nros_platform_cffi::nros_platform_udp_create_endpoint,
        free_endpoint: nros_platform_cffi::nros_platform_udp_free_endpoint,
        open: nros_platform_cffi::nros_platform_udp_open,
        close: nros_platform_cffi::nros_platform_udp_close,
        try_send: nros_platform_cffi::nros_platform_udp_try_send,
    };

    /// The functions of `P`, a platform written in Rust, under the same C
    /// contract.
    pub const fn of<P: PlatformUdp>() -> Self {
        unsafe extern "C" fn create_endpoint<P: PlatformUdp>(
            ep: *mut c_void,
            address: *const u8,
            port: *const u8,
        ) -> i8 {
            P::create_endpoint(ep, address, port)
        }
        unsafe extern "C" fn free_endpoint<P: PlatformUdp>(ep: *mut c_void) {
            P::free_endpoint(ep)
        }
        unsafe extern "C" fn open<P: PlatformUdp>(
            sock: *mut c_void,
            endpoint: *const c_void,
            timeout_ms: u32,
        ) -> i8 {
            P::open(sock, endpoint, timeout_ms)
        }
        unsafe extern "C" fn close<P: PlatformUdp>(sock: *mut c_void) {
            P::close(sock)
        }
        unsafe extern "C" fn try_send<P: PlatformUdp>(
            sock: *const c_void,
            buf: *const u8,
            len: usize,
            endpoint: *const c_void,
        ) -> i8 {
            // The C contract's support probe, null pointers and length 0: a
            // port with the send refuses the null socket, one without says so.
            if sock.is_null() && buf.is_null() && len == 0 {
                return if P::try_send_supported() {
                    UdpTrySend::Error.code()
                } else {
                    UdpTrySend::Unsupported.code()
                };
            }
            let bytes: &[u8] = if !buf.is_null() {
                // SAFETY: the caller passes `len` readable bytes at `buf`.
                unsafe { core::slice::from_raw_parts(buf, len) }
            } else if len == 0 {
                &[]
            } else {
                return UdpTrySend::Error.code();
            };
            P::try_send(sock, bytes, endpoint).code()
        }
        Self {
            create_endpoint: create_endpoint::<P>,
            free_endpoint: free_endpoint::<P>,
            open: open::<P>,
            close: close::<P>,
            try_send: try_send::<P>,
        }
    }

    /// Does the port have a non-blocking send? Asked with the C contract's
    /// probe, which sends nothing.
    fn try_send_supported(&self) -> bool {
        // SAFETY: by the C contract a call with null pointers and length 0
        // dereferences nothing.
        let code =
            unsafe { (self.try_send)(core::ptr::null(), core::ptr::null(), 0, core::ptr::null()) };
        code != UdpTrySend::Unsupported.code()
    }
}

/// The sender `name` of the node whose bare name is `node`; `None` when none
/// is declared, or none is installed yet.
pub fn datagram_sender(node: &str, name: &str) -> Option<DatagramSender> {
    datagram_sender_by_node_key(node_key(node), name)
}

/// [`datagram_sender`] for a caller that holds [`node_key`] of the node's name
/// in place of the name.
#[doc(hidden)]
pub fn datagram_sender_by_node_key(key: u64, name: &str) -> Option<DatagramSender> {
    let found = TABLE.index_of_node_key(key, name);
    let index = u8::try_from(TABLE.answer(found, recording_run())?).ok()?;
    Some(DatagramSender { index })
}

/// A node name as 8 bytes (FNV-1a 64). 0 stands for "no node".
#[doc(hidden)]
pub const fn node_key(node: &str) -> u64 {
    let bytes = node.as_bytes();
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut i = 0;
    while i < bytes.len() {
        hash = (hash ^ bytes[i] as u64).wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    hash
}

/// The index of the sender `name` of node `node_name`, for C and C++; -1 when
/// none is declared, none is installed, or an argument is null or not UTF-8.
///
/// # Safety
/// Each non-null argument points at a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_node_datagram_lookup(
    node_name: *const c_char,
    name: *const c_char,
) -> i32 {
    if node_name.is_null() || name.is_null() {
        return -1;
    }
    // SAFETY: both are non-null, and NUL-terminated per this fn's contract.
    let (node_name, name) = unsafe { (CStr::from_ptr(node_name), CStr::from_ptr(name)) };
    match (node_name.to_str(), name.to_str()) {
        (Ok(node_name), Ok(name)) => TABLE
            .answer(TABLE.index_of(node_name, name), recording_run())
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1),
        _ => -1,
    }
}

/// Send `len` bytes at `ptr` through sender `index`, for C and C++: 0 sent,
/// 1 full (dropped and counted), 2 over `max_payload`, -1 any other failure.
///
/// # Safety
/// `ptr` points at `len` readable bytes. It may be null when `len` is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_node_datagram_send(index: i32, ptr: *const u8, len: usize) -> i8 {
    let Ok(index) = usize::try_from(index) else {
        return -1;
    };
    let bytes: &[u8] = if len == 0 {
        &[]
    } else if ptr.is_null() || len > isize::MAX as usize {
        return -1;
    } else {
        // SAFETY: non-null, `len` readable bytes per this fn's contract, and
        // within the size a slice may have.
        unsafe { core::slice::from_raw_parts(ptr, len) }
    };
    match TABLE.send(index, bytes) {
        Ok(()) => 0,
        Err(SendError::Full) => 1,
        Err(SendError::Oversize) => 2,
        Err(SendError::Io) => -1,
    }
}

// The metadata probe constructs components without booting an image, so no
// table is installed. A component that treats a missing sender as an error must
// still register there, or the image cannot be built.
/// The sender a recording run with no installed table answers for any name. It
/// opens and sends nothing.
const STAND_IN: usize = MAX_DATAGRAM_SENDERS;

/// Is this process a recording run? Always `false` without
/// `registration-observer`, where nothing records.
#[inline]
fn recording_run() -> bool {
    #[cfg(feature = "registration-observer")]
    {
        crate::executor::registration_observer::recording_run()
    }
    #[cfg(not(feature = "registration-observer"))]
    {
        false
    }
}

// ---------------------------------------------------------------------------
// The table
// ---------------------------------------------------------------------------

const EMPTY: u8 = 0;
const INSTALLING: u8 = 1;
const READY: u8 = 2;

/// Storage for a platform socket or endpoint: the size and alignment every
/// port's fits (`nros_platform::NET_SOCKET_SIZE` and `NET_ENDPOINT_SIZE`).
#[repr(C, align(8))]
struct Opaque([u8; 64]);

struct Slot {
    socket: UnsafeCell<Opaque>,
    endpoint: UnsafeCell<Opaque>,
    dropped_full: AtomicU32,
}

impl Slot {
    const fn new() -> Self {
        Self {
            socket: UnsafeCell::new(Opaque([0; 64])),
            endpoint: UnsafeCell::new(Opaque([0; 64])),
            dropped_full: AtomicU32::new(0),
        }
    }
}

#[derive(Clone, Copy)]
struct Installed {
    rows: &'static [DatagramSenderRow],
    ops: DatagramUdpOps,
}

/// Written by the one install that moved `state` from `EMPTY` to `INSTALLING`,
/// and read-only from the moment it stores `READY`.
struct SenderTable {
    state: AtomicU8,
    /// `None` is all zero bits, which keeps the static table in `.bss`.
    installed: UnsafeCell<Option<Installed>>,
    slots: [Slot; MAX_DATAGRAM_SENDERS],
}

// SAFETY: `installed` and the slots' storage are written only between the
// `EMPTY -> INSTALLING` exchange, which one caller wins, and the `Release`
// store of `READY`. Readers touch them only after an `Acquire` load of `READY`,
// and then only read; the counters are atomic. The platform's `try_send` takes
// the socket and endpoint as `const`, and a datagram socket takes concurrent
// sends.
unsafe impl Sync for SenderTable {}

static TABLE: SenderTable = SenderTable::new();

impl SenderTable {
    const fn new() -> Self {
        Self {
            state: AtomicU8::new(EMPTY),
            installed: UnsafeCell::new(None),
            slots: [const { Slot::new() }; MAX_DATAGRAM_SENDERS],
        }
    }

    fn install(
        &self,
        rows: &'static [DatagramSenderRow],
        ops: DatagramUdpOps,
    ) -> Result<(), DatagramBootError> {
        self.state
            .compare_exchange(EMPTY, INSTALLING, Ordering::Acquire, Ordering::Relaxed)
            .map_err(|_| DatagramBootError::AlreadyInstalled)?;
        let opened = self.open_all(rows, &ops);
        if opened.is_ok() {
            // SAFETY: this caller holds `INSTALLING`, so nothing else reads or
            // writes `installed`.
            unsafe {
                *self.installed.get() = Some(Installed { rows, ops });
            }
        }
        let state = if opened.is_ok() { READY } else { EMPTY };
        self.state.store(state, Ordering::Release);
        opened
    }

    fn open_all(
        &self,
        rows: &'static [DatagramSenderRow],
        ops: &DatagramUdpOps,
    ) -> Result<(), DatagramBootError> {
        if rows.len() > self.slots.len() {
            return Err(DatagramBootError::TooMany { count: rows.len() });
        }
        if let Some(first) = rows.first()
            && !ops.try_send_supported()
        {
            return Err(DatagramBootError::Unsupported {
                node: first.node,
                sender: first.name,
            });
        }
        for (opened, (row, slot)) in rows.iter().zip(&self.slots).enumerate() {
            if let Err(e) = open_one(ops, row, slot) {
                for slot in &self.slots[..opened] {
                    // SAFETY: `open_one` opened this socket and endpoint.
                    unsafe {
                        (ops.close)(slot.socket.get().cast());
                        (ops.free_endpoint)(slot.endpoint.get().cast());
                    }
                }
                return Err(e);
            }
        }
        Ok(())
    }

    fn installed(&self) -> Option<Installed> {
        if self.state.load(Ordering::Acquire) != READY {
            return None;
        }
        // SAFETY: `READY` was stored after the last write, and nothing writes
        // again.
        unsafe { *self.installed.get() }
    }

    fn index_of(&self, node: &str, name: &str) -> Option<usize> {
        self.installed()?
            .rows
            .iter()
            .position(|row| row.node == node && row.name == name)
    }

    fn index_of_node_key(&self, key: u64, name: &str) -> Option<usize> {
        self.installed()?
            .rows
            .iter()
            .position(|row| row.name == name && node_key(row.node) == key)
    }

    /// What a lookup answers, given what the table held.
    fn answer(&self, found: Option<usize>, recording: bool) -> Option<usize> {
        // A recording run with a table (a census of a booted image) knows
        // what is declared, and answers as a real boot does.
        found.or_else(|| (recording && self.installed().is_none()).then_some(STAND_IN))
    }

    fn send(&self, index: usize, bytes: &[u8]) -> Result<(), SendError> {
        if index == STAND_IN && recording_run() {
            return Ok(());
        }
        let installed = self.installed().ok_or(SendError::Io)?;
        let (Some(row), Some(slot)) = (installed.rows.get(index), self.slots.get(index)) else {
            return Err(SendError::Io);
        };
        if bytes.len() > row.max_payload as usize {
            return Err(SendError::Oversize);
        }
        // SAFETY: the slot's socket and endpoint were opened at install, and
        // `bytes` is a live slice.
        let code = unsafe {
            (installed.ops.try_send)(
                slot.socket.get().cast_const().cast(),
                bytes.as_ptr(),
                bytes.len(),
                slot.endpoint.get().cast_const().cast(),
            )
        };
        match UdpTrySend::from_code(code) {
            UdpTrySend::Sent => Ok(()),
            UdpTrySend::Full => {
                // The closure always returns `Some`, so this cannot fail.
                let _ = slot
                    .dropped_full
                    .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                        Some(n.saturating_add(1))
                    });
                Err(SendError::Full)
            }
            UdpTrySend::Unsupported | UdpTrySend::Error => Err(SendError::Io),
        }
    }

    fn dropped_full(&self, index: usize) -> u32 {
        self.slots
            .get(index)
            .map_or(0, |slot| slot.dropped_full.load(Ordering::Relaxed))
    }
}

/// Resolve `row`'s destination and open its socket into `slot`. On an error
/// the slot holds nothing.
fn open_one(
    ops: &DatagramUdpOps,
    row: &DatagramSenderRow,
    slot: &Slot,
) -> Result<(), DatagramBootError> {
    let (node, sender) = (row.node, row.name);
    let refused = DatagramBootError::Endpoint { node, sender };
    let [a, b, c, d] = row.address;
    // "255.255.255.255\0" and "65535\0", the longest of each.
    let mut address = heapless::String::<16>::new();
    let mut port = heapless::String::<6>::new();
    write!(address, "{a}.{b}.{c}.{d}\0").map_err(|_| refused)?;
    write!(port, "{}\0", row.port).map_err(|_| refused)?;

    let endpoint: *mut c_void = slot.endpoint.get().cast();
    // SAFETY: the slot's storage fits any port's endpoint and socket, and
    // both strings are NUL-terminated.
    unsafe {
        if (ops.create_endpoint)(endpoint, address.as_ptr(), port.as_ptr()) < 0 {
            return Err(refused);
        }
        // Timeout 0: the socket never waits.
        if (ops.open)(slot.socket.get().cast(), endpoint, 0) < 0 {
            (ops.free_endpoint)(endpoint);
            return Err(DatagramBootError::Open { node, sender });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::{cell::Cell, ffi::c_void};
    use nros_platform_api::{PlatformUdp, UdpTrySend};

    std::thread_local! {
        static SENDS: Cell<usize> = const { Cell::new(0) };
        static OUTCOME: Cell<UdpTrySend> = const { Cell::new(UdpTrySend::Sent) };
        static SUPPORTED: Cell<bool> = const { Cell::new(true) };
        static OPENS: Cell<usize> = const { Cell::new(0) };
        static CLOSES: Cell<usize> = const { Cell::new(0) };
        static ENDPOINTS: Cell<usize> = const { Cell::new(0) };
        static FREES: Cell<usize> = const { Cell::new(0) };
        static FAIL_OPEN_AT: Cell<usize> = const { Cell::new(usize::MAX) };
        static FAIL_ENDPOINT: Cell<bool> = const { Cell::new(false) };
        static TARGET: core::cell::RefCell<std::string::String> =
            const { core::cell::RefCell::new(std::string::String::new()) };
    }

    struct Fake;

    impl PlatformUdp for Fake {
        fn create_endpoint(_ep: *mut c_void, address: *const u8, port: *const u8) -> i8 {
            if FAIL_ENDPOINT.get() {
                return -1;
            }
            // SAFETY: the table passes NUL-terminated strings.
            let text = |p: *const u8| unsafe { core::ffi::CStr::from_ptr(p.cast()) };
            TARGET.with_borrow_mut(|t| {
                *t = std::format!(
                    "{}:{}",
                    text(address).to_str().unwrap(),
                    text(port).to_str().unwrap()
                );
            });
            ENDPOINTS.set(ENDPOINTS.get() + 1);
            0
        }
        fn free_endpoint(_ep: *mut c_void) {
            FREES.set(FREES.get() + 1);
        }
        fn open(_sock: *mut c_void, _ep: *const c_void, _timeout_ms: u32) -> i8 {
            if OPENS.get() == FAIL_OPEN_AT.get() {
                return -1;
            }
            OPENS.set(OPENS.get() + 1);
            0
        }
        fn close(_sock: *mut c_void) {
            CLOSES.set(CLOSES.get() + 1);
        }
        fn read(_: *const c_void, _: *mut u8, _: usize) -> usize {
            0
        }
        fn read_exact(_: *const c_void, _: *mut u8, _: usize) -> usize {
            0
        }
        fn send(_: *const c_void, _: *const u8, _: usize, _: *const c_void) -> usize {
            panic!("a datagram sender never uses the blocking send")
        }
        fn set_recv_timeout(_: *const c_void, _: u32) {}
        fn try_send_supported() -> bool {
            SUPPORTED.get()
        }
        fn try_send(_: *const c_void, _: &[u8], _: *const c_void) -> UdpTrySend {
            SENDS.set(SENDS.get() + 1);
            OUTCOME.get()
        }
    }

    const fn row(node: &'static str, name: &'static str) -> DatagramSenderRow {
        DatagramSenderRow {
            node,
            name,
            max_payload: 8,
            address: [192, 0, 2, 10],
            port: 30501,
        }
    }

    const FAKE: DatagramUdpOps = DatagramUdpOps::of::<Fake>();

    static ONE: [DatagramSenderRow; 1] = [row("gateway", "panel")];
    static TWO: [DatagramSenderRow; 2] = [row("gateway", "panel"), row("logger", "panel")];

    fn installed(rows: &'static [DatagramSenderRow]) -> SenderTable {
        let table = SenderTable::new();
        table.install(rows, FAKE).unwrap();
        table
    }

    #[test]
    fn install_opens_every_socket_at_the_stated_destination() {
        let _table = installed(&TWO);
        assert_eq!(OPENS.get(), 2);
        assert_eq!(TARGET.with_borrow(|t| t.clone()), "192.0.2.10:30501");
    }

    #[test]
    fn a_payload_at_the_bound_is_sent_and_one_over_reaches_no_platform_call() {
        let table = installed(&ONE);
        let i = table.index_of("gateway", "panel").unwrap();
        assert_eq!(table.send(i, &[0; 8]), Ok(()));
        assert_eq!(SENDS.get(), 1);
        assert_eq!(table.send(i, &[0; 9]), Err(SendError::Oversize));
        assert_eq!(SENDS.get(), 1);
    }

    #[test]
    fn full_is_counted_once_per_send_without_a_retry() {
        let table = installed(&TWO);
        OUTCOME.set(UdpTrySend::Full);
        assert_eq!(table.send(0, b"x"), Err(SendError::Full));
        assert_eq!(table.send(0, b"x"), Err(SendError::Full));
        assert_eq!(SENDS.get(), 2);
        assert_eq!(table.dropped_full(0), 2);
        assert_eq!(table.dropped_full(1), 0);
    }

    #[test]
    fn the_drop_count_saturates() {
        let table = installed(&ONE);
        table.slots[0]
            .dropped_full
            .store(u32::MAX, portable_atomic::Ordering::Relaxed);
        OUTCOME.set(UdpTrySend::Full);
        assert_eq!(table.send(0, b"x"), Err(SendError::Full));
        assert_eq!(table.dropped_full(0), u32::MAX);
    }

    #[test]
    fn every_other_failure_is_io_and_not_counted() {
        let table = installed(&ONE);
        for outcome in [UdpTrySend::Error, UdpTrySend::Unsupported] {
            OUTCOME.set(outcome);
            assert_eq!(table.send(0, b"x"), Err(SendError::Io));
        }
        assert_eq!(table.dropped_full(0), 0);
    }

    #[test]
    fn lookup_matches_node_and_name_and_opens_nothing() {
        let table = installed(&TWO);
        assert_eq!(table.index_of("logger", "panel"), Some(1));
        assert_eq!(
            table.index_of_node_key(node_key("logger"), "panel"),
            Some(1)
        );
        assert_eq!(table.index_of("gateway", "other"), None);
        assert_eq!(table.index_of("other", "panel"), None);
        assert_eq!(table.index_of_node_key(0, "panel"), None);
        assert_eq!(OPENS.get(), 2);
        assert_eq!(table.send(2, b"x"), Err(SendError::Io));
        assert_eq!(SENDS.get(), 0);
    }

    #[test]
    fn before_install_nothing_is_found_and_a_send_is_refused() {
        let table = SenderTable::new();
        assert_eq!(table.index_of("gateway", "panel"), None);
        assert_eq!(table.send(0, b"x"), Err(SendError::Io));
        assert_eq!(table.dropped_full(0), 0);
        assert_eq!(SENDS.get(), 0);
    }

    #[test]
    fn a_second_install_is_refused_and_the_first_table_stays() {
        let table = installed(&ONE);
        assert_eq!(
            table.install(&TWO, FAKE),
            Err(DatagramBootError::AlreadyInstalled)
        );
        assert_eq!(table.index_of("logger", "panel"), None);
        assert_eq!(table.index_of("gateway", "panel"), Some(0));
        assert_eq!(OPENS.get(), 1);
    }

    #[test]
    fn a_port_without_try_send_refuses_the_boot_and_opens_nothing() {
        SUPPORTED.set(false);
        let table = SenderTable::new();
        let err = table.install(&ONE, FAKE).unwrap_err();
        assert_eq!(
            err,
            DatagramBootError::Unsupported {
                node: "gateway",
                sender: "panel"
            }
        );
        assert!(std::format!("{err}").contains("panel"));
        assert_eq!((OPENS.get(), ENDPOINTS.get()), (0, 0));
        assert_eq!(table.index_of("gateway", "panel"), None);
    }

    #[test]
    fn an_empty_table_needs_no_platform_support() {
        SUPPORTED.set(false);
        assert_eq!(SenderTable::new().install(&[], FAKE), Ok(()));
    }

    #[test]
    fn a_failed_open_closes_what_was_opened_and_leaves_no_table() {
        FAIL_OPEN_AT.set(1);
        let table = SenderTable::new();
        assert_eq!(
            table.install(&TWO, FAKE),
            Err(DatagramBootError::Open {
                node: "logger",
                sender: "panel"
            })
        );
        assert_eq!((OPENS.get(), CLOSES.get()), (1, 1));
        assert_eq!((ENDPOINTS.get(), FREES.get()), (2, 2));
        assert_eq!(table.index_of("gateway", "panel"), None);
        FAIL_OPEN_AT.set(usize::MAX);
        assert_eq!(table.install(&TWO, FAKE), Ok(()));
    }

    #[test]
    fn a_refused_endpoint_names_the_sender() {
        FAIL_ENDPOINT.set(true);
        assert_eq!(
            SenderTable::new().install(&ONE, FAKE),
            Err(DatagramBootError::Endpoint {
                node: "gateway",
                sender: "panel"
            })
        );
        assert_eq!(OPENS.get(), 0);
    }

    #[test]
    fn more_senders_than_the_table_holds_is_refused() {
        static MANY: [DatagramSenderRow; MAX_DATAGRAM_SENDERS + 1] =
            [row("gateway", "panel"); MAX_DATAGRAM_SENDERS + 1];
        assert_eq!(
            SenderTable::new().install(&MANY, FAKE),
            Err(DatagramBootError::TooMany {
                count: MAX_DATAGRAM_SENDERS + 1
            })
        );
        assert_eq!(OPENS.get(), 0);
    }

    fn receiver() -> (std::net::UdpSocket, u16) {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let port = socket.local_addr().unwrap().port();
        (socket, port)
    }

    fn loopback_rows(port: u16) -> &'static [DatagramSenderRow] {
        std::vec![DatagramSenderRow {
            node: "gateway",
            name: "panel",
            max_payload: 8,
            address: [127, 0, 0, 1],
            port,
        }]
        .leak()
    }

    fn received(socket: &std::net::UdpSocket) -> std::vec::Vec<u8> {
        let mut buf = [0u8; 64];
        let n = socket.recv(&mut buf).unwrap();
        buf[..n].to_vec()
    }

    #[test]
    fn a_recording_run_with_no_table_answers_the_stand_in() {
        let table = SenderTable::new();
        assert_eq!(table.answer(None, false), None);
        assert_eq!(table.answer(None, true), Some(STAND_IN));
    }

    #[test]
    fn a_recording_run_with_a_table_answers_only_what_is_declared() {
        let table = installed(&ONE);
        let find = |name| table.index_of("gateway", name);
        assert_eq!(table.answer(find("panel"), true), Some(0));
        assert_eq!(table.answer(find("undeclared"), true), None);
        assert_eq!(table.answer(find("undeclared"), false), None);
    }

    /// The global table over the host's C port: the Rust handle and the
    /// C-callable layer. The one test that installs globally.
    #[cfg(unix)]
    #[test]
    fn the_installed_table_sends_to_a_host_socket() {
        let (socket, port) = receiver();
        let look = |node: &core::ffi::CStr, name: &core::ffi::CStr| {
            // SAFETY: both are NUL-terminated.
            unsafe { nros_node_datagram_lookup(node.as_ptr(), name.as_ptr()) }
        };
        let send = |index: i32, bytes: &[u8]| {
            // SAFETY: `bytes` is a live slice.
            unsafe { nros_node_datagram_send(index, bytes.as_ptr(), bytes.len()) }
        };

        assert!(datagram_sender("gateway", "panel").is_none());
        assert_eq!(look(c"gateway", c"panel"), -1);
        assert_eq!(send(0, b"x"), -1);

        let rows = loopback_rows(port);
        install_datagram_senders(rows, DatagramUdpOps::PLATFORM).unwrap();

        let tx = datagram_sender("gateway", "panel").unwrap();
        assert_eq!(tx.send(b"hello"), Ok(()));
        assert_eq!(received(&socket), b"hello");
        assert_eq!(tx.dropped_full(), 0);

        let index = look(c"gateway", c"panel");
        assert_eq!(index, 0);
        assert_eq!(send(index, b"from c"), 0);
        assert_eq!(received(&socket), b"from c");
        assert_eq!(send(index, &[0; 9]), 2);
        assert_eq!(send(-1, b"x"), -1);
        assert_eq!(send(1, b"x"), -1);
        assert_eq!(look(c"gateway", c"other"), -1);
        // SAFETY: a null name is answered, not read; a null buffer is allowed
        // only with length 0.
        unsafe {
            assert_eq!(
                nros_node_datagram_lookup(core::ptr::null(), c"panel".as_ptr()),
                -1
            );
            assert_eq!(nros_node_datagram_send(index, core::ptr::null(), 3), -1);
            assert_eq!(nros_node_datagram_send(index, core::ptr::null(), 0), 0);
        }
        assert_eq!(received(&socket), b"");

        assert_eq!(
            install_datagram_senders(rows, DatagramUdpOps::PLATFORM),
            Err(DatagramBootError::AlreadyInstalled)
        );
    }
}

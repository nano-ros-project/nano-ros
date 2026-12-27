//! The trace ring's install opens the capture file on a POSIX host, for a
//! binary that reaches no board boot funnel.
//!
//! A host test binary, or any program that opens an executor without
//! `nros::main!` or a board's `run*` entry, never called the Linux board's
//! capture start, so its ring filled and nothing reached `NROS_TRACE_OUT`.
//! This binary is that program: it links the POSIX port (this crate's
//! dev-dependency), installs the ring the way `Executor::assemble` does, and
//! records ten events. The drain thread must have written all ten within a few
//! flush periods, after the capture file's header.

// GitHub #7963.

use nros_node::executor::trace_ring::{
    DUMP_HEADER_BYTES, DUMP_MAGIC, install_default, nros_trace_ring_sink,
};
use std::time::{Duration, Instant};

/// An application marker id (the application owns 1..=15).
const MARKER: u32 = 3;
const EVENTS: u32 = 10;
/// Bytes of one streamed entry: marker id, arg, timestamp.
const ENTRY_BYTES: usize = 16;

#[test]
fn installing_the_ring_streams_it_to_nros_trace_out() {
    let dir = std::env::temp_dir().join(format!("nros-trace-install-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create the capture directory");
    let file = dir.join("capture.trace");
    let _ = std::fs::remove_file(&file);
    // SAFETY: the only test in this binary, before any thread of ours starts.
    unsafe { std::env::set_var("NROS_TRACE_OUT", &file) };

    install_default();
    for tick in 1..=EVENTS {
        // SAFETY: the sink's contract is only that it is re-entrant.
        unsafe { nros_trace_ring_sink(MARKER, tick) };
    }

    // The drain thread flushes every 100 ms; give it ample time on a loaded
    // host, and stop as soon as every event is on disk.
    let deadline = Instant::now() + Duration::from_secs(10);
    let found = loop {
        let bytes = std::fs::read(&file).unwrap_or_default();
        let found = markers(&bytes);
        if found.len() >= EVENTS as usize || Instant::now() > deadline {
            break (bytes, found);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let (bytes, args) = found;
    assert!(
        file.exists(),
        "installing the ring created no capture at {}",
        file.display()
    );
    assert_eq!(
        &bytes[..DUMP_MAGIC.len().min(bytes.len())],
        &DUMP_MAGIC,
        "the capture does not start with the header's magic: {} bytes",
        bytes.len()
    );
    assert_eq!(
        args,
        (1..=EVENTS).collect::<Vec<_>>(),
        "the capture holds markers {args:?}, want 1..={EVENTS} in order"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The args of every `MARKER` entry after the header, in file order.
fn markers(bytes: &[u8]) -> Vec<u32> {
    if bytes.len() < DUMP_HEADER_BYTES {
        return Vec::new();
    }
    bytes[DUMP_HEADER_BYTES..]
        .chunks_exact(ENTRY_BYTES)
        .filter_map(|e| {
            let id = u32::from_le_bytes(e[0..4].try_into().unwrap());
            let arg = u32::from_le_bytes(e[4..8].try_into().unwrap());
            (id == MARKER).then_some(arg)
        })
        .collect()
}

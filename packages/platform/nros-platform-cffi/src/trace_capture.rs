//! The trace ring's capture file on a POSIX host image.
//!
//! The POSIX port owns the file and the drain thread
//! (`nros-platform-posix/src/trace_capture.c`). The trace ring's default install
//! calls [`start`], so every hosted image gets the capture, whatever its
//! language and whether or not it boots through a board funnel. On a build
//! without the POSIX port, [`start`] does nothing and the ring is only a RAM
//! recorder, read by the board's own capture (FreeRTOS on POSIX, a QEMU
//! guest's semihosting) or from memory.

// GitHub #7963.

use core::ffi::c_void;

/// The ring's streamed drain, `nros_trace_ring_stream_drain`'s shape: drain
/// through `write(ctx, data, len)`, and answer `u32::MAX` when another caller
/// is draining right now.
pub type DrainFn = unsafe extern "C" fn(
    write: unsafe extern "C" fn(ctx: *mut c_void, data: *const u8, len: u32),
    ctx: *mut c_void,
) -> u32;

#[cfg(feature = "posix-c-port")]
unsafe extern "C" {
    fn nros_posix_trace_capture_start(path: *const u8, len: usize, drain: DrainFn) -> i32;
}

/// Stream the ring to the file `path` through `drain`, from a drain thread and
/// at the process's exit. Idempotent. `true` when the capture is running.
pub fn start(path: &str, drain: DrainFn) -> bool {
    #[cfg(feature = "posix-c-port")]
    {
        // SAFETY: `path` is read for `len` bytes during the call and copied;
        // `drain` is a valid function pointer that lives for the process.
        unsafe { nros_posix_trace_capture_start(path.as_ptr(), path.len(), drain) > 0 }
    }
    #[cfg(not(feature = "posix-c-port"))]
    {
        let _ = (path, drain);
        false
    }
}

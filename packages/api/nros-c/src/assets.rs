// GitHub #8284 (RFC-0163 D4).
//! The C ABI over the image's bundled asset store,
//! declared in `<nros/assets.h>` and left out of the generated `rclc` header,
//! as the device hook and the owned slots are.
//!
//! The store is a TU the build generates (`nros dev codegen asset-store`): a
//! sorted entry table, a blob, and a table of open-file slots sized for the
//! image. Every function takes the store by pointer, so this code references
//! no symbol of its own: an image with no store links none of it in.
//!
//! Errors are negative `errno` values (`-ENOENT`, `-EMFILE`, ...). The first
//! `-ENOENT` for a path logs one `nros_log` error naming it; a miss is never
//! an empty file.

use core::{
    ffi::{c_char, c_int, c_void},
    sync::atomic::{AtomicU32, Ordering},
};

use nros_assets::{Error, Files, Slot, Store, Table};

/// One bundled file: its path relative to the image's prefix
/// (`share/<pkg>/...`), and where its bytes lie in the blob.
#[repr(C)]
#[allow(non_camel_case_types)]
pub struct nros_asset_entry_t {
    pub path: *const c_char,
    pub path_len: u32,
    pub offset: u32,
    pub len: u32,
}

/// One open-file slot. Zero-initialised is free.
#[allow(non_camel_case_types)]
pub type nros_asset_slot_t = Slot;

/// The store. `struct_size` is `sizeof(nros_asset_store_t)` as the generated
/// TU saw it, checked on every call so a header and a library that disagree
/// on the layout refuse instead of misreading it.
#[repr(C)]
#[allow(non_camel_case_types)]
pub struct nros_asset_store_t {
    pub struct_size: u32,
    pub entry_count: u32,
    pub entries: *const nros_asset_entry_t,
    pub blob: *const u8,
    pub blob_len: u32,
    pub slot_count: u32,
    pub slots: *const nros_asset_slot_t,
}

struct Raw<'a>(&'a [nros_asset_entry_t], &'a [u8]);

impl Table for Raw<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn path(&self, i: usize) -> &[u8] {
        let e = &self.0[i];
        // SAFETY: the generated TU's entry names `path_len` bytes of a
        // static string; `view` checked the pointer is non-null.
        unsafe { core::slice::from_raw_parts(e.path.cast::<u8>(), e.path_len as usize) }
    }
    fn data(&self, i: usize) -> &[u8] {
        let e = &self.0[i];
        let (start, end) = (e.offset as usize, e.offset as usize + e.len as usize);
        self.1.get(start..end).unwrap_or(&[])
    }
}

/// `-EINVAL`: the store pointer is null or its layout disagrees.
const EINVAL: i64 = -22;

/// The store's tables as slices, or `None` for a null or mismatched store.
///
/// # Safety
/// `store` is null or points to a store the generated TU defines.
unsafe fn view<'a>(store: *const nros_asset_store_t) -> Option<(Raw<'a>, &'a [Slot])> {
    // SAFETY: the caller's contract.
    let s = unsafe { store.as_ref()? };
    if s.struct_size as usize != core::mem::size_of::<nros_asset_store_t>() {
        return None;
    }
    let entries = if s.entry_count == 0 || s.entries.is_null() {
        &[][..]
    } else {
        // SAFETY: the generated TU sizes the array by `entry_count`.
        unsafe { core::slice::from_raw_parts(s.entries, s.entry_count as usize) }
    };
    if entries.iter().any(|e| e.path.is_null()) {
        return None;
    }
    let blob = if s.blob_len == 0 || s.blob.is_null() {
        &[][..]
    } else {
        // SAFETY: as above, by `blob_len`.
        unsafe { core::slice::from_raw_parts(s.blob, s.blob_len as usize) }
    };
    let slots = if s.slot_count == 0 || s.slots.is_null() {
        &[][..]
    } else {
        // SAFETY: as above, by `slot_count`; the slots are atomics, shared.
        unsafe { core::slice::from_raw_parts(s.slots, s.slot_count as usize) }
    };
    Some((Raw(entries, blob), slots))
}

/// # Safety
/// `p` is null or a NUL-terminated string.
unsafe fn c_bytes<'a>(p: *const c_char) -> Option<&'a [u8]> {
    if p.is_null() {
        return None;
    }
    // SAFETY: the caller's contract.
    Some(unsafe { core::ffi::CStr::from_ptr(p) }.to_bytes())
}

fn err(e: Error) -> i64 {
    -i64::from(e.errno())
}

/// The last few paths a miss was logged for, as FNV-1a hashes, so a file
/// polled in a loop logs once. Best effort: a collision or an eviction logs
/// again, which is the safe direction.
static LOGGED: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
static LOGGED_NEXT: AtomicU32 = AtomicU32::new(0);

fn log_miss(path: &[u8]) {
    let h = path.iter().fold(0x811c_9dc5u32, |h, &b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    }) | 1;
    if LOGGED.iter().any(|s| s.load(Ordering::Relaxed) == h) {
        return;
    }
    let k = LOGGED_NEXT.fetch_add(1, Ordering::Relaxed) as usize % LOGGED.len();
    LOGGED[k].store(h, Ordering::Relaxed);
    let shown = core::str::from_utf8(path).unwrap_or("<non-UTF-8 path>");
    nros_log::log_error!(
        nros_log::get_logger("nros-assets"),
        "asset not bundled: {} (its package installs no such file to share/, or the image's \
         [image.<id>.assets] leaves it out)",
        shown
    );
}

/// Open the bundled file at `path` (relative to the prefix). Returns a
/// descriptor `>= 0`, or `-ENOENT`, `-EISDIR`, `-EMFILE` or `-EINVAL`.
///
/// # Safety
/// `store` is null or the generated store; `path` is null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_assets_open(
    store: *const nros_asset_store_t,
    path: *const c_char,
) -> c_int {
    // SAFETY: the caller's contract.
    let (Some((raw, slots)), Some(path)) = (unsafe { view(store) }, unsafe { c_bytes(path) })
    else {
        return EINVAL as c_int;
    };
    match Files::new(Store::new(&raw), slots).open(path) {
        Ok(fd) => fd as c_int,
        Err(e) => {
            if e == Error::NotFound {
                log_miss(path);
            }
            err(e) as c_int
        }
    }
}

/// Read up to `n` bytes into `buf`. Returns the count (0 at the end), or a
/// negative `errno`.
///
/// # Safety
/// `store` as for [`nros_assets_open`]; `buf` has room for `n` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_assets_read(
    store: *const nros_asset_store_t,
    fd: c_int,
    buf: *mut c_void,
    n: usize,
) -> isize {
    // SAFETY: the caller's contract.
    let Some((raw, slots)) = (unsafe { view(store) }) else {
        return EINVAL as isize;
    };
    if fd < 0 || (buf.is_null() && n > 0) {
        return err(if fd < 0 {
            Error::BadDescriptor
        } else {
            Error::Invalid
        }) as isize;
    }
    let out: &mut [u8] = if n == 0 {
        &mut []
    } else {
        // SAFETY: the caller's contract.
        unsafe { core::slice::from_raw_parts_mut(buf.cast::<u8>(), n) }
    };
    match Files::new(Store::new(&raw), slots).read(fd as usize, out) {
        Ok(k) => k as isize,
        Err(e) => err(e) as isize,
    }
}

/// Move the position as `lseek` does (`whence` 0/1/2). Returns the new
/// position, or a negative `errno`.
///
/// # Safety
/// `store` as for [`nros_assets_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_assets_lseek(
    store: *const nros_asset_store_t,
    fd: c_int,
    offset: i64,
    whence: c_int,
) -> i64 {
    // SAFETY: the caller's contract.
    let Some((raw, slots)) = (unsafe { view(store) }) else {
        return EINVAL;
    };
    if fd < 0 {
        return err(Error::BadDescriptor);
    }
    match Files::new(Store::new(&raw), slots).seek(fd as usize, offset, whence) {
        Ok(p) => p as i64,
        Err(e) => err(e),
    }
}

/// The open file's size in bytes, or a negative `errno`.
///
/// # Safety
/// `store` as for [`nros_assets_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_assets_size(store: *const nros_asset_store_t, fd: c_int) -> i64 {
    // SAFETY: the caller's contract.
    let Some((raw, slots)) = (unsafe { view(store) }) else {
        return EINVAL;
    };
    if fd < 0 {
        return err(Error::BadDescriptor);
    }
    match Files::new(Store::new(&raw), slots).size(fd as usize) {
        Ok(n) => n as i64,
        Err(e) => err(e),
    }
}

/// Close the file. Returns 0, or a negative `errno`.
///
/// # Safety
/// `store` as for [`nros_assets_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_assets_close(store: *const nros_asset_store_t, fd: c_int) -> c_int {
    // SAFETY: the caller's contract.
    let Some((raw, slots)) = (unsafe { view(store) }) else {
        return EINVAL as c_int;
    };
    if fd < 0 {
        return err(Error::BadDescriptor) as c_int;
    }
    match Files::new(Store::new(&raw), slots).close(fd as usize) {
        Ok(()) => 0,
        Err(e) => err(e) as c_int,
    }
}

/// 1 if `path` is a directory of the store, 0 if not, or `-EINVAL`.
///
/// # Safety
/// As for [`nros_assets_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_assets_is_dir(
    store: *const nros_asset_store_t,
    path: *const c_char,
) -> c_int {
    // SAFETY: the caller's contract.
    let (Some((raw, _)), Some(path)) = (unsafe { view(store) }, unsafe { c_bytes(path) }) else {
        return EINVAL as c_int;
    };
    c_int::from(Store::new(&raw).is_dir(path))
}

/// The next child of directory `dir` after `*cursor` (start at 0). Writes its
/// name (not NUL-terminated) to `*name`/`*name_len` and returns 1, or returns
/// 0 at the end, or `-EINVAL`.
///
/// # Safety
/// As for [`nros_assets_open`]; `cursor`, `name` and `name_len` are valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_assets_dir_next(
    store: *const nros_asset_store_t,
    dir: *const c_char,
    cursor: *mut usize,
    name: *mut *const c_char,
    name_len: *mut usize,
) -> c_int {
    // SAFETY: the caller's contract.
    let (Some((raw, _)), Some(dir)) = (unsafe { view(store) }, unsafe { c_bytes(dir) }) else {
        return EINVAL as c_int;
    };
    if cursor.is_null() || name.is_null() || name_len.is_null() {
        return EINVAL as c_int;
    }
    let raw: &Raw<'_> = &raw;
    // SAFETY: checked non-null; the caller's contract.
    let cur = unsafe { &mut *cursor };
    match Store::new(raw).next_child(dir, cur) {
        Some(n) => {
            // SAFETY: checked non-null. The name borrows the static table.
            unsafe {
                *name = n.as_ptr().cast::<c_char>();
                *name_len = n.len();
            }
            1
        }
        None => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATHS: [&str; 3] = [
        "share/p/a.yaml\0",
        "share/p/sub/b.yaml\0",
        "share/q/package.xml\0",
    ];
    const BLOB: &[u8] = b"rate: 1\nx<package/>";

    fn entries() -> [nros_asset_entry_t; 3] {
        let lens = [(0u32, 8u32), (8, 1), (9, 10)];
        core::array::from_fn(|i| nros_asset_entry_t {
            path: PATHS[i].as_ptr().cast(),
            path_len: (PATHS[i].len() - 1) as u32,
            offset: lens[i].0,
            len: lens[i].1,
        })
    }

    fn store<'a>(e: &'a [nros_asset_entry_t], slots: &'a [Slot]) -> nros_asset_store_t {
        nros_asset_store_t {
            struct_size: core::mem::size_of::<nros_asset_store_t>() as u32,
            entry_count: e.len() as u32,
            entries: e.as_ptr(),
            blob: BLOB.as_ptr(),
            blob_len: BLOB.len() as u32,
            slot_count: slots.len() as u32,
            slots: slots.as_ptr(),
        }
    }

    #[test]
    fn the_c_abi_reads_a_bundled_file_and_refuses_a_missing_one() {
        let e = entries();
        let slots = [Slot::new()];
        let s = store(&e, &slots);
        unsafe {
            let fd = nros_assets_open(&s, c"share/p/a.yaml".as_ptr());
            assert_eq!(fd, 0);
            assert_eq!(nros_assets_size(&s, fd), 8);
            let mut buf = [0u8; 16];
            assert_eq!(nros_assets_read(&s, fd, buf.as_mut_ptr().cast(), 16), 8);
            assert_eq!(&buf[..8], b"rate: 1\n");
            assert_eq!(nros_assets_read(&s, fd, buf.as_mut_ptr().cast(), 16), 0);
            // One slot: a second open is EMFILE until the first closes.
            assert_eq!(nros_assets_open(&s, c"share/q/package.xml".as_ptr()), -24);
            assert_eq!(nros_assets_close(&s, fd), 0);
            assert_eq!(nros_assets_open(&s, c"share/p/missing.yaml".as_ptr()), -2);
            assert_eq!(nros_assets_open(&s, c"share/p".as_ptr()), -21);
            assert_eq!(nros_assets_is_dir(&s, c"share/p/sub".as_ptr()), 1);
            assert_eq!(nros_assets_is_dir(&s, c"share/p/a.yaml".as_ptr()), 0);
        }
    }

    #[test]
    fn a_layout_mismatch_is_refused() {
        let e = entries();
        let slots = [Slot::new()];
        let mut s = store(&e, &slots);
        s.struct_size += 8;
        unsafe {
            assert_eq!(nros_assets_open(&s, c"share/p/a.yaml".as_ptr()), -22);
            assert_eq!(
                nros_assets_open(core::ptr::null(), c"share/p/a.yaml".as_ptr()),
                -22
            );
        }
    }

    #[test]
    fn the_c_abi_lists_a_directory() {
        let e = entries();
        let s = store(&e, &[]);
        let mut cursor = 0usize;
        let mut name: *const c_char = core::ptr::null();
        let mut len = 0usize;
        let mut got = [[0u8; 16]; 4];
        let mut k = 0;
        unsafe {
            while nros_assets_dir_next(&s, c"share".as_ptr(), &mut cursor, &mut name, &mut len) == 1
            {
                got[k][..len].copy_from_slice(core::slice::from_raw_parts(name.cast::<u8>(), len));
                k += 1;
            }
        }
        assert_eq!(k, 2);
        assert_eq!(&got[0][..1], b"p");
        assert_eq!(&got[1][..1], b"q");
    }
}

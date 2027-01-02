// GitHub #8284 (RFC-0163 D4).
//! The read-only asset store an image bundles.
//!
//! The build stages the files an image's packages install to `share/` and
//! generates one C translation unit holding them: a table of entries sorted
//! by path, each naming its bytes in one blob. This crate answers the
//! questions a file layer asks of that table:
//!
//! - [`Store::find`]: which entry is this path (binary search, no hashing);
//! - [`Store::is_dir`] and [`Store::next_child`]: a directory listing, which
//!   `ament_index_cpp::get_resources` and the platform adapters' `readdir`
//!   are built on;
//! - [`Files`]: `open`, `read`, `seek`, `size` and `close` over a fixed table
//!   of open-file slots the caller provides.
//!
//! Nothing allocates. A miss is always an error, never an empty file: there
//! is no fallback content anywhere in this crate, and a test pins that.
//!
//! Paths are relative to the image's install prefix, with `/` separators and
//! no leading `/`: `share/<pkg>/config/x.yaml`.

#![no_std]

use core::sync::atomic::{AtomicU32, Ordering};

/// The store's entries, however they are laid out. The C ABI implements it
/// over the generated TU's `nros_asset_entry_t` array; tests over slices.
///
/// Entries MUST be sorted by path, bytewise, with no duplicates. The build's
/// generator writes them that way; [`Store::new`] checks it in debug builds.
pub trait Table {
    /// The number of entries.
    fn len(&self) -> usize;
    /// Entry `i`'s path, relative to the prefix.
    fn path(&self, i: usize) -> &[u8];
    /// Entry `i`'s bytes.
    fn data(&self, i: usize) -> &[u8];
    /// Whether the table holds no entry.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A reason an operation failed. Each maps to the `errno` value a libc would
/// report for it ([`Error::errno`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// No bundled file or directory has this path.
    NotFound,
    /// The path is a directory, and a file was asked for.
    IsDirectory,
    /// Every open-file slot is in use.
    TooManyOpen,
    /// The descriptor names no open file.
    BadDescriptor,
    /// A seek before the start of the file, or an unknown `whence`.
    Invalid,
}

impl Error {
    /// The `errno` value a libc reports for this failure. The numbers are the
    /// ones newlib, picolibc, glibc, musl, Zephyr and NuttX share.
    #[must_use]
    pub const fn errno(self) -> i32 {
        match self {
            Error::NotFound => 2,      // ENOENT
            Error::BadDescriptor => 9, // EBADF
            Error::IsDirectory => 21,  // EISDIR
            Error::Invalid => 22,      // EINVAL
            Error::TooManyOpen => 24,  // EMFILE
        }
    }
}

/// A view of the store's table.
pub struct Store<'a, T: Table + ?Sized> {
    table: &'a T,
}

impl<'a, T: Table + ?Sized> Store<'a, T> {
    /// A view of `table`.
    pub fn new(table: &'a T) -> Self {
        debug_assert!(
            (1..table.len()).all(|i| table.path(i - 1) < table.path(i)),
            "asset table is not sorted by path, or holds a duplicate"
        );
        Store { table }
    }

    /// The table this view reads.
    pub fn table(&self) -> &'a T {
        self.table
    }

    /// The entry whose path is `path`, if one is bundled.
    pub fn find(&self, path: &[u8]) -> Option<usize> {
        let (mut lo, mut hi) = (0usize, self.table.len());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.table.path(mid).cmp(path) {
                core::cmp::Ordering::Equal => return Some(mid),
                core::cmp::Ordering::Less => lo = mid + 1,
                core::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }

    /// The first entry whose path is not less than `key`.
    fn lower_bound(&self, key: &[u8]) -> usize {
        let (mut lo, mut hi) = (0usize, self.table.len());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.table.path(mid) < key {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// Whether `dir` is a directory of the store: some bundled path lies
    /// below it. The empty path is the prefix itself, a directory whenever
    /// anything is bundled.
    pub fn is_dir(&self, dir: &[u8]) -> bool {
        let dir = trim_slash(dir);
        if dir.is_empty() {
            return !self.table.is_empty();
        }
        let i = self.lower_bound(dir);
        // The first path at or after `dir` is `dir` itself (a file), a path
        // below `dir/`, or something else; a path below `dir/` sorts after
        // `dir` and before every other path sharing `dir` as a prefix only
        // when no `dir<c>` with `c < '/'` intervenes, so scan that short run.
        let mut j = i;
        while j < self.table.len() {
            let p = self.table.path(j);
            if !p.starts_with(dir) {
                return false;
            }
            if p.get(dir.len()) == Some(&b'/') {
                return true;
            }
            j += 1;
        }
        false
    }

    /// The next child of directory `dir` after `*cursor`, as its name (one
    /// path component), advancing `*cursor` past it. Start with `*cursor` set
    /// to 0; `None` is the end. A subdirectory is reported once, however many
    /// files lie below it. Children come in the table's (bytewise) order.
    pub fn next_child(&self, dir: &[u8], cursor: &mut usize) -> Option<&'a [u8]> {
        let dir = trim_slash(dir);
        let table = self.table;
        let n = table.len();
        // The part of entry `k`'s path below `dir/`, if it lies below it.
        let below = |k: usize| -> Option<&'a [u8]> {
            let p = table.path(k);
            if dir.is_empty() {
                Some(p)
            } else if p.len() > dir.len() && p.starts_with(dir) && p[dir.len()] == b'/' {
                Some(&p[dir.len() + 1..])
            } else {
                None
            }
        };
        let mut i = if *cursor == 0 {
            self.lower_bound(dir)
        } else {
            *cursor
        };
        // Every path starting with `dir` is contiguous from `lower_bound`; a
        // path starting with `dir` but not `dir/` (`dir` itself, or a sibling
        // `dir-x` sorting before `dir/`) is skipped.
        while i < n && table.path(i).starts_with(dir) {
            let Some(rest) = below(i) else {
                i += 1;
                continue;
            };
            let name_len = rest.iter().position(|&b| b == b'/').unwrap_or(rest.len());
            let name = &rest[..name_len];
            // The entries below `<dir>/<name>/` share that prefix, so they
            // are contiguous: skip them.
            i += 1;
            while i < n {
                match below(i) {
                    Some(r) if r.len() > name_len && r.starts_with(name) && r[name_len] == b'/' => {
                        i += 1;
                    }
                    _ => break,
                }
            }
            *cursor = i;
            return Some(name);
        }
        *cursor = n.max(1);
        None
    }
}

fn trim_slash(p: &[u8]) -> &[u8] {
    let mut p = p;
    while let [b'/', rest @ ..] = p {
        p = rest;
    }
    while let [rest @ .., b'/'] = p {
        p = rest;
    }
    p
}

/// One open-file slot. All-zero is a free slot, so a table of them may live
/// in zero-initialised memory (`.bss`) with no constructor.
#[repr(C)]
#[derive(Debug, Default)]
pub struct Slot {
    /// The open entry's index plus one; 0 is a free slot.
    entry: AtomicU32,
    /// The read position, in bytes.
    pos: AtomicU32,
}

impl Slot {
    /// A free slot.
    #[must_use]
    pub const fn new() -> Slot {
        Slot {
            entry: AtomicU32::new(0),
            pos: AtomicU32::new(0),
        }
    }
}

/// `whence` for [`Files::seek`], with the POSIX values.
pub const SEEK_SET: i32 = 0;
/// See [`SEEK_SET`].
pub const SEEK_CUR: i32 = 1;
/// See [`SEEK_SET`].
pub const SEEK_END: i32 = 2;

/// Open files over a store, in a fixed table of slots. A descriptor is a
/// slot's index. Opening claims a slot atomically, so two threads never get
/// the same one; a single descriptor is not meant to be shared between
/// threads, as with a libc `FILE`.
pub struct Files<'a, T: Table + ?Sized> {
    store: Store<'a, T>,
    slots: &'a [Slot],
}

impl<'a, T: Table + ?Sized> Files<'a, T> {
    /// Open files over `store` in `slots`.
    pub fn new(store: Store<'a, T>, slots: &'a [Slot]) -> Self {
        Files { store, slots }
    }

    /// The store these files read.
    pub fn store(&self) -> &Store<'a, T> {
        &self.store
    }

    /// Open the bundled file at `path`. A directory is
    /// [`Error::IsDirectory`]; anything else not bundled is
    /// [`Error::NotFound`], never an empty file.
    pub fn open(&self, path: &[u8]) -> Result<usize, Error> {
        let path = trim_slash(path);
        let Some(entry) = self.store.find(path) else {
            return Err(if self.store.is_dir(path) {
                Error::IsDirectory
            } else {
                Error::NotFound
            });
        };
        let tag = u32::try_from(entry + 1).map_err(|_| Error::Invalid)?;
        for (fd, slot) in self.slots.iter().enumerate() {
            if slot
                .entry
                .compare_exchange(0, tag, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
            {
                slot.pos.store(0, Ordering::Relaxed);
                return Ok(fd);
            }
        }
        Err(Error::TooManyOpen)
    }

    fn entry(&self, fd: usize) -> Result<usize, Error> {
        let slot = self.slots.get(fd).ok_or(Error::BadDescriptor)?;
        match slot.entry.load(Ordering::Acquire) {
            0 => Err(Error::BadDescriptor),
            tag => Ok(tag as usize - 1),
        }
    }

    /// Read up to `buf.len()` bytes at the file's position, advancing it.
    /// `Ok(0)` is the end of the file.
    pub fn read(&self, fd: usize, buf: &mut [u8]) -> Result<usize, Error> {
        let data = self.store.table().data(self.entry(fd)?);
        let slot = &self.slots[fd];
        let pos = (slot.pos.load(Ordering::Relaxed) as usize).min(data.len());
        let n = buf.len().min(data.len() - pos);
        buf[..n].copy_from_slice(&data[pos..pos + n]);
        slot.pos.store((pos + n) as u32, Ordering::Relaxed);
        Ok(n)
    }

    /// Move the file's position, as `lseek` does, and return the new one. A
    /// position past the end is allowed and reads as the end.
    pub fn seek(&self, fd: usize, offset: i64, whence: i32) -> Result<u64, Error> {
        let len = self.store.table().data(self.entry(fd)?).len() as i64;
        let slot = &self.slots[fd];
        let base = match whence {
            SEEK_SET => 0,
            SEEK_CUR => i64::from(slot.pos.load(Ordering::Relaxed)),
            SEEK_END => len,
            _ => return Err(Error::Invalid),
        };
        let pos = base.checked_add(offset).ok_or(Error::Invalid)?;
        let pos = u32::try_from(pos).map_err(|_| Error::Invalid)?;
        slot.pos.store(pos, Ordering::Relaxed);
        Ok(u64::from(pos))
    }

    /// The open file's size in bytes.
    pub fn size(&self, fd: usize) -> Result<u64, Error> {
        Ok(self.store.table().data(self.entry(fd)?).len() as u64)
    }

    /// Close the file, freeing its slot.
    pub fn close(&self, fd: usize) -> Result<(), Error> {
        self.entry(fd)?;
        self.slots[fd].entry.store(0, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(&'static [(&'static str, &'static [u8])]);
    impl Table for Fixed {
        fn len(&self) -> usize {
            self.0.len()
        }
        fn path(&self, i: usize) -> &[u8] {
            self.0[i].0.as_bytes()
        }
        fn data(&self, i: usize) -> &[u8] {
            self.0[i].1
        }
    }

    // Sorted bytewise: '-' (0x2d) and '.' (0x2e) sort before '/' (0x2f), so
    // `share/a-b/...` and `share/a.txt` fall between `share/a` and
    // `share/a/...` entries would if `a` were a file. The listing must not be
    // fooled by them.
    const T: Fixed = Fixed(&[
        ("share/a-b/x", b"1"),
        ("share/a.txt", b"hello"),
        ("share/a/c/d.yaml", b"deep"),
        ("share/a/e.yaml", b"rate: 1\n"),
        ("share/ament_index/resource_index/m/pkg", b"content"),
        ("share/empty", b""),
    ]);

    fn names(store: &Store<'static, Fixed>, dir: &str) -> [Option<&'static str>; 8] {
        let mut out = [None; 8];
        let mut cursor = 0;
        let mut k = 0;
        while let Some(n) = store.next_child(dir.as_bytes(), &mut cursor) {
            out[k] = Some(core::str::from_utf8(n).unwrap());
            k += 1;
        }
        out
    }

    #[test]
    fn find_is_exact() {
        let s = Store::new(&T);
        assert_eq!(s.find(b"share/a/e.yaml"), Some(3));
        assert_eq!(s.find(b"share/a/e.yam"), None);
        assert_eq!(s.find(b"share/a"), None);
    }

    #[test]
    fn directories_are_the_prefixes_of_bundled_paths() {
        let s = Store::new(&T);
        assert!(s.is_dir(b""));
        assert!(s.is_dir(b"share"));
        assert!(s.is_dir(b"share/a"));
        assert!(s.is_dir(b"/share/a/"));
        assert!(s.is_dir(b"share/a/c"));
        assert!(!s.is_dir(b"share/a/e.yaml"));
        assert!(!s.is_dir(b"share/a.txt"));
        assert!(!s.is_dir(b"share/b"));
    }

    #[test]
    fn a_listing_reports_each_child_once_and_skips_lookalike_siblings() {
        let s = Store::new(&T);
        assert_eq!(
            names(&s, "share"),
            [
                Some("a-b"),
                Some("a.txt"),
                Some("a"),
                Some("ament_index"),
                Some("empty"),
                None,
                None,
                None
            ]
        );
        assert_eq!(
            names(&s, "share/a"),
            [
                Some("c"),
                Some("e.yaml"),
                None,
                None,
                None,
                None,
                None,
                None
            ]
        );
        assert_eq!(
            names(&s, "share/ament_index/resource_index/m"),
            [Some("pkg"), None, None, None, None, None, None, None]
        );
        assert_eq!(names(&s, "share/nope"), [None; 8]);
        assert_eq!(
            names(&s, ""),
            [Some("share"), None, None, None, None, None, None, None]
        );
    }

    #[test]
    fn open_read_seek_and_close() {
        let slots = [Slot::new(), Slot::new()];
        let f = Files::new(Store::new(&T), &slots);
        let fd = f.open(b"share/a/e.yaml").unwrap();
        assert_eq!(f.size(fd), Ok(8));
        let mut buf = [0u8; 4];
        assert_eq!(f.read(fd, &mut buf), Ok(4));
        assert_eq!(&buf, b"rate");
        assert_eq!(f.seek(fd, -2, SEEK_END), Ok(6));
        assert_eq!(f.read(fd, &mut buf), Ok(2));
        assert_eq!(&buf[..2], b"1\n");
        assert_eq!(f.read(fd, &mut buf), Ok(0));
        assert_eq!(f.seek(fd, 100, SEEK_SET), Ok(100));
        assert_eq!(f.read(fd, &mut buf), Ok(0));
        assert_eq!(f.seek(fd, -1, SEEK_SET), Err(Error::Invalid));
        assert_eq!(f.seek(fd, 0, 7), Err(Error::Invalid));
        assert_eq!(f.close(fd), Ok(()));
        assert_eq!(f.read(fd, &mut buf), Err(Error::BadDescriptor));
        assert_eq!(f.close(fd), Err(Error::BadDescriptor));
    }

    #[test]
    fn an_unbundled_path_is_not_found_never_an_empty_file() {
        let slots = [Slot::new()];
        let f = Files::new(Store::new(&T), &slots);
        assert_eq!(f.open(b"share/a/missing.yaml"), Err(Error::NotFound));
        assert_eq!(f.open(b"share/a/e.yaml.bak"), Err(Error::NotFound));
        assert_eq!(f.open(b""), Err(Error::IsDirectory));
        assert_eq!(f.open(b"share/a"), Err(Error::IsDirectory));
        assert_eq!(Error::NotFound.errno(), 2);
        // A file bundled empty IS empty: the distinction is the point.
        let fd = f.open(b"share/empty").unwrap();
        assert_eq!(f.size(fd), Ok(0));
        // No slot was consumed by the failed opens.
        f.close(fd).unwrap();
        assert!(f.open(b"share/a.txt").is_ok());
    }

    #[test]
    fn slots_run_out_loudly_and_are_reused() {
        let slots = [Slot::new(), Slot::new()];
        let f = Files::new(Store::new(&T), &slots);
        let a = f.open(b"share/a.txt").unwrap();
        let b = f.open(b"share/a.txt").unwrap();
        assert_ne!(a, b);
        assert_eq!(f.open(b"share/a.txt"), Err(Error::TooManyOpen));
        f.close(a).unwrap();
        assert_eq!(f.open(b"share/a/e.yaml"), Ok(a));
        // Each descriptor has its own position.
        let mut buf = [0u8; 5];
        assert_eq!(f.read(b, &mut buf), Ok(5));
        assert_eq!(&buf, b"hello");
    }

    #[test]
    fn an_empty_store_has_no_root() {
        const E: Fixed = Fixed(&[]);
        let s = Store::new(&E);
        assert!(!s.is_dir(b""));
        let mut c = 0;
        assert_eq!(s.next_child(b"", &mut c), None);
    }
}

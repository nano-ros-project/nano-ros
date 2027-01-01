//! Publish staging slots: where a publish serialises its message.
// GitHub #7888.
//! A publish used to stage the whole serialised message in a stack array the
//! size of the image's largest wire bound, on every task that publishes. Here
//! each publisher instead owns a slot in one `.bss`
//! region, [`TX_REGION`], sized by its own type's bound. The region's size
//! is the image's `tx_region_bytes`, stated by its sizing descriptor, so it is
//! linker-visible and `mem-report` attributes it.
//!
//! # One slot per (publisher, publishing task), and no slot lock
//!
//! A slot belongs to the level that registered its publisher. A publish from
//! that level's thread uses it with no lock. No two threads share it, so the
//! only lock a publish takes is the RMW's own. That is why the slot needs no
//! mutex: a slot mutex would be held across the RMW's session lock, which is
//! a nested section the response-time analysis cannot bound.
//!
//! A publish from any other thread uses the shared **overflow** slot under the
//! executor's lock (the port's recursive priority-inheriting mutex), taken
//! before the RMW's, in the order a pass takes them. Before the executor's
//! first pass nothing runs concurrently, so that use is reported at info and
//! counts against no profile. After it, the thread is one the image never
//! declared. That is a warning by default, and the image's
//! `rt-tx-overflow` lint can deny it.
//!
//! # Lock-free claim and release
//!
//! A slot is a header (its length, owning level and an `in_use` flag)
//! followed by its bytes. A claim first reuses a released slot that is large
//! enough, by a compare-and-swap of its `in_use` flag, and otherwise bumps
//! the region's high-water offset. A release is one store. So a publisher is
//! created and dropped without the executor, which a handle outliving its
//! executor borrow needs.

use core::{cell::UnsafeCell, ptr::NonNull};

// `portable_atomic`, as `level_liveness` uses: a claim is a compare-and-swap,
// which a core without one (thumbv6m) gets from the crate's fallback.
use portable_atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};

use super::{exec_lock::ExecLock, level_liveness::MAX_LEVELS};

/// Bytes of a slot header. Slot bytes start on the next 8-byte boundary.
const HEADER: usize = 8;

/// No level owns the slot: the overflow slot, and a slot claimed before any
/// level was set.
pub(crate) const NO_LEVEL: u8 = u8::MAX;

#[repr(C)]
struct SlotHeader {
    /// Usable bytes after the header. `0` until the claim that bumped it in
    /// wrote it; a reader that sees `0` takes it as too small.
    len: AtomicU32,
    owner: AtomicU8,
    in_use: AtomicBool,
    _pad: [u8; 2],
}

const _: () = assert!(core::mem::size_of::<SlotHeader>() == HEADER);

/// Why a slot could not be had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxSlotError {
    /// The region has no released slot this large and no room to bump one.
    /// `need` is the slot's bytes; `free` what the region has left.
    RegionExhausted { need: usize, free: usize },
}

/// A region of `N` bytes, 8-aligned, in `.bss`.
#[repr(C, align(8))]
pub struct Region<const N: usize>(UnsafeCell<[u8; N]>);

// SAFETY: the bytes are reached only through a claimed slot, which one thread
// owns between its claim and its release (module docs).
unsafe impl<const N: usize> Sync for Region<N> {}

impl<const N: usize> Region<N> {
    pub const fn new() -> Self {
        Self(UnsafeCell::new([0; N]))
    }

    const fn base(&self) -> *mut u8 {
        self.0.get().cast()
    }
}

impl<const N: usize> Default for Region<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// The staging pool over one region: the claim offset, the level table and
/// the executor's lock for the overflow slot.
pub struct Pool {
    base: *mut u8,
    cap: usize,
    used: AtomicUsize,
    /// The thread identity each level recorded when it opened, `0` while
    /// unset. Written once per level, read without a lock.
    level_thread: [AtomicUsize; MAX_LEVELS],
    /// Set once the image has more than one level, so a slot's owner may not
    /// be the publishing thread.
    multi: AtomicBool,
    /// Set at the executor's first pass: from then on a publish from an
    /// unrecorded thread can race a level.
    started: AtomicBool,
    lock_set: AtomicBool,
    lock: UnsafeCell<Option<ExecLock>>,
    /// The overflow slot's header offset plus one; `0` while none.
    overflow: AtomicUsize,
    /// Overflow publishes after the first pass.
    pub(crate) overflow_after_start: AtomicU32,
    /// Overflow publishes before it.
    pub(crate) overflow_before_start: AtomicU32,
    /// The image's `rt-tx-overflow` lint denies a publish from an undeclared
    /// thread after the first pass.
    deny_after_start: AtomicBool,
    warned: AtomicBool,
    /// The level registering entities now, as the image's executor last set
    /// it: the owner of a slot claimed where the executor is out of reach (a
    /// C or C++ publisher). One per image, as the pool is.
    registering: AtomicU8,
    /// The executor that first set [`registering`](Self::registering), by
    /// address; `0` while none has.
    registering_owner: AtomicUsize,
}

// SAFETY: `lock` is written once, before any second thread can reach the
// pool (`install_lock`'s contract), and only read after `lock_set`; every
// other field is atomic. `base` is the region's, which is `Sync`.
unsafe impl Sync for Pool {}
unsafe impl Send for Pool {}

/// A claimed slot. Holding one is what owns the slot's bytes; dropping it
/// releases them. Not `Clone`.
pub struct TxSlot {
    pool: &'static Pool,
    hdr: NonNull<SlotHeader>,
}

// SAFETY: the slot's bytes are touched only through `stage`, by the owning
// level's thread or under the executor's lock (module docs).
unsafe impl Send for TxSlot {}
unsafe impl Sync for TxSlot {}

impl core::fmt::Debug for TxSlot {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TxSlot")
            .field("len", &self.len())
            .field("owner", &self.owner())
            .finish()
    }
}

/// Why a publish could not be staged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageRefused {
    /// The publish needed the overflow slot and the image reserved none.
    NoOverflowSlot,
    /// A thread no level declared published after the first pass, and the
    /// image's `rt-tx-overflow` lint denies it.
    UndeclaredThread,
}

impl From<StageRefused> for crate::executor::types::NodeError {
    fn from(_: StageRefused) -> Self {
        // `NoOverflowSlot` needs a second level without the overflow slot a
        // multi-level image reserves at setup, so it is the same thread; or a
        // C/C++ publisher with no slot of its own on a one-level image, which
        // its publish path reports by name.
        crate::executor::types::NodeError::UndeclaredPublishThread
    }
}

/// Where a publish staged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Staged {
    /// The publisher's own slot.
    Own,
    /// The overflow slot, before the executor's first pass.
    OverflowBeforeStart,
    /// The overflow slot, from a thread no level recorded, after it.
    OverflowAfterStart,
}

impl Pool {
    /// A pool over `cap` bytes at `base`, 8-aligned.
    ///
    /// # Safety
    /// `base` is valid for `cap` bytes for the program's life and reached
    /// only through this pool.
    pub const unsafe fn new(base: *mut u8, cap: usize) -> Self {
        Self {
            base,
            cap,
            used: AtomicUsize::new(0),
            level_thread: [const { AtomicUsize::new(0) }; MAX_LEVELS],
            multi: AtomicBool::new(false),
            started: AtomicBool::new(false),
            lock_set: AtomicBool::new(false),
            lock: UnsafeCell::new(None),
            overflow: AtomicUsize::new(0),
            overflow_after_start: AtomicU32::new(0),
            overflow_before_start: AtomicU32::new(0),
            deny_after_start: AtomicBool::new(false),
            warned: AtomicBool::new(false),
            registering: AtomicU8::new(NO_LEVEL),
            registering_owner: AtomicUsize::new(0),
        }
    }

    /// Record `level` as the one registering entities now, for the executor
    /// at `owner`. The level is image-wide, which holds while the image has
    /// one executor. A second executor that sets a different level breaks
    /// that, and an image whose `rt-tx-overflow` lint denies is refused here
    /// (`false`), so the premise is checked rather than assumed. Elsewhere
    /// the second executor's level wins; a slot it gives a wrong owner only
    /// routes that publisher through the locked overflow slot.
    #[must_use]
    pub fn set_registering(&self, owner: usize, level: u8) -> bool {
        let first = match self.registering_owner.compare_exchange(
            0,
            owner,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => owner,
            Err(seen) => seen,
        };
        if first != owner
            && self.registering.load(Ordering::Acquire) != level
            && self.deny_after_start.load(Ordering::Acquire)
        {
            return false;
        }
        self.registering.store(level, Ordering::Release);
        true
    }

    /// The executor at `owner` is gone: hand back what it set up, so an
    /// executor opened after it (a restart, a re-initialised C or C++
    /// context, a test harness) starts from the state a fresh image has. The
    /// registering level and its owner, the level threads, the first-pass
    /// mark and the executor lock (which named the old executor's mutex) go.
    /// The overflow slot stays reserved, unused until a next executor installs
    /// its lock (a one-level reopen has none, so it stages nothing there): a
    /// released slot that size would be handed to the next small claim. The image's `rt-tx-overflow` verdict is the image's, not the
    /// executor's, so it stays. An executor that is not the one the pool
    /// follows (a second executor) releases nothing.
    ///
    /// Called when no other thread can reach the pool through the old
    /// executor: its level threads have stopped, as its teardown requires.
    pub fn release_executor(&self, owner: usize) {
        let held = self.registering_owner.load(Ordering::Acquire);
        if held != 0 && held != owner {
            return;
        }
        self.lock_set.store(false, Ordering::Release);
        // SAFETY: `lock_set` is clear, so no reader takes the lock from here,
        // and the old executor's threads are gone (this function's contract).
        unsafe { *self.lock.get() = None };
        self.multi.store(false, Ordering::Release);
        for t in &self.level_thread {
            t.store(0, Ordering::Release);
        }
        self.started.store(false, Ordering::Release);
        self.warned.store(false, Ordering::Relaxed);
        self.registering.store(NO_LEVEL, Ordering::Release);
        self.registering_owner.store(0, Ordering::Release);
    }

    /// The overflow slot is reserved and an executor's lock guards it: a
    /// publish from an undeclared thread can stage there.
    pub fn overflow_ready(&self) -> bool {
        self.exec_lock().is_some() && self.overflow_slot().is_some()
    }

    /// Clear the image's `rt-tx-overflow` verdict. An image sets it once, at
    /// boot, and never clears it: this is for a test harness that runs several
    /// images in one process, between two of them.
    #[doc(hidden)]
    pub fn clear_undeclared_verdict_for_tests(&self) {
        self.deny_after_start.store(false, Ordering::Release);
    }

    /// Does the image's `rt-tx-overflow` lint deny (a safety image)?
    pub fn denies_undeclared(&self) -> bool {
        self.deny_after_start.load(Ordering::Acquire)
    }

    /// The level registering entities now ([`set_registering`](Self::set_registering));
    /// no level (`u8::MAX`) before any executor set one.
    pub fn registering(&self) -> u8 {
        self.registering.load(Ordering::Acquire)
    }

    /// Refuse a publish from an undeclared thread after the first pass (the
    /// image's `rt-tx-overflow` lint at `deny`).
    pub fn deny_undeclared_after_start(&self) {
        self.deny_after_start.store(true, Ordering::Release);
    }

    /// Say once that a thread no level declared published after the first
    /// pass. A load and a store, not a swap: two threads racing only log
    /// twice.
    fn warn_undeclared_once(&self) {
        if !self.warned.load(Ordering::Relaxed) {
            self.warned.store(true, Ordering::Relaxed);
            nros_log::log_warn!(
                nros_log::get_logger("nros"),
                "a publish came from a thread no level declared, after the executor's first \
                 pass: it was staged in the shared overflow slot under the executor's lock, \
                 which the image's timing analysis does not cover (lint rt-tx-overflow). \
                 Publish from a callback of the publisher's own sched task."
            );
        }
    }

    /// Bytes the region holds.
    pub fn capacity(&self) -> usize {
        self.cap
    }

    /// Bytes claimed so far (the high-water offset).
    pub fn used(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }

    fn header(&self, off: usize) -> NonNull<SlotHeader> {
        // SAFETY: `off` is a header offset inside the region, 8-aligned.
        unsafe { NonNull::new_unchecked(self.base.add(off).cast()) }
    }

    /// Claim a slot of at least `len` bytes for level `owner`.
    pub fn claim(&'static self, len: usize, owner: u8) -> Result<TxSlot, TxSlotError> {
        let len = len.max(1);
        let whole = HEADER + len.next_multiple_of(8);
        // A released slot first: the region never shrinks, so a publisher
        // created and dropped in a loop reuses its own bytes.
        let mut off = 0;
        let used = self.used();
        while off + HEADER <= used {
            let hdr = self.header(off);
            // SAFETY: `off` walks headers the claims wrote, in order.
            let h = unsafe { hdr.as_ref() };
            let have = h.len.load(Ordering::Acquire) as usize;
            if have == 0 {
                // A bump whose header is not written yet: nothing after it is
                // known, so stop the walk here.
                break;
            }
            if have >= len
                && h.in_use
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
                    .is_ok()
            {
                h.owner.store(owner, Ordering::Release);
                return Ok(TxSlot { pool: self, hdr });
            }
            off += HEADER + have;
        }
        // Then a fresh one off the end.
        let mut cur = self.used.load(Ordering::Acquire);
        loop {
            let end = cur + whole;
            if end > self.cap {
                return Err(TxSlotError::RegionExhausted {
                    need: whole,
                    free: self.cap.saturating_sub(cur),
                });
            }
            match self
                .used
                .compare_exchange(cur, end, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => break,
                Err(now) => cur = now,
            }
        }
        let hdr = self.header(cur);
        // SAFETY: the bump made `cur..cur + whole` this claim's alone.
        let h = unsafe { hdr.as_ref() };
        h.in_use.store(true, Ordering::Release);
        h.owner.store(owner, Ordering::Release);
        // Last: a walker that sees the length sees the flag set.
        h.len.store((whole - HEADER) as u32, Ordering::Release);
        Ok(TxSlot { pool: self, hdr })
    }

    // GitHub #8250.
    /// A slot of `len` bytes outside the region, for a recording run only
    /// (the metadata probe, a census run): the probe builds with no sizing
    /// descriptor, so its region is the builtin, and a publisher whose type
    /// is larger than what that region has left would otherwise refuse the
    /// very run that exists to learn the size. The bytes are leaked: a
    /// recording run declares its entities once and exits.
    #[cfg(feature = "alloc")]
    fn claim_outside_region(&'static self, len: usize, owner: u8) -> TxSlot {
        let len = len.max(1).next_multiple_of(8);
        let words = (HEADER + len) / 8;
        let block: &'static mut [u64] = alloc::vec![0u64; words].leak();
        let hdr = NonNull::from(&mut block[0]).cast::<SlotHeader>();
        // SAFETY: `block` is 8-aligned, zeroed and leaked, so `hdr` points at
        // a `SlotHeader` (8 bytes, every field valid when zero) that lives for
        // the program, followed by `len` bytes, and no one else holds it.
        let h = unsafe { hdr.as_ref() };
        h.in_use.store(true, Ordering::Release);
        h.owner.store(owner, Ordering::Release);
        h.len.store(len as u32, Ordering::Release);
        TxSlot { pool: self, hdr }
    }

    // GitHub #8250.
    /// [`claim`](Self::claim), except that on a recording run a slot the
    /// region cannot hold is taken outside it
    /// ([`claim_outside_region`](Self::claim_outside_region)): the run
    /// records the publisher, and the size its type states reaches the
    /// sizing descriptor, instead of the run refusing it. A real run still
    /// refuses.
    #[cfg_attr(not(feature = "alloc"), allow(unused_variables))]
    pub(crate) fn claim_or_record(
        &'static self,
        len: usize,
        owner: u8,
        recording: bool,
    ) -> Result<TxSlot, TxSlotError> {
        match self.claim(len, owner) {
            #[cfg(feature = "alloc")]
            Err(TxSlotError::RegionExhausted { .. }) if recording => {
                Ok(self.claim_outside_region(len, owner))
            }
            r => r,
        }
    }

    /// Reserve the overflow slot, `len` bytes. Done once, at setup; a second
    /// call keeps the first slot.
    pub fn reserve_overflow(&'static self, len: usize) -> Result<(), TxSlotError> {
        if self.overflow.load(Ordering::Acquire) != 0 {
            return Ok(());
        }
        let slot = self.claim(len, NO_LEVEL)?;
        let off = slot.hdr.as_ptr() as usize - self.base as usize;
        // The overflow slot is never released: forget the handle.
        core::mem::forget(slot);
        self.overflow.store(off + 1, Ordering::Release);
        Ok(())
    }

    /// Record that the image has more than one level, and the executor's
    /// lock that guards the overflow slot.
    ///
    /// # Safety
    /// Called before any second thread can reach the pool, at most once.
    pub unsafe fn install_lock(&self, lock: ExecLock) {
        // SAFETY: the contract: no reader yet.
        unsafe { *self.lock.get() = Some(lock) };
        self.lock_set.store(true, Ordering::Release);
        self.multi.store(true, Ordering::Release);
    }

    /// Run `f` over the overflow slot under the executor's lock, which
    /// serialises every overflow publish (and with the executor). It is
    /// recursive, so a thread that holds it already may take it again.
    /// The slot is the image's only while an executor's lock guards it: an
    /// executor torn down takes its lock, and leaves the slot reserved.
    fn in_overflow<R>(&self, f: impl FnOnce(&mut [u8]) -> R) -> Result<R, StageRefused> {
        let lock = self.exec_lock();
        let slot = lock
            .and(self.overflow_slot())
            .ok_or(StageRefused::NoOverflowSlot)?;
        if let Some(l) = lock {
            l.take();
        }
        let r = f(TxSlot::bytes(slot));
        if let Some(l) = lock {
            l.give();
        }
        Ok(r)
    }

    fn exec_lock(&self) -> Option<ExecLock> {
        if !self.lock_set.load(Ordering::Acquire) {
            return None;
        }
        // SAFETY: written once before `lock_set` (`install_lock`).
        unsafe { *self.lock.get() }
    }

    /// Record the calling thread as level `level`'s. Called on the level's own
    /// thread when it opens.
    pub fn record_level_thread(&self, level: u8, thread: usize) {
        if let Some(cell) = self.level_thread.get(usize::from(level)) {
            cell.store(thread, Ordering::Release);
        }
    }

    /// The level whose thread is `thread`, if one recorded it.
    pub fn level_of(&self, thread: usize) -> Option<u8> {
        if thread == 0 {
            return None;
        }
        self.level_thread
            .iter()
            .position(|t| t.load(Ordering::Acquire) == thread)
            .map(|l| l as u8)
    }

    /// The executor's first pass has begun.
    pub fn mark_started(&self) {
        self.started.store(true, Ordering::Release);
    }

    fn overflow_slot(&self) -> Option<NonNull<SlotHeader>> {
        match self.overflow.load(Ordering::Acquire) {
            0 => None,
            n => Some(self.header(n - 1)),
        }
    }
}

impl TxSlot {
    /// The slot's usable bytes.
    pub fn len(&self) -> usize {
        // SAFETY: the header lives in the region for the program's life.
        unsafe { self.hdr.as_ref() }.len.load(Ordering::Acquire) as usize
    }

    /// Whether the slot holds no bytes (never: a claim takes at least one).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The level that owns the slot.
    pub fn owner(&self) -> u8 {
        // SAFETY: as `len`.
        unsafe { self.hdr.as_ref() }.owner.load(Ordering::Acquire)
    }

    fn bytes(hdr: NonNull<SlotHeader>) -> &'static mut [u8] {
        // SAFETY: the header's length was written by the claim; the bytes
        // follow it in the region. The caller holds the slot exclusively.
        unsafe {
            let len = hdr.as_ref().len.load(Ordering::Acquire) as usize;
            core::slice::from_raw_parts_mut(hdr.as_ptr().cast::<u8>().add(HEADER), len)
        }
    }

    /// Where a publish from the calling thread stages: the own slot, or the
    /// overflow slot (with the reason). Pure: takes no lock.
    pub fn route(&self) -> Staged {
        let pool = self.pool;
        if !pool.multi.load(Ordering::Acquire) {
            return Staged::Own;
        }
        let here = pool
            .exec_lock()
            .and_then(|l| l.current_thread())
            .and_then(|t| pool.level_of(t));
        if here == Some(self.owner()) {
            return Staged::Own;
        }
        if pool.started.load(Ordering::Acquire) {
            Staged::OverflowAfterStart
        } else {
            Staged::OverflowBeforeStart
        }
    }

    /// Run `f` over the staging bytes for a publish from the calling thread.
    ///
    /// Refused when the publish needs the overflow slot and the image has
    /// none, or when it comes from a thread no level declared after the first
    /// pass and the image's `rt-tx-overflow` lint denies that.
    pub fn stage<R>(&self, f: impl FnOnce(&mut [u8], Staged) -> R) -> Result<R, StageRefused> {
        match self.route() {
            Staged::Own => Ok(f(Self::bytes(self.hdr), Staged::Own)),
            how => {
                let pool = self.pool;
                if how == Staged::OverflowAfterStart {
                    pool.overflow_after_start.fetch_add(1, Ordering::Relaxed);
                    if pool.deny_after_start.load(Ordering::Relaxed) {
                        return Err(StageRefused::UndeclaredThread);
                    }
                    pool.warn_undeclared_once();
                } else {
                    pool.overflow_before_start.fetch_add(1, Ordering::Relaxed);
                }
                pool.in_overflow(|buf| f(buf, how))
            }
        }
    }
}

impl Drop for TxSlot {
    fn drop(&mut self) {
        // SAFETY: as `len`.
        unsafe { self.hdr.as_ref() }
            .in_use
            .store(false, Ordering::Release);
    }
}

/// The image's publish staging region, `TX_REGION_BYTES` of `.bss` (the
/// sizing descriptor's publisher rows, or `executor.tx_region_bytes`).
pub static TX_REGION: Region<{ crate::config::TX_REGION_BYTES }> = Region::new();

/// The pool over [`TX_REGION`].
// SAFETY: `TX_REGION` lives for the program and only this pool reaches it.
pub static POOL: Pool = unsafe { Pool::new(TX_REGION.base(), crate::config::TX_REGION_BYTES) };

/// Claim a publisher's slot: its type's stated bound, or the publish stage
/// (`PUBLISH_STAGE_BYTES`) for a type that states none, owned by `level`.
/// A full region refuses the publisher by name, never a stack fallback,
/// except on a recording run, which records it
/// ([`Pool::claim_or_record`]).
#[cfg_attr(not(any(has_rmw, test)), allow(dead_code))]
pub(crate) fn claim_publisher_slot(
    bound: Option<usize>,
    level: u8,
) -> Result<TxSlot, crate::executor::types::NodeError> {
    let len = bound.unwrap_or(crate::config::PUBLISH_STAGE_BYTES);
    POOL.claim_or_record(len, level, recording_run())
        .map_err(|e| match e {
            TxSlotError::RegionExhausted { need, free } => {
                crate::executor::types::NodeError::TxRegionFull { need, free }
            }
        })
}

// GitHub #8250.
/// Whether this process is a recording run, which records a publisher the
/// region cannot hold instead of refusing it.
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

/// Record the calling thread as level `level`'s, through the executor's
/// lock's thread identity. Called on the level's own thread when it opens (the
/// boot level's at setup). A no-op before [`install_levels`].
pub fn record_current_thread(level: u8) {
    if let Some(t) = POOL.exec_lock().and_then(|l| l.current_thread()) {
        POOL.record_level_thread(level, t);
    }
}

/// Claim a slot for a publisher created where the executor is out of reach
/// (a C or C++ publisher): owned by the image's registering level
/// ([`Pool::registering`]).
#[doc(hidden)]
pub fn claim_registering_slot(
    bound: Option<usize>,
) -> Result<TxSlot, crate::executor::types::NodeError> {
    claim_publisher_slot(bound, POOL.registering())
}

/// Stage a publish for a publisher that has no slot (a hand-written C or C++
/// publisher struct, never one its init made) in the image's overflow slot,
/// under the executor's lock. Refused where the image has none (one level).
#[doc(hidden)]
pub fn stage_unowned<R>(f: impl FnOnce(&mut [u8]) -> R) -> Result<R, StageRefused> {
    POOL.in_overflow(f)
}

/// The executor at `owner` is being torn down: release the image-wide
/// staging state it set up ([`Pool::release_executor`]).
#[cfg_attr(not(any(has_rmw, test)), allow(dead_code))]
pub(crate) fn release_executor(owner: usize) {
    POOL.release_executor(owner);
}

/// The executor's first pass has begun: from here a publish from a thread no
/// level recorded can race one that did.
#[inline]
#[cfg_attr(not(any(has_rmw, test)), allow(dead_code))]
pub(crate) fn mark_started() {
    if !POOL.started.load(Ordering::Relaxed) {
        POOL.mark_started();
    }
}

/// The image has more than one level: record the executor's lock that guards
/// the overflow slot, and reserve that slot (the publish stage's size). A
/// second call (a C or C++ image opens one scheduler per core over the one
/// executor) finds both done and changes nothing.
///
/// # Safety
/// As [`Pool::install_lock`], for the first call.
pub unsafe fn install_levels(lock: ExecLock) -> Result<(), crate::executor::types::NodeError> {
    if POOL.exec_lock().is_some() {
        return Ok(());
    }
    // SAFETY: the caller's contract.
    unsafe { POOL.install_lock(lock) };
    POOL.reserve_overflow(crate::config::PUBLISH_STAGE_BYTES)
        .map_err(|e| match e {
            TxSlotError::RegionExhausted { need, free } => {
                crate::executor::types::NodeError::TxRegionFull { need, free }
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool<const N: usize>() -> &'static Pool {
        let region: &'static Region<N> = std::boxed::Box::leak(std::boxed::Box::new(Region::new()));
        // SAFETY: the leaked region lives for the program and only this pool
        // reaches it.
        std::boxed::Box::leak(std::boxed::Box::new(unsafe { Pool::new(region.base(), N) }))
    }

    // A recursive lock that counts its takes, and a thread identity the test
    // sets per thread.
    static TAKES: AtomicUsize = AtomicUsize::new(0);
    std::thread_local!(static ME: core::cell::Cell<usize> = const { core::cell::Cell::new(0) });
    unsafe extern "C" fn take(_: *mut core::ffi::c_void) -> i8 {
        TAKES.fetch_add(1, Ordering::SeqCst);
        0
    }
    unsafe extern "C" fn give(_: *mut core::ffi::c_void) -> i8 {
        0
    }
    unsafe extern "C" fn me() -> usize {
        ME.with(|m| m.get())
    }

    fn levelled<const N: usize>() -> &'static Pool {
        let p = pool::<N>();
        static mut CTX: u8 = 0;
        // SAFETY: the no-op lock never reads its context.
        let lock = unsafe { ExecLock::new(&raw mut CTX as *mut _, take, give) }.unwrap();
        // SAFETY: `me` is the calling thread's id on every thread.
        let lock = unsafe { lock.with_thread_id(me) };
        // SAFETY: no second thread yet.
        unsafe { p.install_lock(lock) };
        p.reserve_overflow(64).unwrap();
        p
    }

    /// GitHub #8250 -- a recording run (the metadata probe) builds with no
    /// sizing descriptor, so its region is the builtin sixteen stage-sized
    /// slots. One publisher whose type needs more than that is recorded with
    /// a slot of its own size outside the region, instead of refusing the run
    /// that exists to learn the size; a real run still refuses it.
    ///
    /// The slot outside the region is allocated, so without `alloc` a
    /// recording run refuses like a real one and this test does not apply.
    #[cfg(feature = "alloc")]
    #[test]
    fn a_recording_run_records_a_publisher_larger_than_the_fallback_region() {
        const FALLBACK: usize = 16 * (HEADER + 1024);
        // The trajectory the issue reported: 27,112 bytes.
        const NEED: usize = 27_112;
        let p = pool::<FALLBACK>();
        assert!(matches!(
            p.claim_or_record(NEED, 0, false),
            Err(TxSlotError::RegionExhausted { .. })
        ));
        let s = p
            .claim_or_record(NEED, 0, true)
            .expect("a recording run records the publisher");
        assert_eq!(s.len(), NEED.next_multiple_of(8));
        assert_eq!(s.stage(|b, how| (b.len(), how)), Ok((NEED, Staged::Own)));
        // The region itself is untouched: a publisher that fits still claims
        // from it.
        assert_eq!(p.used(), 0);
        assert!(p.claim_or_record(64, 0, true).is_ok());
        assert_eq!(p.used(), HEADER + 64);
    }

    /// GitHub #7888 -- in a multi-level image the slot's own level stages in
    /// it with no lock; any other thread takes the overflow slot under the
    /// executor's lock, reported as before or after the first pass.
    #[test]
    fn a_foreign_thread_stages_in_the_overflow_slot_under_the_lock() {
        let p = levelled::<512>();
        ME.with(|m| m.set(0xa1));
        p.record_level_thread(1, 0xa1);
        let s = p.claim(16, 1).unwrap();

        let before = TAKES.load(Ordering::SeqCst);
        assert_eq!(s.stage(|b, how| (b.len(), how)), Ok((16, Staged::Own)));
        assert_eq!(
            TAKES.load(Ordering::SeqCst),
            before,
            "own slot takes no lock"
        );

        std::thread::scope(|sc| {
            sc.spawn(|| {
                ME.with(|m| m.set(0xb2));
                assert_eq!(
                    s.stage(|b, how| (b.len(), how)),
                    Ok((64, Staged::OverflowBeforeStart))
                );
                p.mark_started();
                assert_eq!(
                    s.stage(|b, how| (b.len(), how)),
                    Ok((64, Staged::OverflowAfterStart))
                );
                p.deny_undeclared_after_start();
                assert_eq!(
                    s.stage(|b, how| (b.len(), how)),
                    Err(StageRefused::UndeclaredThread),
                    "a denied image refuses it, and takes no lock to do so"
                );
            });
        });
        assert_eq!(
            TAKES.load(Ordering::SeqCst),
            before + 2,
            "each overflow takes the lock"
        );
        assert_eq!(p.overflow_before_start.load(Ordering::SeqCst), 1);
        assert_eq!(p.overflow_after_start.load(Ordering::SeqCst), 2);
        // The owner, after the first pass, still uses its own slot.
        assert_eq!(s.route(), Staged::Own);
    }

    #[test]
    fn a_slot_is_sized_by_its_own_bound_and_bumps_the_region() {
        let p = pool::<256>();
        let a = p.claim(100, 0).unwrap();
        assert_eq!(a.len(), 104);
        assert_eq!(p.used(), 112);
        let b = p.claim(8, 1).unwrap();
        assert_eq!((b.len(), b.owner()), (8, 1));
        assert_eq!(p.used(), 128);
    }

    #[test]
    fn a_released_slot_is_reused_rather_than_bumped_again() {
        let p = pool::<64>();
        let a = p.claim(40, 0).unwrap();
        drop(a);
        let used = p.used();
        // In a loop, as a test that creates and drops a publisher does.
        for _ in 0..100 {
            let s = p.claim(40, 2).unwrap();
            assert_eq!(s.owner(), 2);
        }
        assert_eq!(p.used(), used);
    }

    #[test]
    fn a_full_region_refuses_with_what_it_needed() {
        let p = pool::<32>();
        let _a = p.claim(16, 0).unwrap();
        assert_eq!(
            p.claim(16, 0).unwrap_err(),
            TxSlotError::RegionExhausted { need: 24, free: 8 }
        );
    }

    #[test]
    fn the_registering_level_is_image_wide_and_a_second_executor_is_checked() {
        let p = pool::<64>();
        assert_eq!(p.registering(), NO_LEVEL);
        // One executor moves its own level freely.
        assert!(p.set_registering(0x1000, 0));
        assert!(p.set_registering(0x1000, 2));
        assert_eq!(p.registering(), 2);
        // A second executor: its level wins where nothing denies...
        assert!(p.set_registering(0x2000, 1));
        assert_eq!(p.registering(), 1);
        // ...and, under a denying lint, it may only repeat the current level.
        p.deny_undeclared_after_start();
        assert!(p.set_registering(0x2000, 1));
        assert!(!p.set_registering(0x2000, 3));
        assert_eq!(p.registering(), 1, "a refused call changes nothing");
        // The first executor is still the image's.
        assert!(p.set_registering(0x1000, 3));
        assert_eq!(p.registering(), 3);
    }

    /// GitHub #7888 -- an executor torn down hands back the image-wide state
    /// it set up, so the next executor opened in the image starts as a fresh
    /// image would: it may take any registering level (under a denying lint
    /// too), no old thread maps to a level, the old lock is gone, and the
    /// overflow slot stages nothing until a lock guards it again (a one-level
    /// reopen has none). A second executor's teardown releases nothing.
    #[test]
    fn a_closed_executor_releases_the_image_state_for_the_next_one() {
        let p = levelled::<256>();
        p.deny_undeclared_after_start();
        assert!(p.set_registering(0x1000, 2));
        p.record_level_thread(2, 0xbeef);
        p.mark_started();
        assert!(p.exec_lock().is_some());
        assert!(p.overflow_slot().is_some());
        let used = p.used();

        // Not the executor the pool follows: nothing changes.
        p.release_executor(0x2000);
        assert_eq!(p.registering(), 2);
        assert_eq!(p.level_of(0xbeef), Some(2));

        p.release_executor(0x1000);
        assert_eq!(p.registering(), NO_LEVEL);
        assert_eq!(p.level_of(0xbeef), None);
        assert!(p.exec_lock().is_none(), "the old executor's lock is gone");
        assert!(!p.overflow_ready(), "no overflow staging until a reopen");
        assert_eq!(
            p.in_overflow(|_| ()),
            Err(StageRefused::NoOverflowSlot),
            "a one-level reopen stages nothing in the overflow slot"
        );
        assert!(!p.started.load(Ordering::Acquire));
        assert!(p.denies_undeclared(), "the image's lint verdict stays");

        // The next executor takes another level under the denying lint.
        assert!(p.set_registering(0x3000, 0));
        assert_eq!(p.registering(), 0);
        // Its reopen as a two-level image keeps the reserved overflow slot.
        p.reserve_overflow(64).unwrap();
        assert_eq!(p.used(), used, "the overflow slot is reserved once");
    }

    #[test]
    fn a_held_slot_is_never_handed_out_twice() {
        let p = pool::<64>();
        let a = p.claim(8, 0).unwrap();
        let b = p.claim(8, 0).unwrap();
        assert_ne!(a.hdr, b.hdr);
    }

    #[test]
    fn a_one_level_image_always_stages_in_its_own_slot() {
        let p = pool::<64>();
        let s = p.claim(8, 0).unwrap();
        assert_eq!(s.route(), Staged::Own);
        let r = s.stage(|buf, how| (buf.len(), how)).unwrap();
        assert_eq!(r, (8, Staged::Own));
    }

    #[test]
    fn the_level_table_maps_a_recorded_thread_and_nothing_else() {
        let p = pool::<8>();
        p.record_level_thread(3, 0xbeef);
        assert_eq!(p.level_of(0xbeef), Some(3));
        assert_eq!(p.level_of(0xcafe), None);
        // `0` is "unset", never a thread.
        assert_eq!(p.level_of(0), None);
    }
}

// Copyright (c) 2026, NEWSLab NTU.
// SPDX-License-Identifier: Apache-2.0

//! Installing a port's park primitive, in one place.
//!
//! Every Rust board entry that wires the seam needs the same three steps and
//! the same non-obvious constraint, so they live here rather than being spelt
//! once per board and drifting.
//!
//! **The constraint.** A `ParkUntilFn` must wait on the executor's OWN wake
//! object. The backend's listener signals that one, and [`spin_once`] drops
//! its transport drain to non-blocking once a port has parked — so a park on
//! any other object cannot be broken by data arriving, and sleeps out its full
//! deadline with a message already waiting. That is worse than not parking at
//! all, it passes every test, and it is invisible in a quiet run.
//!
//! [`spin_once`]: crate::executor::Executor::spin_once

#[cfg(all(feature = "alloc", feature = "rmw-cffi"))]
use super::spin::{Executor, ParkUntilFn};

/// Install `park` on `executor`, waiting on the executor's own wake object.
/// The park is its worker's: the one-level
/// executor has one worker, and a worker of a scheduler with several levels
/// parks on its own wake object, which only its band's arrivals signal.
///
/// Returns `false` — and installs nothing — when this build has no wake
/// object to park on. That build keeps the millisecond `wake_wait_ms` path it
/// already had, which is why every caller can treat this as advisory.
///
/// `granularity_us` is the finest park the primitive can express. The PORT
/// states it, because only the port knows: an RTOS tick is a coarser limit
/// than the ABI signature (ThreadX ticks at 100 Hz) and a timespec primitive a
/// finer one.
#[cfg(all(feature = "alloc", feature = "rmw-cffi"))]
pub fn install_port_park(
    executor: &mut Executor<'_>,
    park: ParkUntilFn,
    granularity_us: u64,
) -> bool {
    let wake = executor.wake_raw_ptr();
    if wake.is_null() {
        return false;
    }
    executor.set_park_primitive(park, wake, granularity_us);
    true
}

/// Install `park` as `executor`'s ABSOLUTE park: a
/// `ParkUntilFn` whose deadline is an instant on the platform clock, waiting
/// on the executor's own wake object. Install the relative park
/// ([`install_port_park`]) too: the executor falls back to it whenever the
/// absolute one answers "cannot" or its clock is not the platform clock.
///
/// Returns `false`, and installs nothing, when this build has no wake object.
#[cfg(all(feature = "alloc", feature = "rmw-cffi"))]
pub fn install_port_park_abs(executor: &mut Executor<'_>, park: ParkUntilFn) -> bool {
    let wake = executor.wake_raw_ptr();
    if wake.is_null() {
        return false;
    }
    executor.set_park_abs_primitive_on_platform_clock(Some((park, wake)))
}

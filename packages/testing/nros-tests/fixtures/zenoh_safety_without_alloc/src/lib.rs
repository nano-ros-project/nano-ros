//! Links the zenoh backend with `safety-e2e` and without `alloc`, which the
//! backend refuses at compile time.

#![no_std]

pub use nros_rmw_zenoh as _backend;

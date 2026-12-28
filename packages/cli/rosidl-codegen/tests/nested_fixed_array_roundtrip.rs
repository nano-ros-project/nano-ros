// GitHub #8025.

//! Fixed arrays of a non-`Copy` element compile and round-trip.
//!
//! A generated message struct is not `Copy`, and neither is a bounded string,
//! so an array of either past 32 elements cannot be built with the
//! array-repeat form (`[Default::default(); N]`): that needs `Copy`. The `nros`
//! pack therefore emits `core::array::from_fn` for those, in `Default` and in
//! `Deserialize` alike, and keeps the repeat form for primitive arrays.
//!
//! This test compiles the committed `inline` goldens of the fingerprint corpus,
//! which `codegen_golden` holds byte-equal to what the emitter writes, so it
//! is the emitter's real output that compiles here; nothing is generated or
//! compiled at test run time. The crate root is `no_std`: the generated code
//! sees no `std` prelude, so a `std` path in it fails this build. `std` is
//! linked only for the test harness and the test bodies.
//!
//! It compiles a message (`Nested.grid`, `Nested.labels`) and a service
//! request (`Probe_Request.cells`). The action goal's field (`Probe_Goal.path`)
//! comes from the same template branch and is pinned by the golden alone: the
//! action golden names `action_msgs` and friends, which this crate cannot link.

#![no_std]

extern crate std;

/// The emitted code names its siblings as `crate::msg::<Type>` and the
/// `heapless` crate by its bare name, so each golden is wrapped in its own
/// module (each opens with its own `use` lines) and re-exported, the layout
/// of a generated package.
macro_rules! golden {
    ($module:ident, $file:literal) => {
        #[allow(unused_imports, dead_code, clippy::all)]
        pub mod $module {
            use nros_core::heapless;
            include!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/fingerprint-corpus/expected/inline/",
                $file
            ));
        }
        pub use $module::*;
    };
}

pub mod msg {
    golden!(cell, "Cell.nros.rs");
    golden!(shapes, "Shapes.nros.rs");
    golden!(nested, "Nested.nros.rs");
}

pub mod srv {
    golden!(probe, "Probe.srv.nros.rs");
}

use nros_core::{Deserialize, Serialize};
use nros_serdes::{CdrReader, CdrWriter};
use std::{boxed::Box, vec};

/// `Nested` holds 64 `Shapes` inline, which is over a megabyte. Built on the
/// default 2 MiB test-thread stack, `Default` and the decode copy overflow it,
/// so each test body runs on a thread with room for several.
fn on_big_stack(f: fn()) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(f)
        .expect("spawn")
        .join()
        .expect("test body panicked");
}

fn round_trip<T: Serialize + Deserialize>(value: &T) -> Box<T> {
    let mut buf = vec![0u8; 1 << 20];
    let n = {
        let mut w = CdrWriter::new_with_header(&mut buf).expect("header");
        value.serialize(&mut w).expect("serialize");
        w.position()
    };
    let mut r = CdrReader::new_with_header(&buf[..n]).expect("header");
    Box::new(T::deserialize(&mut r).expect("deserialize"))
}

fn cell(i: usize) -> msg::Cell {
    msg::Cell {
        x: i as i32,
        y: i as f64 * 0.5,
    }
}

#[test]
fn a_message_with_fixed_arrays_of_messages_and_strings_round_trips() {
    on_big_stack(|| {
        let mut sent = Box::<msg::Nested>::default();
        assert_eq!(sent.grid.len(), 40);
        assert_eq!(sent.labels.len(), 33);
        for (i, c) in sent.grid.iter_mut().enumerate() {
            *c = cell(i);
        }
        sent.pair = [cell(7), cell(8)];
        for (i, l) in sent.labels.iter_mut().enumerate() {
            *l = nros_core::heapless::String::try_from(if i % 2 == 0 { "even" } else { "odd" })
                .expect("fits in 8");
        }
        let got = round_trip(&*sent);
        assert_eq!(got.grid[39], cell(39));
        assert_eq!(got.labels[32].as_str(), "even");
        assert!(*got == *sent);
    });
}

#[test]
fn a_service_request_with_a_fixed_array_of_messages_round_trips() {
    on_big_stack(|| {
        let mut sent = Box::<srv::ProbeRequest>::default();
        for (i, c) in sent.cells.iter_mut().enumerate() {
            *c = cell(i + 100);
        }
        let got = round_trip(&*sent);
        assert_eq!(got.cells[32], cell(132));
        assert!(*got == *sent);
    });
}

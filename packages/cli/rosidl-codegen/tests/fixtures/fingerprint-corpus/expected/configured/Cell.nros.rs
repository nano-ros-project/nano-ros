// emit:ok
// nros message type - pure Rust, no_std compatible
// Package: fingerprint-corpus
// Message: Cell

use nros_core::{RosMessage, Serialize, Deserialize};
use nros_serdes::{CdrReader, CdrWriter, SerError, DeserError};

/// Cell message type
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cell {
    pub x: i32,
    pub y: f64,
}

impl Serialize for Cell {
    fn serialize(&self, writer: &mut CdrWriter) -> Result<(), SerError> {
        // phase-303 W4 (#0267) — DHEADER wrap for XCDR2 appendable structs.
        // No-op under XCDR1 (byte-identical); under XCDR2 delimits this struct.
        let __dh = writer.begin_dheader()?;
        writer.write_i32(self.x)?;
        writer.write_f64(self.y)?;
        writer.end_dheader(__dh)?;
        Ok(())
    }
}

impl Deserialize for Cell {
    fn deserialize(reader: &mut CdrReader) -> Result<Self, DeserError> {
        // phase-303 W4 (#0267) — read the XCDR2 DHEADER (no-op under XCDR1);
        // end_dheader skips any unknown trailing members (forward compat).
        let __dh = reader.begin_dheader()?;
        let __value = Self {
            x: reader.read_i32()?,
            y: reader.read_f64()?,
        };
        reader.end_dheader(__dh)?;
        Ok(__value)
    }
}

impl RosMessage for Cell {
    const TYPE_NAME: &'static str = "fingerprint-corpus::msg::dds_::Cell_";
    const TYPE_HASH: &'static str = "h";
    // Issue 1179 -- the type's bound on `RosMessage`, the one trait every
    // backend's registration can read. Computed from the schema below, not
    // copied, so it cannot drift from it.
    const MAX_SERIALIZED_BOUND: Option<usize> =
        ::nros_serdes::size::max_serialized_bound::<Self>();
}

// ── nros_serdes::Message — runtime field schema ─────────────────────────────
// Consumed by RMW backends that build wire-type descriptors at runtime
// (Cyclone DDS dynamic types, …) without per-RMW codegen at compile time.

impl ::nros_serdes::Message for Cell {
    const TYPE_NAME: &'static str = "fingerprint-corpus/msg/Cell";
    const FIELDS: &'static [::nros_serdes::Field] = &[
        ::nros_serdes::Field {
            name: "x",
            ty: ::nros_serdes::FieldType::Int32,
            offset: ::core::mem::offset_of!(Cell, x),
        },
        ::nros_serdes::Field {
            name: "y",
            ty: ::nros_serdes::FieldType::Float64,
            offset: ::core::mem::offset_of!(Cell, y),
        },
];
}
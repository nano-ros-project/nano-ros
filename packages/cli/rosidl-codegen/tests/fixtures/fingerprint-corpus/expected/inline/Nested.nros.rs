// emit:ok
// nros message type - pure Rust, no_std compatible
// Package: fingerprint-corpus
// Message: Nested

use nros_core::{RosMessage, Serialize, Deserialize};
use nros_serdes::{CdrReader, CdrWriter, SerError, DeserError};

/// Nested message type
#[derive(Debug, Clone, PartialEq)]
pub struct Nested {
    pub one: crate::msg::Shapes,
    pub many: heapless::Vec<crate::msg::Shapes, 64>,
    pub grid: [crate::msg::Cell; 40],
    pub pair: [crate::msg::Cell; 2],
    pub labels: [heapless::String<8>; 33],
}

impl Default for Nested {
    fn default() -> Self {
        Self {
            one: Default::default(),
            many: Default::default(),
            grid: ::core::array::from_fn(|_| Default::default()),
            pair: Default::default(),
            labels: ::core::array::from_fn(|_| Default::default()),
        }
    }
}

impl Serialize for Nested {
    fn serialize(&self, writer: &mut CdrWriter) -> Result<(), SerError> {
        // phase-303 W4 (#0267) — DHEADER wrap for XCDR2 appendable structs.
        // No-op under XCDR1 (byte-identical); under XCDR2 delimits this struct.
        let __dh = writer.begin_dheader()?;
        self.one.serialize(writer)?;
        writer.write_u32(self.many.len() as u32)?;
        for item in &self.many {
            item.serialize(writer)?;
        }
        for item in &self.grid {
            item.serialize(writer)?;
        }
        for item in &self.pair {
            item.serialize(writer)?;
        }
        for item in &self.labels {
            writer.write_string(item.as_str())?;
        }
        writer.end_dheader(__dh)?;
        Ok(())
    }
}

impl Deserialize for Nested {
    fn deserialize(reader: &mut CdrReader) -> Result<Self, DeserError> {
        // phase-303 W4 (#0267) — read the XCDR2 DHEADER (no-op under XCDR1);
        // end_dheader skips any unknown trailing members (forward compat).
        let __dh = reader.begin_dheader()?;
        let __value = Self {
            one: Deserialize::deserialize(reader)?,
            many: {
                let len = reader.read_u32()? as usize;
                let mut vec = heapless::Vec::new();
                for _ in 0..len {
                    vec.push(Deserialize::deserialize(reader)?).map_err(|_| DeserError::CapacityExceeded)?;
                }
                vec
            },
            grid: {
                let mut arr: [crate::msg::Cell; 40] = ::core::array::from_fn(|_| Default::default());
                for i in 0..40 {
                    arr[i] = Deserialize::deserialize(reader)?;
                }
                arr
            },
            pair: {
                let mut arr: [crate::msg::Cell; 2] = Default::default();
                for i in 0..2 {
                    arr[i] = Deserialize::deserialize(reader)?;
                }
                arr
            },
            labels: {
                let mut arr: [heapless::String<8>; 33] = ::core::array::from_fn(|_| Default::default());
                for i in 0..33 {
                    let s = reader.read_string()?;
                    arr[i] = heapless::String::try_from(s).map_err(|_| DeserError::CapacityExceeded)?;
                }
                arr
            },
        };
        reader.end_dheader(__dh)?;
        Ok(__value)
    }
}

impl RosMessage for Nested {
    const TYPE_NAME: &'static str = "fingerprint-corpus::msg::dds_::Nested_";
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

#[allow(non_upper_case_globals)]
pub const NESTED_ONE: ::nros_serdes::NestedType = ::nros_serdes::NestedType {
    type_name: <crate::msg::Shapes as ::nros_serdes::Message>::TYPE_NAME,
    fields: <crate::msg::Shapes as ::nros_serdes::Message>::FIELDS,
};
#[allow(non_upper_case_globals)]
pub const NESTED_MANY: ::nros_serdes::NestedType = ::nros_serdes::NestedType {
    type_name: <crate::msg::Shapes as ::nros_serdes::Message>::TYPE_NAME,
    fields: <crate::msg::Shapes as ::nros_serdes::Message>::FIELDS,
};
#[allow(non_upper_case_globals)]
pub const FT_MANY_ELEM: ::nros_serdes::FieldType = ::nros_serdes::FieldType::Nested(&NESTED_MANY);
#[allow(non_upper_case_globals)]
pub const NESTED_GRID: ::nros_serdes::NestedType = ::nros_serdes::NestedType {
    type_name: <crate::msg::Cell as ::nros_serdes::Message>::TYPE_NAME,
    fields: <crate::msg::Cell as ::nros_serdes::Message>::FIELDS,
};
#[allow(non_upper_case_globals)]
pub const FT_GRID_ELEM: ::nros_serdes::FieldType = ::nros_serdes::FieldType::Nested(&NESTED_GRID);
#[allow(non_upper_case_globals)]
pub const NESTED_PAIR: ::nros_serdes::NestedType = ::nros_serdes::NestedType {
    type_name: <crate::msg::Cell as ::nros_serdes::Message>::TYPE_NAME,
    fields: <crate::msg::Cell as ::nros_serdes::Message>::FIELDS,
};
#[allow(non_upper_case_globals)]
pub const FT_PAIR_ELEM: ::nros_serdes::FieldType = ::nros_serdes::FieldType::Nested(&NESTED_PAIR);
#[allow(non_upper_case_globals)]
pub const FT_LABELS_ELEM: ::nros_serdes::FieldType = ::nros_serdes::FieldType::BoundedString(8);
impl ::nros_serdes::Message for Nested {
    const TYPE_NAME: &'static str = "fingerprint-corpus/msg/Nested";
    const FIELDS: &'static [::nros_serdes::Field] = &[
        ::nros_serdes::Field {
            name: "one",
            ty: ::nros_serdes::FieldType::Nested(&NESTED_ONE),
            offset: ::core::mem::offset_of!(Nested, one),
        },
        ::nros_serdes::Field {
            name: "many",
            ty: ::nros_serdes::FieldType::Sequence(&FT_MANY_ELEM),
            offset: ::core::mem::offset_of!(Nested, many),
        },
        ::nros_serdes::Field {
            name: "grid",
            ty: ::nros_serdes::FieldType::Array(40, &FT_GRID_ELEM),
            offset: ::core::mem::offset_of!(Nested, grid),
        },
        ::nros_serdes::Field {
            name: "pair",
            ty: ::nros_serdes::FieldType::Array(2, &FT_PAIR_ELEM),
            offset: ::core::mem::offset_of!(Nested, pair),
        },
        ::nros_serdes::Field {
            name: "labels",
            ty: ::nros_serdes::FieldType::Array(33, &FT_LABELS_ELEM),
            offset: ::core::mem::offset_of!(Nested, labels),
        },
];
}
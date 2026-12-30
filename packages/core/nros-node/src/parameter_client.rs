//! The client half of the six parameter services, as raw CDR.
//!
//! A remote node's parameter server speaks `rcl_interfaces/srv/{GetParameters,
//! SetParameters, SetParametersAtomically, ListParameters, DescribeParameters,
//! GetParameterTypes}`. This module writes those requests and reads the
//! replies, with no generated `rcl_interfaces` type in either direction:
//!
//! * a request is written field by field from borrowed names and values
//!   ([`write_names_request`], [`write_set_request`], [`write_list_request`]);
//! * a reply is checked once, in the bytes it arrived in, and then read through
//!   views that borrow those bytes ([`GetParametersReply`] and the rest). A
//!   reply is never copied into a per-value structure, so what a client holds
//!   is the reply's own size, bounded by the buffer it was received into.
//!
//! The server writes the same wire in `parameter_services` (`write_parameter_value`
//! and the `stream_*` handlers), and the tests below run every request through
//! those handlers and compare against the generated types as well.
//!
//! No allocation, `no_std`.
//
// GitHub #7786 (RFC-0160 W4). The generated types are not used on purpose: an
// uncapped `rcl_interfaces` generates multi-megabyte bounds, and a bounded
// `ParameterValue` is about 8.7 KB each, so a reply of 16 would be ~139 KB.

use nros_serdes::{CdrReader, CdrWriter, DeserError, LeSliceView, SerError};

/// `rcl_interfaces/msg/ParameterType` values, as the wire carries them.
pub mod parameter_type {
    pub const NOT_SET: u8 = 0;
    pub const BOOL: u8 = 1;
    pub const INTEGER: u8 = 2;
    pub const DOUBLE: u8 = 3;
    pub const STRING: u8 = 4;
    pub const BYTE_ARRAY: u8 = 5;
    pub const BOOL_ARRAY: u8 = 6;
    pub const INTEGER_ARRAY: u8 = 7;
    pub const DOUBLE_ARRAY: u8 = 8;
    pub const STRING_ARRAY: u8 = 9;
}

/// `ListParameters.Request.DEPTH_RECURSIVE`.
pub const DEPTH_RECURSIVE: u64 = 0;

/// Why a reply is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyError {
    /// The bytes are not the reply this service sends.
    Malformed(DeserError),
    /// The reply holds more elements than the caller's cap.
    TooMany {
        /// Elements in the reply.
        count: usize,
        /// The caller's cap.
        cap: usize,
    },
}

impl From<DeserError> for ReplyError {
    fn from(e: DeserError) -> Self {
        Self::Malformed(e)
    }
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// A parameter value to send, borrowed from the caller.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ValueRef<'a> {
    NotSet,
    Bool(bool),
    Integer(i64),
    Double(f64),
    String(&'a str),
    ByteArray(&'a [u8]),
    BoolArray(&'a [bool]),
    IntegerArray(&'a [i64]),
    DoubleArray(&'a [f64]),
    StringArray(&'a [&'a str]),
}

impl ValueRef<'_> {
    /// Its `ParameterType` value.
    pub const fn type_id(&self) -> u8 {
        use parameter_type as t;
        match self {
            Self::NotSet => t::NOT_SET,
            Self::Bool(_) => t::BOOL,
            Self::Integer(_) => t::INTEGER,
            Self::Double(_) => t::DOUBLE,
            Self::String(_) => t::STRING,
            Self::ByteArray(_) => t::BYTE_ARRAY,
            Self::BoolArray(_) => t::BOOL_ARRAY,
            Self::IntegerArray(_) => t::INTEGER_ARRAY,
            Self::DoubleArray(_) => t::DOUBLE_ARRAY,
            Self::StringArray(_) => t::STRING_ARRAY,
        }
    }
}

/// Write one `rcl_interfaces/msg/ParameterValue`: all ten members, in
/// declaration order, with only the selected one carrying data.
pub fn write_value(w: &mut CdrWriter<'_>, v: &ValueRef<'_>) -> Result<(), SerError> {
    w.write_u8(v.type_id())?;
    w.write_bool(matches!(v, ValueRef::Bool(true)))?;
    w.write_i64(if let ValueRef::Integer(i) = v { *i } else { 0 })?;
    w.write_f64(if let ValueRef::Double(d) = v { *d } else { 0.0 })?;
    w.write_string(if let ValueRef::String(s) = v { s } else { "" })?;
    let bytes: &[u8] = if let ValueRef::ByteArray(b) = v {
        b
    } else {
        &[]
    };
    w.write_sequence_len(bytes.len())?;
    for b in bytes {
        w.write_u8(*b)?;
    }
    let bools: &[bool] = if let ValueRef::BoolArray(b) = v {
        b
    } else {
        &[]
    };
    w.write_sequence_len(bools.len())?;
    for b in bools {
        w.write_bool(*b)?;
    }
    let ints: &[i64] = if let ValueRef::IntegerArray(a) = v {
        a
    } else {
        &[]
    };
    w.write_sequence_len(ints.len())?;
    for i in ints {
        w.write_i64(*i)?;
    }
    let doubles: &[f64] = if let ValueRef::DoubleArray(a) = v {
        a
    } else {
        &[]
    };
    w.write_sequence_len(doubles.len())?;
    for d in doubles {
        w.write_f64(*d)?;
    }
    let strings: &[&str] = if let ValueRef::StringArray(a) = v {
        a
    } else {
        &[]
    };
    w.write_sequence_len(strings.len())?;
    for s in strings {
        w.write_string(s)?;
    }
    Ok(())
}

/// The request of `GetParameters`, `DescribeParameters` and
/// `GetParameterTypes`: `string[] names`.
pub fn write_names_request(w: &mut CdrWriter<'_>, names: &[&str]) -> Result<(), SerError> {
    w.write_sequence_len(names.len())?;
    for n in names {
        w.write_string(n)?;
    }
    Ok(())
}

/// The request of `SetParameters` and `SetParametersAtomically`:
/// `Parameter[] parameters`, each `string name` then `ParameterValue value`.
pub fn write_set_request(
    w: &mut CdrWriter<'_>,
    parameters: &[(&str, ValueRef<'_>)],
) -> Result<(), SerError> {
    w.write_sequence_len(parameters.len())?;
    for (name, value) in parameters {
        write_parameter(w, name, value)?;
    }
    Ok(())
}

/// Write one `rcl_interfaces/msg/Parameter`: its `string name`, then its
/// `ParameterValue value`. One element of [`write_set_request`]'s sequence.
pub fn write_parameter(
    w: &mut CdrWriter<'_>,
    name: &str,
    value: &ValueRef<'_>,
) -> Result<(), SerError> {
    w.write_string(name)?;
    write_value(w, value)
}

/// The request of `ListParameters`: `string[] prefixes`, `uint64 depth`
/// ([`DEPTH_RECURSIVE`] for every level).
pub fn write_list_request(
    w: &mut CdrWriter<'_>,
    prefixes: &[&str],
    depth: u64,
) -> Result<(), SerError> {
    write_names_request(w, prefixes)?;
    w.write_u64(depth)
}

// ---------------------------------------------------------------------------
// Reply views
// ---------------------------------------------------------------------------

/// A `string[]` inside a reply: borrowed, read on iteration.
#[derive(Clone, Copy)]
pub struct StringSeq<'a> {
    /// From the first element's length prefix to the end of the last element.
    /// It starts 4-aligned to the stream's origin, so a reader over it aligns
    /// every element's length prefix the same way.
    bytes: &'a [u8],
    len: usize,
}

impl<'a> StringSeq<'a> {
    /// Number of strings.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// No strings.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The strings, in order. Each was checked when the reply was parsed.
    pub fn iter(&self) -> impl Iterator<Item = &'a str> + 'a {
        let mut r = CdrReader::new(self.bytes);
        (0..self.len).map_while(move |_| r.read_string().ok())
    }

    /// Read one, checking it, and return the sequence over what was read.
    fn read(r: &mut CdrReader<'a>, buf: &'a [u8]) -> Result<Self, DeserError> {
        let len = r.read_sequence_len()?;
        let start = r.position();
        for _ in 0..len {
            r.read_string()?;
        }
        Ok(Self {
            bytes: buf
                .get(start..r.position())
                .ok_or(DeserError::UnexpectedEof)?,
            len,
        })
    }
}

impl core::fmt::Debug for StringSeq<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

/// One `rcl_interfaces/msg/ParameterValue`, borrowed from a reply.
#[derive(Clone, Copy)]
pub struct ValueView<'a> {
    /// The `ParameterType` value. A type this client does not know is kept,
    /// and every accessor then reads as unset.
    pub type_id: u8,
    pub bool_value: bool,
    pub integer_value: i64,
    pub double_value: f64,
    pub string_value: &'a str,
    pub byte_array: &'a [u8],
    /// One byte per element, 0 or 1.
    pub bool_array: &'a [u8],
    pub integer_array: LeSliceView<'a, i64>,
    pub double_array: LeSliceView<'a, f64>,
    pub string_array: StringSeq<'a>,
}

impl<'a> ValueView<'a> {
    fn read(r: &mut CdrReader<'a>, buf: &'a [u8]) -> Result<Self, DeserError> {
        Ok(Self {
            type_id: r.read_u8()?,
            bool_value: r.read_bool()?,
            integer_value: r.read_i64()?,
            double_value: r.read_f64()?,
            string_value: r.read_string()?,
            byte_array: r.read_slice_u8()?,
            bool_array: r.read_slice_bool()?,
            integer_array: r.read_le_slice()?,
            double_array: r.read_le_slice()?,
            string_array: StringSeq::read(r, buf)?,
        })
    }

    /// The value, as the variant its type selects.
    pub fn get(&self) -> ValueKind<'a> {
        use parameter_type as t;
        match self.type_id {
            t::BOOL => ValueKind::Bool(self.bool_value),
            t::INTEGER => ValueKind::Integer(self.integer_value),
            t::DOUBLE => ValueKind::Double(self.double_value),
            t::STRING => ValueKind::String(self.string_value),
            t::BYTE_ARRAY => ValueKind::ByteArray(self.byte_array),
            t::BOOL_ARRAY => ValueKind::BoolArray(self.bool_array),
            t::INTEGER_ARRAY => ValueKind::IntegerArray(self.integer_array),
            t::DOUBLE_ARRAY => ValueKind::DoubleArray(self.double_array),
            t::STRING_ARRAY => ValueKind::StringArray(self.string_array),
            _ => ValueKind::NotSet,
        }
    }
}

impl core::fmt::Debug for ValueView<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "ValueView(type {}: {:?})", self.type_id, self.get())
    }
}

/// A [`ValueView`]'s selected member.
#[derive(Clone, Copy)]
pub enum ValueKind<'a> {
    NotSet,
    Bool(bool),
    Integer(i64),
    Double(f64),
    String(&'a str),
    ByteArray(&'a [u8]),
    /// One byte per element, 0 or 1.
    BoolArray(&'a [u8]),
    IntegerArray(LeSliceView<'a, i64>),
    DoubleArray(LeSliceView<'a, f64>),
    StringArray(StringSeq<'a>),
}

impl core::fmt::Debug for ValueKind<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NotSet => f.write_str("NotSet"),
            Self::Bool(v) => write!(f, "Bool({v})"),
            Self::Integer(v) => write!(f, "Integer({v})"),
            Self::Double(v) => write!(f, "Double({v})"),
            Self::String(v) => write!(f, "String({v:?})"),
            Self::ByteArray(v) => write!(f, "ByteArray({v:?})"),
            Self::BoolArray(v) => write!(f, "BoolArray({v:?})"),
            Self::IntegerArray(v) => f.debug_list().entries(v.iter()).finish(),
            Self::DoubleArray(v) => f.debug_list().entries(v.iter()).finish(),
            Self::StringArray(v) => write!(f, "StringArray({v:?})"),
        }
    }
}

/// Check a reply's encapsulation header and its leading sequence length
/// against `cap`, returning a reader just past the length.
fn open_seq<'a>(bytes: &'a [u8], cap: usize) -> Result<(CdrReader<'a>, usize), ReplyError> {
    let mut r = CdrReader::new_with_header(bytes)?;
    let count = r.read_sequence_len()?;
    if count > cap {
        return Err(ReplyError::TooMany { count, cap });
    }
    Ok((r, count))
}

/// The reply of `GetParameters`: `ParameterValue[] values`, one per
/// requested name, in request order (NOT_SET for one the server does not
/// hold).
#[derive(Clone, Copy)]
pub struct GetParametersReply<'a> {
    bytes: &'a [u8],
    len: usize,
}

impl<'a> GetParametersReply<'a> {
    /// Check `bytes` (header included) and hold no more than `cap` values.
    pub fn parse(bytes: &'a [u8], cap: usize) -> Result<Self, ReplyError> {
        let (mut r, len) = open_seq(bytes, cap)?;
        for _ in 0..len {
            ValueView::read(&mut r, bytes)?;
        }
        Ok(Self { bytes, len })
    }

    /// Number of values.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// No values.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The values, in request order.
    pub fn iter(&self) -> impl Iterator<Item = ValueView<'a>> + 'a {
        let bytes = self.bytes;
        let mut r = open_seq(bytes, usize::MAX).ok().map(|(r, _)| r);
        (0..self.len).map_while(move |_| ValueView::read(r.as_mut()?, bytes).ok())
    }
}

/// One `rcl_interfaces/msg/SetParametersResult`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetResultView<'a> {
    pub successful: bool,
    pub reason: &'a str,
}

impl<'a> SetResultView<'a> {
    fn read(r: &mut CdrReader<'a>) -> Result<Self, DeserError> {
        Ok(Self {
            successful: r.read_bool()?,
            reason: r.read_string()?,
        })
    }
}

/// The reply of `SetParameters`: `SetParametersResult[] results`, one per
/// requested parameter, in request order.
#[derive(Clone, Copy)]
pub struct SetParametersReply<'a> {
    bytes: &'a [u8],
    len: usize,
}

impl<'a> SetParametersReply<'a> {
    /// Check `bytes` (header included) and hold no more than `cap` results.
    pub fn parse(bytes: &'a [u8], cap: usize) -> Result<Self, ReplyError> {
        let (mut r, len) = open_seq(bytes, cap)?;
        for _ in 0..len {
            SetResultView::read(&mut r)?;
        }
        Ok(Self { bytes, len })
    }

    /// Number of results.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// No results.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The results, in request order.
    pub fn iter(&self) -> impl Iterator<Item = SetResultView<'a>> + 'a {
        let mut r = open_seq(self.bytes, usize::MAX).ok().map(|(r, _)| r);
        (0..self.len).map_while(move |_| SetResultView::read(r.as_mut()?).ok())
    }
}

/// The reply of `SetParametersAtomically`: one `SetParametersResult`.
pub fn parse_set_atomically_reply(bytes: &[u8]) -> Result<SetResultView<'_>, ReplyError> {
    let mut r = CdrReader::new_with_header(bytes)?;
    Ok(SetResultView::read(&mut r)?)
}

/// The reply of `ListParameters`: one `ListParametersResult`.
#[derive(Clone, Copy, Debug)]
pub struct ListParametersReply<'a> {
    pub names: StringSeq<'a>,
    pub prefixes: StringSeq<'a>,
}

impl<'a> ListParametersReply<'a> {
    /// Check `bytes` (header included); each list holds no more than `cap`.
    pub fn parse(bytes: &'a [u8], cap: usize) -> Result<Self, ReplyError> {
        let mut r = CdrReader::new_with_header(bytes)?;
        let names = StringSeq::read(&mut r, bytes)?;
        let prefixes = StringSeq::read(&mut r, bytes)?;
        for seq in [names, prefixes] {
            if seq.len() > cap {
                return Err(ReplyError::TooMany {
                    count: seq.len(),
                    cap,
                });
            }
        }
        Ok(Self { names, prefixes })
    }
}

/// One `rcl_interfaces/msg/ParameterDescriptor`, borrowed from a reply. Its
/// two ranges are `[<=1]` sequences, read as an `Option`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DescriptorView<'a> {
    pub name: &'a str,
    pub type_id: u8,
    pub description: &'a str,
    pub additional_constraints: &'a str,
    pub read_only: bool,
    pub dynamic_typing: bool,
    /// `(from_value, to_value, step)`.
    pub floating_point_range: Option<(f64, f64, f64)>,
    /// `(from_value, to_value, step)`.
    pub integer_range: Option<(i64, i64, u64)>,
}

impl<'a> DescriptorView<'a> {
    fn read(r: &mut CdrReader<'a>) -> Result<Self, DeserError> {
        let name = r.read_string()?;
        let type_id = r.read_u8()?;
        let description = r.read_string()?;
        let additional_constraints = r.read_string()?;
        let read_only = r.read_bool()?;
        let dynamic_typing = r.read_bool()?;
        let floating_point_range = match r.read_sequence_len()? {
            0 => None,
            1 => Some((r.read_f64()?, r.read_f64()?, r.read_f64()?)),
            _ => return Err(DeserError::InvalidData),
        };
        let integer_range = match r.read_sequence_len()? {
            0 => None,
            1 => Some((r.read_i64()?, r.read_i64()?, r.read_u64()?)),
            _ => return Err(DeserError::InvalidData),
        };
        Ok(Self {
            name,
            type_id,
            description,
            additional_constraints,
            read_only,
            dynamic_typing,
            floating_point_range,
            integer_range,
        })
    }
}

/// The reply of `DescribeParameters`: `ParameterDescriptor[] descriptors`.
#[derive(Clone, Copy)]
pub struct DescribeParametersReply<'a> {
    bytes: &'a [u8],
    len: usize,
}

impl<'a> DescribeParametersReply<'a> {
    /// Check `bytes` (header included) and hold no more than `cap` descriptors.
    pub fn parse(bytes: &'a [u8], cap: usize) -> Result<Self, ReplyError> {
        let (mut r, len) = open_seq(bytes, cap)?;
        for _ in 0..len {
            DescriptorView::read(&mut r)?;
        }
        Ok(Self { bytes, len })
    }

    /// Number of descriptors.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// No descriptors.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The descriptors, in request order.
    pub fn iter(&self) -> impl Iterator<Item = DescriptorView<'a>> + 'a {
        let mut r = open_seq(self.bytes, usize::MAX).ok().map(|(r, _)| r);
        (0..self.len).map_while(move |_| DescriptorView::read(r.as_mut()?).ok())
    }
}

/// The reply of `GetParameterTypes`: `uint8[] types`.
pub fn parse_get_types_reply(bytes: &[u8], cap: usize) -> Result<&[u8], ReplyError> {
    let mut r = CdrReader::new_with_header(bytes)?;
    let types = r.read_slice_u8()?;
    if types.len() > cap {
        return Err(ReplyError::TooMany {
            count: types.len(),
            cap,
        });
    }
    Ok(types)
}

// The tests run every request through the SERVER's handlers, so they need it.
// The client object needs a session; the wire above does not.
#[cfg(any(has_rmw, test))]
mod remote;
#[cfg(any(has_rmw, test))]
pub use remote::{ParameterClient, ParameterClientError, ParameterService};
#[cfg(any(has_rmw, test))]
pub(crate) use remote::{create as create_remote, create_in as create_remote_in, remote_fqn};

// `param-client` is restated although the module is already behind it: the
// feature-lanes gate reads the cfg on the test site alone, not on the modules
// around it, so without it the gate saw only `param-services`, which a lane
// already enables, and passed while these tests ran in no lane.
#[cfg(all(test, feature = "param-client", feature = "param-services"))]
mod tests;

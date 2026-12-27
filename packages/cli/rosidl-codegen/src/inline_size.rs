//! A message type whose inline storage is large only because nobody capped it.
//!
//! An unbounded string or sequence that no `nros-codegen.toml` caps gets the
//! built-in capacity (256 bytes / 64 elements), and in the default `inline`
//! mode that capacity is storage held inside the struct. Nested, the defaults
//! multiply: `diagnostic_msgs/DiagnosticArray` is 64 statuses of 64 key/values
//! of two 256-byte strings, about 2.1 MB in one object. Nothing about that is
//! an error -- a host with the memory can hold it -- but an embedded image
//! that keeps one on a task's stack overwrites a neighbouring task, and one in
//! static storage takes that much RAM. The size comes from the consumer's
//! configuration, so only codegen, which resolves it, can say so at build
//! time.
//!
//! [`inline_size_advice`] answers one question for one generated type: how
//! many bytes of element storage its capacities reserve, and which fields got
//! their capacity from the built-in default rather than from a line somebody
//! wrote. A type at or above [`INLINE_SIZE_ADVICE_BYTES`] with at least one
//! defaulted field gets a warning naming the `[fields]` keys to set.
//!
//! "Inline size" here is the sum of element storage: a string's capacity in
//! bytes, a sequence's capacity times its element's size, an array's length
//! times its element's size, a primitive's width, recursively. It leaves out
//! each container's length word and alignment padding, so a generated struct
//! is a few percent LARGER than this number, never smaller. A field the config
//! puts in `heap` or `view` mode holds no element storage and counts as zero.

use std::collections::BTreeSet;

use rosidl_lower::config::{
    CapacityResolver, FieldKind, NROS_DEFAULT_SEQUENCE_CAPACITY, NROS_DEFAULT_STRING_CAPACITY,
    StorageMode,
};
use rosidl_parser::{FieldType, Message, PrimitiveType};

use crate::schema_value::MsgLookup;

/// The inline size at which a type with a defaulted capacity is reported:
/// 64 KiB. Above the largest stack a nano-ros image gives one task by default,
/// and far above any message the shipped capacities produce, so a type that
/// reaches it was sized by the defaults rather than by anyone's choice.
pub const INLINE_SIZE_ADVICE_BYTES: usize = 64 * 1024;

/// What [`inline_size_advice`] found for one type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSizeAdvice {
    /// The type, as the generator names it (`pkg/msg/Name`).
    pub type_name: String,
    /// Bytes of element storage its capacities reserve (see the module docs).
    pub inline_bytes: usize,
    /// The `[fields]` keys (`pkg/Msg.field`) whose capacity came from the
    /// built-in default, in the order the walk met them, each once.
    pub defaulted: Vec<String>,
}

impl InlineSizeAdvice {
    /// The warning, for a person: the type, its size, and the keys to set.
    pub fn message(&self) -> String {
        let mut keys = String::new();
        for k in &self.defaulted {
            keys.push_str(&format!("\n    \"{k}\" = <capacity>"));
        }
        format!(
            "warning: message type {} holds {} bytes inline, because these unbounded \
             fields use the built-in capacity (64 elements, 256-byte strings). An object \
             of this type on a task's stack can overflow it, and one in static storage \
             takes this much RAM. Cap them in the workspace's nros-codegen.toml:\n  \
             [fields]{keys}",
            self.type_name, self.inline_bytes
        )
    }
}

/// The advice for `message` (named `type_name`), or `None` when it is under
/// [`INLINE_SIZE_ADVICE_BYTES`], when every capacity in it was stated, or when
/// a nested type cannot be found (no size is guessed).
pub fn inline_size_advice(
    type_name: &str,
    message: &Message,
    caps: &CapacityResolver,
    lookup: &MsgLookup<'_>,
) -> Option<InlineSizeAdvice> {
    let mut defaulted = Vec::new();
    let mut stack = BTreeSet::new();
    let inline_bytes = message_size(
        message,
        decl_of(type_name),
        caps,
        lookup,
        &mut defaulted,
        &mut stack,
    )?;
    (inline_bytes >= INLINE_SIZE_ADVICE_BYTES && !defaulted.is_empty()).then(|| InlineSizeAdvice {
        type_name: type_name.to_string(),
        inline_bytes,
        defaulted,
    })
}

/// `(package, message)` of a type name: `pkg/msg/Name` and `pkg/Name` both
/// give `("pkg", "Name")`, the key the capacity config is read with.
fn decl_of(type_name: &str) -> (&str, &str) {
    let package = type_name.split('/').next().unwrap_or("");
    let message = type_name.rsplit('/').next().unwrap_or(type_name);
    (package, message)
}

fn message_size(
    msg: &Message,
    (package, message): (&str, &str),
    caps: &CapacityResolver,
    lookup: &MsgLookup<'_>,
    defaulted: &mut Vec<String>,
    stack: &mut BTreeSet<String>,
) -> Option<usize> {
    let mut total = 0usize;
    for f in &msg.fields {
        let ty = caps.element_capped(package, message, &f.name, &f.field_type);
        let key = format!("{package}/{message}.{}", f.name);
        // The field's own capacity, for the two shapes the config is keyed on.
        let top = match ty.as_ref() {
            FieldType::String | FieldType::WString => Some(FieldKind::String),
            FieldType::Sequence { .. } => Some(FieldKind::Sequence),
            _ => None,
        };
        let cap = match top {
            Some(kind) => match caps.resolve_configured(package, message, &f.name, kind) {
                Some(s) if s.mode != StorageMode::Inline => continue,
                Some(s) => Some(s.cap),
                None => {
                    if !defaulted.contains(&key) {
                        defaulted.push(key.clone());
                    }
                    Some(match kind {
                        FieldKind::String => NROS_DEFAULT_STRING_CAPACITY,
                        FieldKind::Sequence => NROS_DEFAULT_SEQUENCE_CAPACITY,
                    })
                }
            },
            None => None,
        };
        let size = field_size(
            ty.as_ref(),
            cap,
            &key,
            package,
            caps,
            lookup,
            defaulted,
            stack,
        )?;
        total = total.saturating_add(size);
    }
    Some(total)
}

#[allow(clippy::too_many_arguments)]
fn field_size(
    ty: &FieldType,
    // The field's own capacity, resolved by the caller; `None` below the top.
    cap: Option<usize>,
    key: &str,
    package: &str,
    caps: &CapacityResolver,
    lookup: &MsgLookup<'_>,
    defaulted: &mut Vec<String>,
    stack: &mut BTreeSet<String>,
) -> Option<usize> {
    let element = |ty: &FieldType, defaulted: &mut Vec<String>, stack: &mut BTreeSet<String>| {
        // An unbounded string as a sequence ELEMENT is sized by the built-in
        // default unless `element_cap` rewrote it; it is the same field's key.
        let cap = match ty {
            FieldType::String | FieldType::WString => {
                if !defaulted.iter().any(|k| k == key) {
                    defaulted.push(key.to_string());
                }
                Some(NROS_DEFAULT_STRING_CAPACITY)
            }
            _ => None,
        };
        field_size(ty, cap, key, package, caps, lookup, defaulted, stack)
    };
    Some(match ty {
        FieldType::Primitive(p) => primitive_bytes(p),
        FieldType::String => cap.unwrap_or(NROS_DEFAULT_STRING_CAPACITY),
        FieldType::WString => cap
            .unwrap_or(NROS_DEFAULT_STRING_CAPACITY)
            .saturating_mul(2),
        FieldType::BoundedString(n) => *n,
        FieldType::BoundedWString(n) => n.saturating_mul(2),
        FieldType::Array { element_type, size } => {
            size.saturating_mul(element(element_type, defaulted, stack)?)
        }
        FieldType::Sequence { element_type } => cap
            .unwrap_or(NROS_DEFAULT_SEQUENCE_CAPACITY)
            .saturating_mul(element(element_type, defaulted, stack)?),
        FieldType::BoundedSequence {
            element_type,
            max_size,
        } => max_size.saturating_mul(element(element_type, defaulted, stack)?),
        FieldType::NamespacedType { package: p, name } => {
            let fqn = format!("{}/{name}", p.as_deref().unwrap_or(package));
            if !stack.insert(fqn.clone()) {
                return None;
            }
            let nested = lookup(&fqn)?;
            let size = message_size(&nested, decl_of(&fqn), caps, lookup, defaulted, stack);
            stack.remove(&fqn);
            size?
        }
    })
}

fn primitive_bytes(p: &PrimitiveType) -> usize {
    match p {
        PrimitiveType::Bool
        | PrimitiveType::Byte
        | PrimitiveType::Char
        | PrimitiveType::Int8
        | PrimitiveType::UInt8 => 1,
        PrimitiveType::Int16 | PrimitiveType::UInt16 => 2,
        PrimitiveType::Int32 | PrimitiveType::UInt32 | PrimitiveType::Float32 => 4,
        PrimitiveType::Int64 | PrimitiveType::UInt64 | PrimitiveType::Float64 => 8,
    }
}

#[cfg(test)]
mod tests {
    // GitHub #7986.
    use super::*;
    use rosidl_parser::parse_message;

    /// `diagnostic_msgs/DiagnosticArray` and what it nests, as ROS ships them.
    fn diagnostics(name: &str) -> Option<Message> {
        let src = match name {
            "diagnostic_msgs/DiagnosticArray" => {
                "std_msgs/Header header\nDiagnosticStatus[] status\n"
            }
            "diagnostic_msgs/DiagnosticStatus" => {
                "byte level\nstring name\nstring message\nstring hardware_id\nKeyValue[] values\n"
            }
            "diagnostic_msgs/KeyValue" => "string key\nstring value\n",
            "std_msgs/Header" => "builtin_interfaces/Time stamp\nstring frame_id\n",
            "builtin_interfaces/Time" => "int32 sec\nuint32 nanosec\n",
            _ => return None,
        };
        Some(parse_message(src).unwrap())
    }

    fn array_advice(caps: &CapacityResolver) -> Option<InlineSizeAdvice> {
        let m = diagnostics("diagnostic_msgs/DiagnosticArray").unwrap();
        inline_size_advice(
            "diagnostic_msgs/msg/DiagnosticArray",
            &m,
            caps,
            &diagnostics,
        )
    }

    /// Uncapped, the array is 64 statuses of 64 two-string key/values: reported
    /// with its size and every key that took the built-in capacity, in the order
    /// the walk met them.
    #[test]
    fn an_uncapped_diagnostic_array_is_reported_with_its_size_and_keys() {
        let a = array_advice(&CapacityResolver::empty()).expect("2 MB with no caps is reported");
        // Header 4 + 4 + 256; a status 1 + 3 * 256 + 64 * (256 + 256).
        let status = 1 + 3 * 256 + 64 * 512;
        assert_eq!(a.inline_bytes, 4 + 4 + 256 + 64 * status);
        assert_eq!(
            a.defaulted,
            [
                "std_msgs/Header.frame_id",
                "diagnostic_msgs/DiagnosticArray.status",
                "diagnostic_msgs/DiagnosticStatus.name",
                "diagnostic_msgs/DiagnosticStatus.message",
                "diagnostic_msgs/DiagnosticStatus.hardware_id",
                "diagnostic_msgs/DiagnosticStatus.values",
                "diagnostic_msgs/KeyValue.key",
                "diagnostic_msgs/KeyValue.value",
            ]
        );
        let text = a.message();
        assert!(
            text.contains("diagnostic_msgs/msg/DiagnosticArray"),
            "{text}"
        );
        assert!(text.contains(&a.inline_bytes.to_string()), "{text}");
        assert!(
            text.contains("\"diagnostic_msgs/DiagnosticArray.status\" = <capacity>"),
            "{text}"
        );
    }

    /// The capacities nano-ros ships for `diagnostic_msgs` keep the array far
    /// below the threshold, so nothing is said.
    #[test]
    fn the_shipped_diagnostic_caps_are_not_reported() {
        let caps = CapacityResolver::from_toml_str(
            "[fields]\n\
             \"diagnostic_msgs/DiagnosticArray.status\" = 4\n\
             \"diagnostic_msgs/DiagnosticStatus.values\" = 8\n",
        )
        .unwrap();
        assert_eq!(array_advice(&caps), None);
    }

    /// A large type whose every capacity somebody wrote down is their choice,
    /// not a default, and is not reported.
    #[test]
    fn a_large_type_sized_entirely_by_the_config_is_not_reported() {
        let m = parse_message("uint8[] data\n").unwrap();
        let caps = CapacityResolver::from_toml_str("[fields]\n\"p/M.data\" = 1000000\n").unwrap();
        assert_eq!(inline_size_advice("p/msg/M", &m, &caps, &diagnostics), None);
    }

    /// A field in `heap` or `view` mode holds no element storage.
    #[test]
    fn a_heap_mode_field_holds_no_inline_storage() {
        let caps = CapacityResolver::from_toml_str(
            "[fields]\n\"diagnostic_msgs/DiagnosticArray.status\" = { cap = 64, mode = \"heap\" }\n",
        )
        .unwrap();
        assert_eq!(array_advice(&caps), None);
    }

    /// A nested type nobody can find yields no size at all, never a guess.
    #[test]
    fn an_unresolved_nested_type_yields_no_advice() {
        let m = parse_message("other_pkg/Missing[] items\n").unwrap();
        assert_eq!(
            inline_size_advice("p/msg/M", &m, &CapacityResolver::empty(), &diagnostics),
            None
        );
    }
}

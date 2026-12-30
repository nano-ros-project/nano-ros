//! The `generate_parameter_library` backend's input: upstream's parameter
//! YAML, read into a model the header emitter walks.
//!
//! The schema is upstream's (release 0.7.7, the one ROS Humble ships): one
//! root key naming the C++ namespace, nested mappings for structs, leaf
//! parameters with `type`, `default_value`, `description`, `read_only` and
//! `validation`, and `__map_<key>` segments for parameters declared once per
//! entry of a string-array parameter. What this first version does not
//! implement is refused here, naming the key and its line, never ignored.
//
// RFC-0156 D8/D8a, GitHub #7076. The first version's scope is D8a's
// measurement over the 17 Autoware packages that call the generator: the six
// types and seven validators listed below, `read_only`, `description` and
// `__map_<key>`.

pub mod emit;

use serde_yaml_ng::{Mapping, Value};

/// A parameter's declared type. Only the six D8a measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamType {
    Bool,
    Int,
    Double,
    String,
    DoubleArray,
    StringArray,
}

impl ParamType {
    /// The YAML spelling.
    pub fn yaml(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Int => "int",
            Self::Double => "double",
            Self::String => "string",
            Self::DoubleArray => "double_array",
            Self::StringArray => "string_array",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "bool" => Self::Bool,
            "int" => Self::Int,
            "double" => Self::Double,
            "string" => Self::String,
            "double_array" => Self::DoubleArray,
            "string_array" => Self::StringArray,
            _ => return None,
        })
    }

    /// The element type a validator's `<>` names, as upstream derives it from
    /// the first segment of the YAML type.
    pub fn base(self) -> Self {
        match self {
            Self::DoubleArray => Self::Double,
            Self::StringArray => Self::String,
            t => t,
        }
    }

    pub fn is_array(self) -> bool {
        matches!(self, Self::DoubleArray | Self::StringArray)
    }
}

/// One of the seven validators D8a measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidatorKind {
    Bounds,
    Gt,
    GtEq,
    Lt,
    LtEq,
    OneOf,
    FixedSize,
}

impl ValidatorKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Bounds => "bounds",
            Self::Gt => "gt",
            Self::GtEq => "gt_eq",
            Self::Lt => "lt",
            Self::LtEq => "lt_eq",
            Self::OneOf => "one_of",
            Self::FixedSize => "fixed_size",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "bounds" => Self::Bounds,
            "gt" => Self::Gt,
            "gt_eq" => Self::GtEq,
            "lt" => Self::Lt,
            "lt_eq" => Self::LtEq,
            "one_of" => Self::OneOf,
            "fixed_size" => Self::FixedSize,
            _ => return None,
        })
    }
}

/// A literal from the YAML, typed as upstream's generator types it.
#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    Bool(bool),
    Int(i64),
    Double(f64),
    String(String),
    List(Vec<Literal>),
}

/// One `validation:` entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Validation {
    pub kind: ValidatorKind,
    pub args: Vec<Literal>,
}

/// One leaf parameter.
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    /// The YAML key, which is also the C++ field name.
    pub key: String,
    pub ty: ParamType,
    pub default: Option<Literal>,
    pub description: String,
    pub read_only: bool,
    pub validations: Vec<Validation>,
    /// 1-based line of the key in the YAML.
    pub line: usize,
}

/// A nested struct: `struct PascalKey { ... } key;`.
#[derive(Clone, Debug, PartialEq)]
pub struct Struct {
    pub key: String,
    pub items: Vec<Item>,
}

/// A `__map_<key>` segment: `struct MapKey { ... }; std::map<std::string, MapKey> key_map;`.
#[derive(Clone, Debug, PartialEq)]
pub struct MapStruct {
    /// The `<key>` of `__map_<key>`.
    pub key: String,
    /// The ROS name (dotted, without the prefix) of the string-array
    /// parameter whose entries are the map's keys.
    pub keys_from: String,
    pub inner: Struct,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Param(Param),
    Struct(Struct),
    Map(MapStruct),
}

/// A parsed parameter YAML.
#[derive(Clone, Debug, PartialEq)]
pub struct Library {
    /// The root key: the generated header's namespace.
    pub namespace: String,
    /// The root's items (the root itself is not a struct of `Params`).
    pub items: Vec<Item>,
}

/// A YAML this version cannot generate from, with where and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// 1-based line, when the key could be found.
    pub line: Option<usize>,
    /// The dotted YAML path, root included.
    pub path: String,
    pub reason: String,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.line {
            Some(l) => write!(f, "line {l}: `{}`: {}", self.path, self.reason),
            None => write!(f, "`{}`: {}", self.path, self.reason),
        }
    }
}

const FIRST_VERSION_TYPES: &str = "bool, int, double, string, double_array, string_array";
const FIRST_VERSION_VALIDATORS: &str = "bounds, gt, gt_eq, lt, lt_eq, one_of, fixed_size";

/// Parse upstream's parameter YAML. Every refusal is collected, so one run
/// names all of them.
pub fn parse(src: &str) -> Result<Library, Vec<Refusal>> {
    let lines = KeyLines::new(src);
    let doc: Value = match serde_yaml_ng::from_str(src) {
        Ok(v) => v,
        Err(e) => {
            return Err(vec![Refusal {
                line: e.location().map(|l| l.line()),
                path: String::new(),
                reason: format!("not YAML: {e}"),
            }]);
        }
    };
    let Value::Mapping(root) = doc else {
        return Err(vec![Refusal {
            line: None,
            path: String::new(),
            reason: "the YAML must be a mapping with one root key".into(),
        }]);
    };
    if root.len() != 1 {
        return Err(vec![Refusal {
            line: None,
            path: String::new(),
            reason: format!(
                "the YAML must have exactly one root key (the namespace); it has {}",
                root.len()
            ),
        }]);
    }
    let (k, v) = root.iter().next().expect("one entry");
    let Some(namespace) = k.as_str().map(str::to_string) else {
        return Err(vec![Refusal {
            line: None,
            path: String::new(),
            reason: "the root key must be a string".into(),
        }]);
    };
    if !is_cpp_identifier(&namespace) {
        return Err(vec![Refusal {
            line: lines.find(&[namespace.as_str()]),
            path: namespace.clone(),
            reason: "the root key names the C++ namespace, so it must be an identifier".into(),
        }]);
    }
    let Value::Mapping(body) = v else {
        return Err(vec![Refusal {
            line: lines.find(&[namespace.as_str()]),
            path: namespace,
            reason: "the root key must hold a mapping of parameters".into(),
        }]);
    };
    let mut p = Parser {
        lines: &lines,
        refusals: Vec::new(),
        declared: Vec::new(),
    };
    let items = p.items(body, std::slice::from_ref(&namespace), &[]);
    if p.refusals.is_empty() {
        Ok(Library { namespace, items })
    } else {
        Err(p.refusals)
    }
}

struct Parser<'a> {
    lines: &'a KeyLines<'a>,
    refusals: Vec<Refusal>,
    /// Non-map parameters declared so far, by dotted ROS name, with their
    /// type: what a later `__map_<key>` resolves its key list against.
    declared: Vec<(String, ParamType)>,
}

impl Parser<'_> {
    fn refuse(&mut self, yaml_path: &[String], reason: String) {
        let keys: Vec<&str> = yaml_path.iter().map(String::as_str).collect();
        self.refusals.push(Refusal {
            line: self.lines.find(&keys),
            path: yaml_path.join("."),
            reason,
        });
    }

    /// The items of one struct. `yaml_path` includes the root key; `maps`
    /// is the `__map_` keys enclosing this struct, outermost first.
    fn items(&mut self, body: &Mapping, yaml_path: &[String], maps: &[String]) -> Vec<Item> {
        let mut out = Vec::new();
        for (k, v) in body {
            let Some(key) = k.as_str().map(str::to_string) else {
                self.refuse(yaml_path, "a key that is not a string".into());
                continue;
            };
            let mut path = yaml_path.to_vec();
            path.push(key.clone());
            let Value::Mapping(m) = v else {
                // Upstream ignores a scalar child of a struct without a
                // word; that hides a typo, so it is refused here.
                self.refuse(
                    &path,
                    "a struct's member must be a parameter or a struct (a mapping)".into(),
                );
                continue;
            };
            if let Some(map_key) = key.strip_prefix("__map_") {
                if !is_cpp_identifier(map_key) {
                    self.refuse(&path, "`__map_<key>` needs an identifier as its key".into());
                    continue;
                }
                let Some(keys_from) = self.resolve_map_keys(yaml_path, maps, map_key) else {
                    self.refuse(
                        &path,
                        format!(
                            "no `{map_key}` string_array parameter is declared before this map in \
                             an enclosing struct, so its keys have nowhere to come from"
                        ),
                    );
                    continue;
                };
                let mut inner_maps = maps.to_vec();
                inner_maps.push(map_key.to_string());
                let items = self.items(m, &path, &inner_maps);
                out.push(Item::Map(MapStruct {
                    key: map_key.to_string(),
                    keys_from,
                    inner: Struct { key, items },
                }));
                continue;
            }
            if !is_cpp_identifier(&key) {
                self.refuse(
                    &path,
                    "a parameter or struct key must be a C++ identifier".into(),
                );
                continue;
            }
            if is_leaf(m) {
                if !maps.is_empty() && yaml_path.last().is_some_and(|l| !l.starts_with("__map_")) {
                    // Upstream drops a struct segment between a `__map_` and
                    // its leaf from the ROS name; refuse rather than mirror.
                    self.refuse(
                        &path,
                        "a parameter inside a struct inside a `__map_` is not supported".into(),
                    );
                    continue;
                }
                if let Some(param) = self.param(m, &path, &key) {
                    if maps.is_empty() {
                        let name = path[1..].join(".");
                        self.declared.push((name, param.ty));
                    }
                    out.push(Item::Param(param));
                }
            } else {
                let items = self.items(m, &path, maps);
                if !items.is_empty() {
                    out.push(Item::Struct(Struct { key, items }));
                }
            }
        }
        out
    }

    /// Upstream's `_resolve_key_path`: from the scope that encloses the
    /// first `__map_`, try `<scope>.<key>` among the parameters declared so
    /// far, walking out one scope at a time, then the bare key.
    fn resolve_map_keys(&self, yaml_path: &[String], maps: &[String], key: &str) -> Option<String> {
        let _ = maps;
        let scope: Vec<&str> = yaml_path[1..]
            .iter()
            .take_while(|s| !s.starts_with("__map_"))
            .map(String::as_str)
            .collect();
        for depth in (0..=scope.len()).rev() {
            let mut name: Vec<&str> = scope[..depth].to_vec();
            name.push(key);
            let name = name.join(".");
            if let Some((n, ty)) = self.declared.iter().find(|(n, _)| *n == name) {
                return (*ty == ParamType::StringArray).then(|| n.clone());
            }
        }
        None
    }

    fn param(&mut self, m: &Mapping, path: &[String], key: &str) -> Option<Param> {
        let before = self.refusals.len();
        let line = {
            let keys: Vec<&str> = path.iter().map(String::as_str).collect();
            self.lines.find(&keys).unwrap_or(0)
        };
        let mut ty = None;
        let mut default = None;
        let mut description = String::new();
        let mut read_only = false;
        let mut validations = Vec::new();
        for (k, v) in m {
            let name = k.as_str().unwrap_or("");
            let mut kpath = path.to_vec();
            kpath.push(name.to_string());
            match name {
                "type" => match v.as_str() {
                    Some(t) => match ParamType::parse(t) {
                        Some(t) => ty = Some(t),
                        None => self.refuse(
                            &kpath,
                            format!(
                                "type `{t}` is not supported yet; this version generates \
                                 {FIRST_VERSION_TYPES}"
                            ),
                        ),
                    },
                    None => self.refuse(&kpath, "`type` must be a string".into()),
                },
                "default_value" => default = Some((v.clone(), kpath)),
                "description" => match v.as_str() {
                    Some(d) => description = d.to_string(),
                    None => self.refuse(&kpath, "`description` must be a string".into()),
                },
                "read_only" => match v.as_bool() {
                    Some(b) => read_only = b,
                    None => self.refuse(&kpath, "`read_only` must be true or false".into()),
                },
                "validation" => match v {
                    Value::Mapping(vm) => {
                        for (vk, va) in vm {
                            let vname = vk.as_str().unwrap_or("");
                            let mut vpath = kpath.clone();
                            vpath.push(vname.to_string());
                            let bare = vname.strip_suffix("<>").unwrap_or(vname);
                            match ValidatorKind::parse(bare) {
                                Some(kind) => {
                                    let args = match va {
                                        Value::Null => Vec::new(),
                                        Value::Sequence(s) => s.iter().map(literal).collect(),
                                        other => vec![literal(other)],
                                    };
                                    validations.push((kind, args, vpath));
                                }
                                None => self.refuse(
                                    &vpath,
                                    format!(
                                        "validator `{vname}` is not supported yet (a custom \
                                         validator is C++ written against rsl); this version \
                                         generates {FIRST_VERSION_VALIDATORS}"
                                    ),
                                ),
                            }
                        }
                    }
                    Value::Null => {}
                    _ => self.refuse(&kpath, "`validation` must be a mapping".into()),
                },
                "additional_constraints" => self.refuse(
                    &kpath,
                    "`additional_constraints` is not supported yet".into(),
                ),
                other => self.refuse(
                    &kpath,
                    format!("`{other}` is not a key of a parameter (upstream refuses it too)"),
                ),
            }
        }
        let Some(ty) = ty else {
            if self.refusals.len() == before {
                self.refuse(path, "no `type`".into());
            }
            return None;
        };
        let default = match default {
            Some((v, kpath)) => match typed_literal(&v, ty) {
                Ok(l) => Some(l),
                Err(why) => {
                    self.refuse(&kpath, why);
                    None
                }
            },
            None => None,
        };
        let mut checked = Vec::new();
        for (kind, args, vpath) in validations {
            match check_validator(kind, &args, ty) {
                Ok(()) => checked.push(Validation { kind, args }),
                Err(why) => self.refuse(&vpath, why),
            }
        }
        (self.refusals.len() == before).then(|| Param {
            key: key.to_string(),
            ty,
            default,
            description,
            read_only,
            validations: checked,
            line,
        })
    }
}

/// Upstream's struct-versus-leaf rule, without its key-order trap: a mapping
/// is a leaf parameter when it has a `type` key.
fn is_leaf(m: &Mapping) -> bool {
    m.contains_key(Value::String("type".into()))
}

fn literal(v: &Value) -> Literal {
    match v {
        Value::Bool(b) => Literal::Bool(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Literal::Int(i),
            None => Literal::Double(n.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(s) => Literal::String(s.clone()),
        Value::Sequence(s) => Literal::List(s.iter().map(literal).collect()),
        other => Literal::String(format!("{other:?}")),
    }
}

/// A `default_value` as the declared type takes it. An integer literal is a
/// valid `double` default, as Python's `int` is accepted where a float is.
fn typed_literal(v: &Value, ty: ParamType) -> Result<Literal, String> {
    let wrong = || {
        format!(
            "`default_value` does not have the declared type `{}`",
            ty.yaml()
        )
    };
    let scalar = |v: &Value, base: ParamType| -> Result<Literal, String> {
        match (base, literal(v)) {
            (ParamType::Bool, Literal::Bool(b)) => Ok(Literal::Bool(b)),
            (ParamType::Int, Literal::Int(i)) => Ok(Literal::Int(i)),
            (ParamType::Double, Literal::Double(d)) => Ok(Literal::Double(d)),
            (ParamType::Double, Literal::Int(i)) => Ok(Literal::Double(i as f64)),
            (ParamType::String, Literal::String(s)) => Ok(Literal::String(s)),
            _ => Err(wrong()),
        }
    };
    if ty.is_array() {
        let Value::Sequence(s) = v else {
            return Err(wrong());
        };
        Ok(Literal::List(
            s.iter()
                .map(|e| scalar(e, ty.base()))
                .collect::<Result<_, _>>()?,
        ))
    } else {
        scalar(v, ty)
    }
}

/// A validator's arguments as its signature takes them on this type.
fn check_validator(kind: ValidatorKind, args: &[Literal], ty: ParamType) -> Result<(), String> {
    let numeric = |l: &Literal| matches!(l, Literal::Int(_) | Literal::Double(_));
    let n = args.len();
    let name = kind.name();
    match kind {
        ValidatorKind::Bounds
        | ValidatorKind::Gt
        | ValidatorKind::GtEq
        | ValidatorKind::Lt
        | ValidatorKind::LtEq => {
            let want = if kind == ValidatorKind::Bounds { 2 } else { 1 };
            if !matches!(ty, ParamType::Int | ParamType::Double) {
                return Err(format!("`{name}` applies to an int or double parameter"));
            }
            if n != want || !args.iter().all(numeric) {
                return Err(format!("`{name}` takes {want} number(s)"));
            }
            if ty == ParamType::Int && args.iter().any(|a| matches!(a, Literal::Double(_))) {
                return Err(format!("`{name}` on an int parameter takes integers"));
            }
        }
        ValidatorKind::OneOf => {
            let ok = match args {
                [Literal::List(set)] => set.iter().all(|e| match ty.base() {
                    ParamType::String => matches!(e, Literal::String(_)),
                    ParamType::Int => matches!(e, Literal::Int(_)),
                    ParamType::Double => numeric(e),
                    ParamType::Bool => matches!(e, Literal::Bool(_)),
                    _ => false,
                }),
                _ => false,
            };
            if ty.is_array() || !ok {
                return Err(format!(
                    "`{name}` takes one list of values of the parameter's own type"
                ));
            }
        }
        ValidatorKind::FixedSize => {
            if !(ty.is_array() || ty == ParamType::String) {
                return Err(format!("`{name}` applies to an array or string parameter"));
            }
            if !matches!(args, [Literal::Int(i)] if *i >= 0) {
                return Err(format!("`{name}` takes one non-negative integer"));
            }
        }
    }
    Ok(())
}

fn is_cpp_identifier(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(f) if f == '_' || f.is_ascii_alphabetic())
        && c.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

/// Finds the line a dotted YAML key path starts on, in block-style YAML,
/// by indentation. A path it cannot follow gives `None`.
struct KeyLines<'a> {
    lines: Vec<(usize, &'a str)>,
}

impl<'a> KeyLines<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            lines: src.lines().enumerate().collect(),
        }
    }

    fn find(&self, path: &[&str]) -> Option<usize> {
        let mut from = 0;
        let mut min_indent: Option<usize> = None;
        let mut line = None;
        for key in path {
            let mut found = None;
            for (i, text) in &self.lines[from..] {
                let trimmed = text.trim_start();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                let indent = text.len() - trimmed.len();
                if let Some(min) = min_indent {
                    if indent <= min {
                        break;
                    }
                }
                let bare = trimmed.trim_start_matches(['"', '\'']);
                if let Some(rest) = bare.strip_prefix(key) {
                    let rest = rest.trim_start_matches(['"', '\'']);
                    if rest.starts_with(':') {
                        found = Some((*i, indent));
                        break;
                    }
                }
            }
            let (i, indent) = found?;
            from = i + 1;
            min_indent = Some(indent);
            line = Some(i + 1);
        }
        line
    }
}

/// C++ struct type name for a YAML key: upstream's `pascal_case`, which is
/// Python's `str.title()` over the `_`-separated words, so a letter after a
/// digit is upper-cased too (`axis2d` -> `Axis2D`).
pub fn pascal_case(key: &str) -> String {
    let mut out = String::new();
    for word in key.split('_').filter(|w| !w.is_empty()) {
        let mut prev_alpha = false;
        for ch in word.chars() {
            if ch.is_alphabetic() {
                if prev_alpha {
                    out.extend(ch.to_lowercase());
                } else {
                    out.extend(ch.to_uppercase());
                }
                prev_alpha = true;
            } else {
                out.push(ch);
                prev_alpha = false;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NESTED_MAP: &str = "\
nested_map_test:
  nested:
    entries:
      type: string_array
      default_value: [\"entry1\", \"entry2\"]
      description: \"Keys for the nested mapped parameters\"

    __map_entries:
      value:
        type: double
        default_value: 1.0
        description: \"A value in the nested map\"
";

    #[test]
    fn a_map_resolves_its_keys_from_an_earlier_string_array_in_its_scope() {
        let lib = parse(NESTED_MAP).expect("parses");
        assert_eq!(lib.namespace, "nested_map_test");
        let Item::Struct(nested) = &lib.items[0] else {
            panic!("a struct: {:?}", lib.items)
        };
        let Item::Map(map) = &nested.items[1] else {
            panic!("a map: {:?}", nested.items)
        };
        assert_eq!(map.key, "entries");
        assert_eq!(map.keys_from, "nested.entries");
        let Item::Param(v) = &map.inner.items[0] else {
            panic!()
        };
        assert_eq!((v.key.as_str(), v.ty), ("value", ParamType::Double));
        assert_eq!(v.default, Some(Literal::Double(1.0)));
    }

    #[test]
    fn every_unsupported_key_is_refused_with_its_line() {
        let src = "\
ns:
  a:
    type: int_array
  b:
    type: double
    validation:
      size_gt<>: [2]
  c:
    type: string
    additional_constraints: \"x\"
  d:
    type: bool
    default_value: 3
";
        let refusals = parse(src).expect_err("refused");
        let got: Vec<(Option<usize>, &str)> =
            refusals.iter().map(|r| (r.line, r.path.as_str())).collect();
        assert_eq!(
            got,
            [
                (Some(3), "ns.a.type"),
                (Some(7), "ns.b.validation.size_gt<>"),
                (Some(10), "ns.c.additional_constraints"),
                (Some(13), "ns.d.default_value"),
            ]
        );
        assert!(
            refusals[0]
                .reason
                .contains("`int_array` is not supported yet")
        );
    }

    #[test]
    fn a_validator_takes_arguments_its_type_can_hold() {
        let ok = "ns:\n  p:\n    type: int\n    validation:\n      bounds<>: [0, 10]\n      one_of<>: [[1, 2]]\n";
        let lib = parse(ok).expect("parses");
        let Item::Param(p) = &lib.items[0] else {
            panic!()
        };
        assert_eq!(p.validations.len(), 2);
        let bad = "ns:\n  p:\n    type: int\n    validation:\n      gt<>: [0.5]\n";
        assert!(parse(bad).is_err(), "an int bound takes integers");
        let bad = "ns:\n  p:\n    type: string\n    validation:\n      bounds<>: [0, 1]\n";
        assert!(parse(bad).is_err(), "a string has no bounds");
    }

    #[test]
    fn a_map_with_no_key_list_is_refused() {
        let src = "ns:\n  __map_joints:\n    p:\n      type: double\n";
        let r = parse(src).expect_err("refused");
        assert_eq!(r[0].path, "ns.__map_joints");
        assert!(r[0].reason.contains("no `joints` string_array"));
    }

    #[test]
    fn a_parameter_needs_no_default() {
        let lib = parse("ns:\n  p:\n    type: double\n").expect("parses");
        let Item::Param(p) = &lib.items[0] else {
            panic!()
        };
        assert_eq!(p.default, None);
    }

    #[test]
    fn struct_names_are_upstreams_title_case() {
        assert_eq!(pascal_case("foo_bar"), "FooBar");
        assert_eq!(pascal_case("axis2d"), "Axis2D");
        assert_eq!(pascal_case("pid"), "Pid");
    }
}

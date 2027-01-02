//! RFC-0164 D1 (GitHub #8297) -- a pluginlib plugin description file, read as
//! upstream's `ClassLoader` reads it, and the record the build keeps of it.
//!
//! `pluginlib_export_plugin_description_file(<base_pkg> <file>)` runs
//! `nros dev codegen plugin-record` at configure time. That parses the file
//! and writes one record: the base package, the exporting package, the file,
//! its path under the install prefix, and its classes. The entry's plugin
//! table (RFC-0164 D3) is generated from the records, so the build reads
//! exactly the files upstream's loader would read at run time, and no later
//! step re-parses them.
//!
//! The schema is upstream's (`processSingleXMLPluginFile`, pluginlib 5.1.5):
//! a `<library path="...">` root, or a `<class_libraries>` root holding
//! several; one `<class>` per plugin with `type`, `base_class_type`, an
//! optional `name` (the lookup name; `type` when absent) and a
//! `<description>`. Upstream's messages are kept where upstream has one.
//!
//! Refused here, naming the file and the class, beyond upstream:
//! - a `library` with no `path`, which upstream skips with a log line;
//! - a `type` or `base_class_type` that cannot be forward-declared from its
//!   string: the generated entry declares each class from it (D3, Q2). This
//!   catches a template specialization and anything that is not a qualified
//!   name. A nested class spells like a namespace, so it surfaces at the
//!   entry's compile instead, as "not a namespace".
//!
//! Packages resolved from the ament prefix are read the same way, from their
//! markers ([`prefix_records`]).

use std::path::{Path, PathBuf};

use eyre::{Result, bail, eyre};
use quick_xml::events::Event;

/// The schema of a record file.
pub const RECORD_SCHEMA: u32 = 1;

/// The ament resource type a package exports `base_pkg`'s plugins under.
pub fn resource_type(base_pkg: &str) -> String {
    format!("{base_pkg}__pluginlib__plugin")
}

/// Upstream's description for a class whose file gives none.
pub const NO_DESCRIPTION: &str = "No 'description' tag for this plugin in plugin description file.";

/// One plugin class a description file declares.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PluginClass {
    /// The lookup name: `name`, else `type`.
    pub lookup_name: String,
    /// The class, as `type` spells it.
    #[serde(rename = "type")]
    pub type_name: String,
    /// Its base, as `base_class_type` spells it.
    pub base_class_type: String,
    /// `<description>`'s text, or upstream's default.
    pub description: String,
    /// The enclosing `library`'s `path`: a CMake target name here.
    pub library: String,
}

/// What one exported description file contributes.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Record {
    pub schema: u32,
    /// The base package: the export's category, `ClassLoader`'s first argument.
    pub base_pkg: String,
    /// The package that exports the file.
    pub package: String,
    /// The file, as the build read it.
    pub file: PathBuf,
    /// Its path under the install prefix (`share/<package>/...`), which the
    /// marker names and `getPluginManifestPath` answers relative to.
    pub share_path: String,
    pub classes: Vec<PluginClass>,
}

/// A parsed element: its name, attributes, text and children.
#[derive(Debug, Default)]
struct Elem {
    name: String,
    attrs: Vec<(String, String)>,
    text: Option<String>,
    children: Vec<Elem>,
}

impl Elem {
    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
    fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Elem> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
}

fn open_elem(e: &quick_xml::events::BytesStart<'_>) -> Result<Elem> {
    let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
    let mut attrs = Vec::new();
    for a in e.attributes() {
        let a = a.map_err(|err| eyre!("bad attribute: {err}"))?;
        let key = String::from_utf8_lossy(a.key.as_ref()).into_owned();
        attrs.push((key, nros_pkg_index::xml::attr_value(&a)?));
    }
    Ok(Elem {
        name,
        attrs,
        ..Elem::default()
    })
}

/// The document's root element, or `None` for a document with none.
fn root(text: &str) -> Result<Option<Elem>> {
    let mut reader = quick_xml::Reader::from_str(text);
    let mut stack: Vec<(Elem, nros_pkg_index::xml::ElementText)> = Vec::new();
    loop {
        match reader
            .read_event()
            .map_err(|err| eyre!("at byte {}: {err}", reader.buffer_position()))?
        {
            Event::Start(e) => stack.push((open_elem(&e)?, Default::default())),
            Event::Empty(e) => {
                let el = open_elem(&e)?;
                match stack.last_mut() {
                    Some((parent, _)) => parent.children.push(el),
                    None => return Ok(Some(el)),
                }
            }
            Event::Text(t) => {
                if let Some((_, txt)) = stack.last_mut() {
                    txt.text(&t)?;
                }
            }
            Event::GeneralRef(r) => {
                if let Some((_, txt)) = stack.last_mut() {
                    txt.reference(&r)?;
                }
            }
            Event::CData(c) => {
                if let Some((_, txt)) = stack.last_mut() {
                    // CDATA is literal text: passed through, never unescaped.
                    let raw = c.decode().map_err(|err| eyre!("bad CDATA: {err}"))?;
                    txt.text(&quick_xml::events::BytesText::from_escaped(raw))?;
                }
            }
            Event::End(_) => {
                let (mut el, mut txt) = stack.pop().ok_or_else(|| eyre!("unbalanced end tag"))?;
                el.text = txt.take();
                match stack.last_mut() {
                    Some((parent, _)) => parent.children.push(el),
                    None => return Ok(Some(el)),
                }
            }
            Event::Eof => {
                if stack.is_empty() {
                    return Ok(None);
                }
                bail!(
                    "the document ends inside <{}>",
                    stack.last().unwrap().0.name
                );
            }
            _ => {}
        }
    }
}

/// Whether the generated entry can forward-declare a class from `spelled`: a
/// qualified name of identifiers (`ns::Class`, `::ns::Class`, `Class`).
pub fn declarable(spelled: &str) -> bool {
    let s = spelled.strip_prefix("::").unwrap_or(spelled);
    !s.is_empty()
        && s.split("::").all(|seg| {
            let mut chars = seg.chars();
            chars
                .next()
                .is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
                && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
        })
}

/// The classes of the description file `file`, whose text is `text`.
pub fn parse(text: &str, file: &str) -> Result<Vec<PluginClass>> {
    let root = root(text)
        .map_err(|err| {
            eyre!(
                "XML Document '{file}' has no Root Element. This likely means the XML is \
                 malformed or missing. ({err})"
            )
        })?
        .ok_or_else(|| {
            eyre!(
                "XML Document '{file}' has no Root Element. This likely means the XML is \
                 malformed or missing."
            )
        })?;
    let libraries: Vec<&Elem> = match root.name.as_str() {
        "library" => vec![&root],
        "class_libraries" => root.children_named("library").collect(),
        _ => bail!(
            "The XML document '{file}' given to add must have either \"library\" or \
             \"class_libraries\" as the root tag"
        ),
    };
    let mut out = Vec::new();
    for lib in libraries {
        let library = match lib.attr("path") {
            Some(p) if !p.is_empty() => p.to_string(),
            _ => bail!(
                "{file}: a `library` element has no `path`. Upstream skips it; nano-ros \
                 refuses it, because its classes would be silently missing from the image"
            ),
        };
        for class in lib.children_named("class") {
            let type_name = class.attr("type").ok_or_else(|| {
                eyre!(
                    "{file}: Class could not be loaded. Attribute 'type' in class tag is missing."
                )
            })?;
            let base = class.attr("base_class_type").ok_or_else(|| {
                eyre!(
                    "{file}: Class could not be loaded. Attribute 'base_class_type' in class \
                     tag is missing."
                )
            })?;
            for (what, spelled) in [("type", type_name), ("base_class_type", base)] {
                if !declarable(spelled) {
                    bail!(
                        "{file}: class `{type_name}`: its {what} `{spelled}` cannot be \
                         forward-declared from the string, so nano-ros refuses it. The image's \
                         entry declares each plugin class from these strings; a template \
                         specialization, or anything that is not a qualified name \
                         (`ns::Class`), has no such declaration."
                    );
                }
            }
            let description = class
                .children_named("description")
                .next()
                .map(|d| d.text.clone().unwrap_or_default())
                .unwrap_or_else(|| NO_DESCRIPTION.to_string());
            out.push(PluginClass {
                lookup_name: class.attr("name").unwrap_or(type_name).to_string(),
                type_name: type_name.to_string(),
                base_class_type: base.to_string(),
                description,
                library: library.clone(),
            });
        }
    }
    Ok(out)
}

/// Read and parse `file`, as `package` exports it under `base_pkg` at
/// `share_path`.
pub fn record(base_pkg: &str, package: &str, file: &Path, share_path: &str) -> Result<Record> {
    let text = std::fs::read_to_string(file).map_err(|err| {
        eyre!(
            "cannot read plugin description file {}: {err}",
            file.display()
        )
    })?;
    Ok(Record {
        schema: RECORD_SCHEMA,
        base_pkg: base_pkg.to_string(),
        package: package.to_string(),
        file: file.to_path_buf(),
        share_path: share_path.to_string(),
        classes: parse(&text, &file.display().to_string())?,
    })
}

/// Write `record` to `path`, rewritten only when it changes, so a
/// re-configure that reads the same file does not re-stale its readers.
pub fn write_record(path: &Path, record: &Record) -> Result<()> {
    write_json(path, record)
}

/// The records an installed prefix holds for `packages`: every marker
/// `share/ament_index/resource_index/<base_pkg>__pluginlib__plugin/<pkg>`,
/// each line of which names a file under the prefix, parsed as [`record`]
/// parses a workspace package's. A package with no marker contributes none.
pub fn prefix_records(prefix: &Path, packages: &[String]) -> Result<Vec<Record>> {
    let index = prefix.join("share/ament_index/resource_index");
    let Ok(types) = std::fs::read_dir(&index) else {
        return Ok(Vec::new());
    };
    let mut types: Vec<PathBuf> = types.flatten().map(|e| e.path()).collect();
    types.sort();
    let mut out = Vec::new();
    for dir in types {
        let Some(base_pkg) = dir
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix("__pluginlib__plugin"))
        else {
            continue;
        };
        for pkg in packages {
            let marker = dir.join(pkg);
            let Ok(content) = std::fs::read_to_string(&marker) else {
                continue;
            };
            for line in content.lines().map(str::trim).filter(|l| !l.is_empty()) {
                out.push(record(base_pkg, pkg, &prefix.join(line), line)?);
            }
        }
    }
    Ok(out)
}

/// The image gets a plugin table only when some package of its closure
/// declares `pluginlib` or `class_loader`: an image that never calls either
/// pays nothing.
pub fn needs_table(closure: &[String]) -> bool {
    closure
        .iter()
        .any(|p| p == "pluginlib" || p == "class_loader")
}

/// `spelled` with exactly one leading `::`.
fn qualified(spelled: &str) -> String {
    format!("::{}", spelled.trim_start_matches("::"))
}

/// The forward declaration of the class `spelled` names: `class C;` inside
/// its namespaces.
fn forward_decl(spelled: &str) -> String {
    let parts: Vec<&str> = spelled.trim_start_matches("::").split("::").collect();
    let (class, namespaces) = parts.split_last().expect("a declarable name has a part");
    let mut out = String::new();
    for ns in namespaces {
        out.push_str(&format!("namespace {ns} {{ "));
    }
    out.push_str(&format!("class {class};"));
    for _ in namespaces {
        out.push_str(" }");
    }
    out
}

/// The image's plugin table: every class of every record whose package is in
/// `closure` (RFC-0164 D1's closure rule), sorted by base package and lookup
/// name. A lookup name two records declare under one base package is refused,
/// naming both files.
pub fn table(records: &[Record], closure: &[String]) -> Result<nros_entry_lower::PluginTable> {
    let mut rows: Vec<(nros_entry_lower::PluginRow, &Path)> = Vec::new();
    for r in records.iter().filter(|r| closure.contains(&r.package)) {
        for c in &r.classes {
            if let Some((_, first)) = rows
                .iter()
                .find(|(row, _)| row.base_pkg == r.base_pkg && row.lookup_name == c.lookup_name)
            {
                bail!(
                    "pluginlib: the lookup name `{}` (base package {}) is declared by two plugin \
                     description files:\n  {}\n  {}\nUpstream keeps whichever file it reads \
                     last. Rename one of them.",
                    c.lookup_name,
                    r.base_pkg,
                    first.display(),
                    r.file.display()
                );
            }
            rows.push((
                nros_entry_lower::PluginRow {
                    lookup_name: c.lookup_name.clone(),
                    type_name: c.type_name.clone(),
                    base_class_type: c.base_class_type.clone(),
                    package: r.package.clone(),
                    base_pkg: r.base_pkg.clone(),
                    description: c.description.clone(),
                    library: c.library.clone(),
                    manifest: r.share_path.clone(),
                    type_q: qualified(&c.type_name),
                    base_q: qualified(&c.base_class_type),
                },
                &r.file,
            ));
        }
    }
    let mut rows: Vec<nros_entry_lower::PluginRow> = rows.into_iter().map(|(r, _)| r).collect();
    rows.sort_by(|a, b| (&a.base_pkg, &a.lookup_name).cmp(&(&b.base_pkg, &b.lookup_name)));
    let mut forward_decls: Vec<String> = rows
        .iter()
        .flat_map(|r| [forward_decl(&r.type_name), forward_decl(&r.base_class_type)])
        .collect();
    forward_decls.sort();
    forward_decls.dedup();
    Ok(nros_entry_lower::PluginTable {
        rows,
        forward_decls,
    })
}

/// The records `dirs`' packages would write, read from each package's
/// `CMakeLists.txt`: every `pluginlib_export_plugin_description_file(<base>
/// <file>)` call whose two arguments are literal. For a probe, which is
/// rendered before its configure runs; an image reads the records the
/// configure wrote. A call with a variable in it is not readable here and is
/// skipped, so a probe of such a package misses its plugins loudly at run
/// time rather than guessing.
pub fn workspace_records(dirs: &[(String, PathBuf)]) -> Result<Vec<Record>> {
    let mut out = Vec::new();
    for (pkg, dir) in dirs {
        let Ok(text) = crate::configure_stamp::read_external(&dir.join("CMakeLists.txt")) else {
            continue;
        };
        let mut rest = text.as_str();
        while let Some(at) = rest.find("pluginlib_export_plugin_description_file") {
            rest = &rest[at + "pluginlib_export_plugin_description_file".len()..];
            let Some(args) = rest
                .trim_start()
                .strip_prefix('(')
                .and_then(|a| a.split_once(')'))
                .map(|(a, _)| a)
            else {
                continue;
            };
            let args: Vec<&str> = args
                .split_whitespace()
                .map(|a| a.trim_matches('"'))
                .collect();
            if args.len() != 2 || args.iter().any(|a| a.contains("${")) {
                continue;
            }
            let file = dir.join(args[1]);
            out.push(record(
                args[0],
                pkg,
                &file,
                &format!("share/{pkg}/{}", args[1]),
            )?);
        }
    }
    Ok(out)
}

/// Write the image's plugin table as `table.json`, for the post-build report.
pub fn write_table_json(path: &Path, table: &nros_entry_lower::PluginTable) -> Result<()> {
    write_json(path, table)
}

fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = format!("{}\n", serde_json::to_string_pretty(value)?);
    if std::fs::read_to_string(path).ok().as_deref() == Some(text.as_str()) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)?;
    Ok(())
}

/// The schema of `report.json`.
pub const REPORT_SCHEMA: u32 = 1;

/// What one plugin library contributes to the image, from the link map.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LibraryBytes {
    pub library: String,
    /// `text + data + bss`; `None` when the map names no input of the
    /// library's archive, with `reason` saying so.
    pub bytes: Option<u64>,
    pub text: u64,
    pub data: u64,
    pub bss: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One linked plugin, as the report lists it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReportedPlugin {
    pub lookup_name: String,
    #[serde(rename = "type")]
    pub type_name: String,
    pub base_class_type: String,
    pub package: String,
    pub library: String,
}

/// `report.json`: every linked plugin, and what each library costs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Report {
    pub schema: u32,
    pub plugins: Vec<ReportedPlugin>,
    pub libraries: Vec<LibraryBytes>,
}

/// Which of text, data and bss an input section is, or `None` for one that
/// occupies no memory in the image (debug, comments, notes).
fn section_kind(name: &str) -> Option<usize> {
    let starts = |p: &[&str]| {
        p.iter()
            .any(|q| name == *q || name.starts_with(&format!("{q}.")))
    };
    if starts(&[
        ".text",
        ".rodata",
        ".eh_frame",
        ".gcc_except_table",
        ".init_array",
        ".fini_array",
        ".ctors",
        ".dtors",
    ]) {
        Some(0)
    } else if starts(&[".data", ".tdata"]) {
        Some(1)
    } else if starts(&[".bss", ".tbss"]) || name == "COMMON" {
        Some(2)
    } else {
        None
    }
}

/// Each library archive's (text, data, bss) in a GNU ld link map, keyed by
/// the archive's file name (`lib<target>.a`). Only the memory map part is
/// read (the discarded sections come before it), and only input sections
/// placed at a non-zero address.
fn map_bytes(map: &str) -> std::collections::BTreeMap<String, [u64; 3]> {
    let mut out: std::collections::BTreeMap<String, [u64; 3]> = Default::default();
    let Some(at) = map.find("Linker script and memory map") else {
        return out;
    };
    let hex = |t: &str| {
        t.strip_prefix("0x")
            .and_then(|h| u64::from_str_radix(h, 16).ok())
    };
    let mut pending: Option<String> = None;
    for line in map[at..].lines() {
        if !line.starts_with(' ') {
            pending = None;
            continue;
        }
        let toks: Vec<&str> = line.split_whitespace().collect();
        // ` .text.name` alone: its address, size and file are on the next line.
        if toks.len() == 1 && toks[0].starts_with('.') {
            pending = Some(toks[0].to_string());
            continue;
        }
        let (name, rest) = match (toks.first().and_then(|t| hex(t)), pending.take()) {
            (Some(_), Some(name)) => (name, &toks[..]),
            _ if toks.len() == 4 => (toks[0].to_string(), &toks[1..]),
            _ => continue,
        };
        let (Some(addr), Some(size), Some(file)) = (
            rest.first().and_then(|t| hex(t)),
            rest.get(1).and_then(|t| hex(t)),
            rest.get(2),
        ) else {
            continue;
        };
        let (Some(kind), true) = (section_kind(&name), addr != 0) else {
            continue;
        };
        let Some(archive) = file.split_once('(').map(|(a, _)| a) else {
            continue;
        };
        let base = archive.rsplit('/').next().unwrap_or(archive);
        out.entry(base.to_string()).or_default()[kind] += size;
    }
    out
}

/// The report for `table`, with each library's bytes from `map`.
pub fn report(table: &nros_entry_lower::PluginTable, map: &str) -> Report {
    let bytes = map_bytes(map);
    let mut libs: Vec<&str> = table.rows.iter().map(|r| r.library.as_str()).collect();
    libs.sort();
    libs.dedup();
    Report {
        schema: REPORT_SCHEMA,
        plugins: table
            .rows
            .iter()
            .map(|r| ReportedPlugin {
                lookup_name: r.lookup_name.clone(),
                type_name: r.type_name.clone(),
                base_class_type: r.base_class_type.clone(),
                package: r.package.clone(),
                library: r.library.clone(),
            })
            .collect(),
        libraries: libs
            .into_iter()
            .map(|lib| match bytes.get(&format!("lib{lib}.a")) {
                Some([t, d, b]) => LibraryBytes {
                    library: lib.to_string(),
                    bytes: Some(t + d + b),
                    text: *t,
                    data: *d,
                    bss: *b,
                    reason: None,
                },
                None => LibraryBytes {
                    library: lib.to_string(),
                    reason: Some(format!(
                        "the link map names no input of lib{lib}.a: a library that is not a \
                         static archive, or a linker whose map this reader does not know"
                    )),
                    ..LibraryBytes::default()
                },
            })
            .collect(),
    }
}

/// Write `report.json`.
pub fn write_report(path: &Path, report: &Report) -> Result<()> {
    write_json(path, report)
}

/// One line per plugin, as the build prints them.
pub fn report_lines(report: &Report) -> Vec<String> {
    report
        .plugins
        .iter()
        .map(|p| {
            let lib = report.libraries.iter().find(|l| l.library == p.library);
            let cost = match lib {
                Some(LibraryBytes {
                    bytes: Some(n),
                    text,
                    data,
                    bss,
                    ..
                }) => format!("{n} B (text {text}, data {data}, bss {bss}), its library's"),
                Some(LibraryBytes {
                    reason: Some(r), ..
                }) => r.clone(),
                _ => "not in the report".to_string(),
            };
            format!(
                "nano-ros: plugin {} ({}, base {}) in {}: {cost}",
                p.lookup_name, p.type_name, p.base_class_type, p.library
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &str = r#"<class_libraries>
  <library path="polygon_plugins">
    <class name="polygon_plugins/square" type="polygon_plugins::Square"
           base_class_type="polygon_base::RegularPolygon">
      <description>A square &amp; nothing else.</description>
    </class>
    <class type="polygon_plugins::Triangle" base_class_type="polygon_base::RegularPolygon"/>
  </library>
  <library path="hex_plugins">
    <class name="hex" type="::hex::Hexagon" base_class_type="polygon_base::RegularPolygon">
      <description><![CDATA[Six <sides>.]]></description>
    </class>
  </library>
</class_libraries>"#;

    #[test]
    fn upstreams_schema_parses_with_its_defaults() {
        let c = parse(TWO, "plugins.xml").unwrap();
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].lookup_name, "polygon_plugins/square");
        assert_eq!(c[0].description, "A square & nothing else.");
        assert_eq!(c[0].library, "polygon_plugins");
        assert_eq!(
            c[1].lookup_name, "polygon_plugins::Triangle",
            "no name: the type"
        );
        assert_eq!(c[1].description, NO_DESCRIPTION);
        assert_eq!(c[2].type_name, "::hex::Hexagon");
        assert_eq!(c[2].library, "hex_plugins");
        assert_eq!(c[2].description, "Six <sides>.");

        let one = r#"<library path="l"><class type="a::B" base_class_type="a::Base"/></library>"#;
        assert_eq!(parse(one, "f").unwrap().len(), 1, "a <library> root");
    }

    #[test]
    fn a_broken_or_unknown_document_is_refused_with_upstreams_message() {
        let e = parse("", "p.xml").unwrap_err().to_string();
        assert!(
            e.starts_with("XML Document 'p.xml' has no Root Element"),
            "{e}"
        );
        let e = parse("<library path=\"l\">", "p.xml")
            .unwrap_err()
            .to_string();
        assert!(e.contains("has no Root Element"), "{e}");
        let e = parse("<plugins/>", "p.xml").unwrap_err().to_string();
        assert!(
            e.contains("must have either \"library\" or \"class_libraries\""),
            "{e}"
        );
        let e = parse(
            r#"<library><class type="a::B" base_class_type="a::C"/></library>"#,
            "p.xml",
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("has no `path`"), "{e}");
        let e = parse(
            r#"<library path="l"><class base_class_type="a::C"/></library>"#,
            "p.xml",
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("Attribute 'type' in class tag is missing"),
            "{e}"
        );
        let e = parse(
            r#"<library path="l"><class type="a::B"/></library>"#,
            "p.xml",
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("Attribute 'base_class_type' in class tag is missing"),
            "{e}"
        );
    }

    #[test]
    fn a_type_that_cannot_be_forward_declared_is_refused_naming_the_file_and_class() {
        for bad in [
            "ns::Box<int>",
            "ns::Box< double >",
            "ns:: Box",
            "ns::",
            "1ns::A",
            "",
        ] {
            assert!(!declarable(bad), "{bad:?}");
        }
        for good in ["A", "ns::A", "::ns::inner::A_2", "_x::_y"] {
            assert!(declarable(good), "{good:?}");
        }
        let xml = r#"<library path="l"><class type="ns::Box&lt;int&gt;" base_class_type="ns::Base"/></library>"#;
        let e = parse(xml, "share/p/plugins.xml").unwrap_err().to_string();
        assert!(
            e.contains("share/p/plugins.xml: class `ns::Box<int>`: its type"),
            "{e}"
        );
        let xml =
            r#"<library path="l"><class type="ns::A" base_class_type="ns::Base<T>"/></library>"#;
        let e = parse(xml, "p.xml").unwrap_err().to_string();
        assert!(e.contains("its base_class_type `ns::Base<T>`"), "{e}");
    }

    #[test]
    fn a_prefix_is_read_through_its_markers() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        let idx = p.join("share/ament_index/resource_index/polygon_base__pluginlib__plugin");
        std::fs::create_dir_all(&idx).unwrap();
        std::fs::create_dir_all(p.join("share/polygon_plugins")).unwrap();
        std::fs::write(p.join("share/polygon_plugins/plugins.xml"), TWO).unwrap();
        std::fs::write(
            idx.join("polygon_plugins"),
            "share/polygon_plugins/plugins.xml\n",
        )
        .unwrap();
        std::fs::write(idx.join("outside"), "share/missing.xml\n").unwrap();
        let r = prefix_records(p, &["polygon_plugins".to_string()]).unwrap();
        assert_eq!(r.len(), 1, "only the packages asked for");
        assert_eq!(r[0].base_pkg, "polygon_base");
        assert_eq!(r[0].share_path, "share/polygon_plugins/plugins.xml");
        assert_eq!(r[0].classes.len(), 3);
        assert!(prefix_records(&p.join("nope"), &[]).unwrap().is_empty());
    }

    fn rec(pkg: &str, base: &str, xml: &str, file: &str) -> Record {
        Record {
            schema: RECORD_SCHEMA,
            base_pkg: base.into(),
            package: pkg.into(),
            file: file.into(),
            share_path: format!("share/{pkg}/plugins.xml"),
            classes: parse(xml, file).unwrap(),
        }
    }

    #[test]
    fn the_table_keeps_the_closure_and_declares_every_class() {
        let records = vec![
            rec("polygon_plugins", "polygon_base", TWO, "/w/a.xml"),
            rec(
                "other_plugins",
                "polygon_base",
                r#"<library path="o"><class type="o::X" base_class_type="polygon_base::RegularPolygon"/></library>"#,
                "/w/o.xml",
            ),
        ];
        let closure = vec!["pluginlib".to_string(), "polygon_plugins".to_string()];
        assert!(needs_table(&closure));
        assert!(!needs_table(&["rclcpp".to_string()]));
        let t = table(&records, &closure).unwrap();
        let names: Vec<&str> = t.rows.iter().map(|r| r.lookup_name.as_str()).collect();
        assert_eq!(
            names,
            ["hex", "polygon_plugins/square", "polygon_plugins::Triangle"]
        );
        assert_eq!(t.rows[0].type_q, "::hex::Hexagon", "one leading ::");
        assert_eq!(t.rows[1].base_q, "::polygon_base::RegularPolygon");
        assert_eq!(t.rows[1].manifest, "share/polygon_plugins/plugins.xml");
        assert!(
            t.forward_decls
                .contains(&"namespace hex { class Hexagon; }".to_string())
        );
        assert!(
            t.forward_decls
                .contains(&"namespace polygon_base { class RegularPolygon; }".to_string())
        );
        assert_eq!(
            t.forward_decls
                .iter()
                .filter(|d| d.contains("RegularPolygon"))
                .count(),
            1,
            "each class once"
        );
        assert_eq!(forward_decl("A"), "class A;");
        assert_eq!(
            forward_decl("a::b::C"),
            "namespace a { namespace b { class C; } }"
        );
    }

    #[test]
    fn a_lookup_name_two_records_declare_is_refused_naming_both() {
        let records = vec![
            rec("p1", "polygon_base", TWO, "/w/a.xml"),
            rec("p2", "polygon_base", TWO, "/w/b.xml"),
        ];
        let closure = vec!["p1".to_string(), "p2".to_string()];
        let e = table(&records, &closure).unwrap_err().to_string();
        assert!(
            e.contains("`polygon_plugins/square` (base package polygon_base)"),
            "{e}"
        );
        assert!(e.contains("/w/a.xml") && e.contains("/w/b.xml"), "{e}");
        assert_eq!(table(&records, &["p1".to_string()]).unwrap().rows.len(), 3);
    }

    #[test]
    fn a_probe_reads_the_literal_export_calls() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("polygon_plugins");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("plugins.xml"), TWO).unwrap();
        std::fs::write(
            d.join("CMakeLists.txt"),
            "project(polygon_plugins)\npluginlib_export_plugin_description_file(polygon_base \"plugins.xml\")\n\
             pluginlib_export_plugin_description_file(${BASE} plugins.xml)\n",
        )
        .unwrap();
        let r = workspace_records(&[("polygon_plugins".to_string(), d)]).unwrap();
        assert_eq!(r.len(), 1, "the call with a variable is skipped");
        assert_eq!(r[0].share_path, "share/polygon_plugins/plugins.xml");
        assert_eq!(r[0].classes.len(), 3);
    }

    const MAP: &str = "Archive member included to satisfy reference by file (symbol)

Discarded input sections

 .text          0x0000000000000000       0x99 /b/libpolygon_plugins.a(square.cpp.o)

Linker script and memory map

LOAD /b/libpolygon_plugins.a
.text           0x0000000000401000     0x2000
 .text          0x0000000000401100       0x40 /b/libpolygon_plugins.a(square.cpp.o)
 .text._ZN15polygon_plugins6Square4areaEv
                0x0000000000401140       0x18 /b/libpolygon_plugins.a(square.cpp.o)
                0x0000000000401140                polygon_plugins::Square::area()
 .text          0x0000000000401200       0x10 /b/libother.a(o.cpp.o)
 *fill*         0x0000000000401210        0x8 
.rodata         0x0000000000402000      0x100
 .rodata        0x0000000000402000        0x8 /b/libpolygon_plugins.a(square.cpp.o)
.data           0x0000000000403000       0x10
 .data          0x0000000000403000        0x4 /b/libpolygon_plugins.a(square.cpp.o)
.bss            0x0000000000404000       0x20
 .bss           0x0000000000404000        0x2 /b/libpolygon_plugins.a(square.cpp.o)
 .debug_info    0x0000000000000000      0x500 /b/libpolygon_plugins.a(square.cpp.o)
";

    #[test]
    fn each_librarys_bytes_come_from_the_map() {
        let b = map_bytes(MAP);
        assert_eq!(b["libpolygon_plugins.a"], [0x40 + 0x18 + 0x8, 0x4, 0x2]);
        assert_eq!(b["libother.a"], [0x10, 0, 0]);
        let closure = vec!["polygon_plugins".to_string()];
        let t = table(
            &[rec("polygon_plugins", "polygon_base", TWO, "/w/a.xml")],
            &closure,
        )
        .unwrap();
        let r = report(&t, MAP);
        assert_eq!(r.plugins.len(), 3);
        let poly = r
            .libraries
            .iter()
            .find(|l| l.library == "polygon_plugins")
            .unwrap();
        assert_eq!(poly.bytes, Some(0x60 + 0x4 + 0x2));
        let hex = r
            .libraries
            .iter()
            .find(|l| l.library == "hex_plugins")
            .unwrap();
        assert_eq!(hex.bytes, None, "absent from the map: no bytes, never 0");
        assert!(hex.reason.as_deref().unwrap().contains("libhex_plugins.a"));
        let lines = report_lines(&r);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("plugin polygon_plugins/square")
                    && l.contains("in polygon_plugins: 102 B (text 96, data 4, bss 2)")),
            "{lines:?}"
        );
        assert!(map_bytes("no map here").is_empty());
    }

    #[test]
    fn a_record_is_rewritten_only_when_it_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("plugins.xml");
        std::fs::write(&f, TWO).unwrap();
        let r = record(
            "polygon_base",
            "polygon_plugins",
            &f,
            "share/polygon_plugins/plugins.xml",
        )
        .unwrap();
        let out = tmp.path().join("rec/r.json");
        write_record(&out, &r).unwrap();
        let back: Record = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(back, r);
        let before = std::fs::metadata(&out).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_record(&out, &r).unwrap();
        assert_eq!(std::fs::metadata(&out).unwrap().modified().unwrap(), before);
    }
}

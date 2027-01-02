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
    let text = format!("{}\n", serde_json::to_string_pretty(record)?);
    if std::fs::read_to_string(path).ok().as_deref() == Some(text.as_str()) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)?;
    Ok(())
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

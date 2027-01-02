//! Writing the levels a compilation built, for a reviewer to read.
//!
//! Every compilation writes each level, and the report, as JSON with a
//! versioned schema: `<image>.<tir|dir|rir|report>.json`. Writing them always,
//! rather than when asked, means the files are a product of the build like
//! any other, current whenever the image is, so no request has to reach the
//! compiler and no rebuild has to be forced to answer one.
//!
//! The text a reviewer reads is rendered from those files
//! ([`render_text`]), by whoever reads them; `nros build --emit` and
//! `nros check --emit` do. Both forms are deterministic: every level holds its
//! collections in a stable order, so two compilations of one image write the
//! same bytes and render the same text.
//!
//! The text is stable within a release and is not an interchange format;
//! nothing should parse it. The JSON carries [`SCHEMA_VERSION`], which moves
//! whenever a field is renamed or removed.
//!
//! An enum value in the JSON has a stable wire name, never the Rust variant
//! name: a value without data is a snake_case string (`"declared"`), and a
//! value with data an object whose `kind` is its snake_case name
//! (`{"kind": "meets", "r_us": 2000}`). Changing a wire name moves
//! [`SCHEMA_VERSION`] like renaming a field.

// RFC-0151 D7 (emission) and R8 (text beside versioned JSON); M2-2 and M2-2b
// of #6327. M2-2b: JSON always, text rendered by the CLI.

use crate::Compilation;
use serde_json::{Map, Value, json};

/// The version of the JSON every emitted file carries. Raised when a field
/// is renamed, removed or changes meaning; adding a field keeps it. An added
/// enum value keeps it too when no reader interprets that field, and a test
/// pins that (a reader that does interpret it would misread the new value,
/// so that case raises it).
// 2: enum values took stable snake_case wire names (#6669).
// 3: an rta outcome with no bound is `unbounded` (its missing facts) or
// `refused` (a construct and a rule), never `unanalysable` (#6711).
// 4: the report lists `assumptions` (#6819). Raised for an added field, because
// an older safety report without the list would read as assuming nothing.
// 5: an assumption's `issue` is `null` for one the image states and no check
// replaces (#6767), which a reader of 4 would print as an issue number.
// 6: the RMW's locks moved from the realized level (`rir.rmw_locks`) to the
// dispatch level's shared resources (`dir.resources.rmw_locks`), beside the
// new `dir.clusters` (#6327, RFC-0151 D13/D14).
pub const SCHEMA_VERSION: u32 = 6;

/// Something a compilation can write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Emit {
    /// The timing level.
    Tir,
    /// The dispatch level.
    Dir,
    /// The realized level.
    Rir,
    /// The compilation's findings, each at its level, and the analyses that
    /// ran.
    Report,
}

impl Emit {
    /// Every emission, in lowering order.
    pub const ALL: [Emit; 4] = [Emit::Tir, Emit::Dir, Emit::Rir, Emit::Report];

    /// Its name on the command line and in file names.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Emit::Tir => "tir",
            Emit::Dir => "dir",
            Emit::Rir => "rir",
            Emit::Report => "report",
        }
    }

    /// Parse a comma-separated list such as `tir,dir,rir,report`. The result
    /// is in lowering order with no repeats; an empty list or an unknown name
    /// is refused, naming the names there are.
    pub fn parse_list(list: &str) -> Result<Vec<Emit>, String> {
        let mut out = Vec::new();
        for name in list.split(',').map(str::trim) {
            let Some(e) = Emit::from_name(name) else {
                return Err(format!(
                    "`{name}` is not something the real-time compiler can emit; use a \
                     comma-separated list of {}",
                    Emit::ALL.map(Emit::name).join(", ")
                ));
            };
            if !out.contains(&e) {
                out.push(e);
            }
        }
        out.sort();
        Ok(out)
    }

    fn from_name(name: &str) -> Option<Emit> {
        Emit::ALL.into_iter().find(|e| e.name() == name)
    }

    /// The file a compilation writes this emission of `image` to.
    #[must_use]
    pub fn file_name(self, image: &str) -> String {
        format!("{image}.{}.json", self.name())
    }

    /// The image and emission a file name written by [`Emit::file_name`]
    /// names, or `None` for any other file.
    #[must_use]
    pub fn parse_file_name(file_name: &str) -> Option<(&str, Emit)> {
        let stem = file_name.strip_suffix(".json")?;
        let (image, what) = stem.rsplit_once('.')?;
        (!image.is_empty())
            .then_some(())
            .and(Emit::from_name(what).map(|e| (image, e)))
    }
}

/// One file to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Emitted {
    /// Its file name, [`Emit::file_name`].
    pub file_name: String,
    /// Its whole contents.
    pub contents: String,
}

/// Where a road writes a compilation's levels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelsTo {
    /// The directory, created when missing.
    pub dir: std::path::PathBuf,
    /// The image the files are named after.
    pub image: String,
    /// The sha256 of the SystemModel file the levels are derived from,
    /// lowercase hex, when the road read one. The tir level records it as
    /// `model_sha256` (`null` when unknown), so a consumer that pairs the
    /// levels with a model (the trace reducer) can refuse a different one.
    // GitHub #7587.
    pub model_sha256: Option<String>,
}

impl LevelsTo {
    // RFC-0154 D8a.
    /// Where the per-build certificate of `image` is written:
    /// `<image>.certificate.jsonl` in the levels' own directory, so it is
    /// regenerated and cleared with them and never written outside the
    /// directory the road named.
    #[must_use]
    pub fn certificate_path(&self) -> std::path::PathBuf {
        self.dir.join(format!("{}.certificate.jsonl", self.image))
    }

    /// Where the checker's answers on the certificate are kept.
    #[must_use]
    pub fn answers_path(&self) -> std::path::PathBuf {
        self.dir
            .join(format!("{}.certificate.answers.jsonl", self.image))
    }

    /// Where the verdict on each callback's bound is written
    /// ([`crate::certify::CallbackCheck`]).
    #[must_use]
    pub fn verdicts_path(&self) -> std::path::PathBuf {
        self.dir
            .join(format!("{}.certificate.verdicts.json", self.image))
    }

    /// The name of the marker a run leaves while it has not yet written or
    /// cleared `image`'s levels.
    #[must_use]
    pub fn pending_file_name(image: &str) -> String {
        format!("{image}.pending")
    }

    fn pending(&self) -> std::path::PathBuf {
        self.dir.join(Self::pending_file_name(&self.image))
    }

    /// Mark this image's levels as not yet written by the run that is
    /// starting. Writing them ([`Compilation::write_levels`]) or clearing
    /// them ([`Self::clear`]) removes the mark, so a mark still there means
    /// the last run stopped before the compiler ran, and whatever levels the
    /// directory holds are from an earlier run. A reader says so rather than
    /// passing them off as current. The levels themselves are left in place,
    /// so an unchanged level keeps its timestamp.
    pub fn begin(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.pending(), "")
    }

    fn end(&self) -> std::io::Result<()> {
        match std::fs::remove_file(self.pending()) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        }
    }

    /// Remove any level of this image a previous compilation wrote, and the
    /// mark of [`Self::begin`]. A road whose compiler did not run this time
    /// calls it, so the directory never holds levels of a schedule the image
    /// no longer has.
    pub fn clear(&self) -> std::io::Result<()> {
        for path in Emit::ALL
            .into_iter()
            .map(|e| self.dir.join(e.file_name(&self.image)))
            .chain([
                self.certificate_path(),
                self.answers_path(),
                self.verdicts_path(),
            ])
        {
            match std::fs::remove_file(path) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
        }
        self.end()
    }
}

impl Compilation {
    /// Write every file of [`Self::level_files`] into `to.dir`, leaving a
    /// file whose contents are unchanged untouched, so an unchanged level
    /// keeps its timestamp. Returns the paths, in lowering order.
    pub fn write_levels(&self, to: &LevelsTo) -> std::io::Result<Vec<std::path::PathBuf>> {
        std::fs::create_dir_all(&to.dir)?;
        let mut paths = Vec::new();
        for f in self.level_files_from(&to.image, to.model_sha256.as_deref()) {
            let path = to.dir.join(&f.file_name);
            if std::fs::read(&path).ok().as_deref() != Some(f.contents.as_bytes()) {
                std::fs::write(&path, &f.contents)?;
            }
            paths.push(path);
        }
        // RFC-0154 D8a: the certificate, regenerated with the levels; a
        // compilation whose fixed point did not run leaves none behind. It
        // is not a level, so it is not in the returned paths.
        let cert = to.certificate_path();
        match self.certificate_jsonl() {
            Some(text) => {
                if std::fs::read(&cert).ok().as_deref() != Some(text.as_bytes()) {
                    std::fs::write(&cert, &text)?;
                }
            }
            None => match std::fs::remove_file(&cert) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
                _ => {}
            },
        }
        to.end()?;
        Ok(paths)
    }

    /// The JSON value of `what`. A level the compilation never built (the
    /// level above it stopped) is `null`, so a reader can tell "not built"
    /// from "built empty".
    #[must_use]
    pub fn emit_json(&self, what: Emit) -> Value {
        let body = match what {
            Emit::Tir => to_value(&self.ir.tir),
            Emit::Dir => self.ir.dir.as_ref().map_or(Value::Null, to_value),
            Emit::Rir => self.ir.rir.as_ref().map_or(Value::Null, to_value),
            Emit::Report => self.report_value(),
        };
        sorted(json!({
            "schema": format!("nros-rt-{}", what.name()),
            "version": SCHEMA_VERSION,
            "safety": self.safety,
            what.name(): body,
        }))
    }

    /// The text of `what`: [`render_text`] of [`Self::emit_json`], so it is
    /// the same text a reader renders from the written file.
    #[must_use]
    pub fn emit_text(&self, what: Emit) -> String {
        render_text(&self.emit_json(what)).expect("this compiler's own JSON always renders")
    }

    /// The JSON file of every emission, named after `image`, in lowering
    /// order, from no stated model.
    #[must_use]
    pub fn level_files(&self, image: &str) -> Vec<Emitted> {
        self.level_files_from(image, None)
    }

    /// [`Self::level_files`] for levels derived from the SystemModel file
    /// whose sha256 is `model_sha256`: the tir level records it, `null` when
    /// unknown (GitHub #7587).
    #[must_use]
    pub fn level_files_from(&self, image: &str, model_sha256: Option<&str>) -> Vec<Emitted> {
        Emit::ALL
            .into_iter()
            .map(|e| {
                let mut v = self.emit_json(e);
                if e == Emit::Tir {
                    v["model_sha256"] = model_sha256.map_or(Value::Null, |h| json!(h));
                }
                let mut json = serde_json::to_string_pretty(&sorted(v))
                    .expect("a JSON value always serialises");
                json.push('\n');
                Emitted {
                    file_name: e.file_name(image),
                    contents: json,
                }
            })
            .collect()
    }

    fn report_value(&self) -> Value {
        let findings: Vec<Value> = self
            .diagnostics
            .iter()
            .map(|d| {
                let e = d.diag.entry();
                json!({
                    "code": e.code,
                    "lint": e.lint.map(|l| l.name),
                    "level": d.level.as_str(),
                    "subject": d.subject,
                    "message": d.message,
                    "help": d.help.unwrap_or(e.remedy),
                })
            })
            .collect();
        let assumptions: Vec<Value> = self
            .assumptions()
            .iter()
            .map(|a| {
                let mut v = json!({"text": a.text, "checked": false, "issue": a.issue});
                // GitHub #7966: an assumption the image accepted itself, by
                // lowering a safety refusal with a reason. Adding the field
                // keeps `SCHEMA_VERSION`.
                if let Some(r) = &a.accepted {
                    v["accepted"] = json!(r);
                }
                v
            })
            .collect();
        // The response-time verdicts, one entry per core, for the views to
        // read: `null` when the analysis did not run (a level above it
        // stopped). Adding the field keeps `SCHEMA_VERSION`.
        let rta = self
            .results
            .get::<Vec<nros_orchestration_ir::rta::CoreVerdicts>>("rta")
            .map_or(Value::Null, to_value);
        // GitHub #6329 (RFC-0151 M5): the chain verdicts, one entry per
        // input route, each with its judgement against the chain's
        // `max_latency`, for the waterfall view. `null` when `chain-compose`
        // did not run. Adding the field keeps `SCHEMA_VERSION`.
        let chains = self
            .results
            .get::<Vec<nros_rt_passes::chain::verdict::RouteVerdict>>("chain-compose")
            .map_or(Value::Null, |routes| {
                Value::Array(
                    routes
                        .iter()
                        .map(|r| {
                            let mut v = to_value(r);
                            v["judged"] = to_value(&r.judged());
                            v
                        })
                        .collect(),
                )
            });
        // GitHub #6330 (RFC-0151 M6): how far each stated C can grow, one
        // entry per core, for the sensitivity view. `null` when the fixed
        // point did not run. Adding the field keeps `SCHEMA_VERSION`.
        let sensitivity = self
            .results
            .get::<Option<nros_rt_passes::fixed_point::FixedPoint>>("fixed-point")
            .and_then(Option::as_ref)
            .map_or(Value::Null, |fp| to_value(&fp.sensitivity));
        // RFC-0154 D8a: per core, the certificate case's id, or why the core
        // has none. `null` when the fixed point did not run. Adding the
        // field keeps `SCHEMA_VERSION`.
        let certificate = self.certificate_cores().map_or(Value::Null, |cores| {
            Value::Array(
                cores
                    .iter()
                    .map(|c| match &c.case {
                        Ok(cert) => json!({
                            "core": c.core,
                            "case": serde_json::from_str::<Value>(&cert.line)
                                .ok()
                                .and_then(|v| v.get("id").cloned()),
                        }),
                        Err(e) => json!({ "core": c.core, "no_case": e.reason }),
                    })
                    .collect(),
            )
        });
        json!({
            "passes": self.results.names().collect::<Vec<_>>(),
            "findings": findings,
            "assumptions": assumptions,
            "rta": rta,
            "chains": chains,
            "sensitivity": sensitivity,
            "certificate": certificate,
        })
    }

    // RFC-0154 D8a.
    /// The certificate's cores, when the fixed point ran.
    fn certificate_cores(&self) -> Option<&[nros_orchestration_ir::rta::CoreCase]> {
        self.results
            .get::<Option<nros_rt_passes::fixed_point::FixedPoint>>("fixed-point")
            .and_then(Option::as_ref)
            .map(|fp| fp.certificates.as_slice())
    }

    /// Check the certificate [`Self::write_levels`] wrote with `checker`,
    /// keep its answers beside it, and write the verdict on each callback's
    /// bound. With no checker (`None`), every bound is analysed, naming how
    /// to get one. `Ok(None)` when the fixed point did not run, so there is
    /// no certificate. A checker that refuses a case is an error: the
    /// encoder wrote what the checker cannot read, and the build stops.
    pub fn check_certificate(
        &self,
        to: &LevelsTo,
        checker: Option<&std::path::Path>,
    ) -> Result<Option<Vec<crate::certify::CallbackCheck>>, crate::certify::CheckError> {
        let (Some(cores), Some(jsonl), Some(fp)) = (
            self.certificate_cores(),
            self.certificate_jsonl(),
            self.results
                .get::<Option<nros_rt_passes::fixed_point::FixedPoint>>("fixed-point")
                .and_then(Option::as_ref),
        ) else {
            return Ok(None);
        };
        let io = crate::certify::CheckError::Run;
        let checks = match checker {
            Some(c) => {
                let answers = crate::certify::run_checker(c, &jsonl)?;
                let text: String = answers.iter().map(|a| format!("{a}\n")).collect();
                std::fs::write(to.answers_path(), text).map_err(io)?;
                crate::certify::verdicts(
                    cores,
                    &fp.verdicts,
                    self.system_certificate().as_ref(),
                    Ok(&answers),
                )
            }
            None => {
                match std::fs::remove_file(to.answers_path()) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
                    _ => {}
                }
                crate::certify::verdicts(
                    cores,
                    &fp.verdicts,
                    None,
                    Err(
                        "no certificate checker was run: provision ros-contract's `rta-check` \
                         with `nros setup --tool rta-check`",
                    ),
                )
            }
        };
        let text = serde_json::to_string_pretty(&checks).expect("serialisable") + "\n";
        std::fs::write(to.verdicts_path(), text).map_err(io)?;
        Ok(Some(checks))
    }

    /// The cores' cases as one format-6 system, when an in-image callback
    /// feeds a stream the system can state.
    #[must_use]
    pub fn system_certificate(&self) -> Option<nros_orchestration_ir::rta::SystemCertificate> {
        nros_orchestration_ir::rta::system_certificate(
            self.certificate_cores()?,
            "system",
            nros_orchestration_ir::rta::CERTIFICATE_PRODUCER,
        )
    }

    /// The per-build certificate: `rta-check`'s input, one
    /// line per core that has a case. `None` when the fixed point did not
    /// run; a core with no case writes no line, and the report says why.
    #[must_use]
    pub fn certificate_jsonl(&self) -> Option<String> {
        let cores = self.certificate_cores()?;
        // RFC-0154 D8a (format 6): with a stream to state, the cases go as
        // one system, so the streams prove the releases they carry.
        if let Some(sys) = self.system_certificate() {
            return Some(format!("{}\n", sys.line));
        }
        Some(
            cores
                .iter()
                .filter_map(|c| c.case.as_ref().ok())
                .map(|cert| format!("{}\n", cert.line))
                .collect(),
        )
    }
}

/// The text of one written level: its JSON, as [`Compilation::emit_json`]
/// returns it and a compilation writes it, laid out one fact per line for a
/// reviewer to read and diff. Refused, saying why, for JSON that is not a
/// level or that a different [`SCHEMA_VERSION`] wrote.
pub fn render_text(value: &Value) -> Result<String, String> {
    let schema = value["schema"]
        .as_str()
        .ok_or("it has no `schema`, so it is not a level the real-time compiler wrote")?;
    let what = schema
        .strip_prefix("nros-rt-")
        .and_then(Emit::from_name)
        .ok_or_else(|| format!("`{schema}` is not a level the real-time compiler writes"))?;
    match value["version"].as_u64() {
        Some(v) if v == u64::from(SCHEMA_VERSION) => {}
        Some(v) => {
            return Err(format!(
                "it is format {v}, and this nros reads format {SCHEMA_VERSION}; rebuild the \
                 image with this nros to rewrite it"
            ));
        }
        None => return Err("it has no `version`".into()),
    }
    let mut out = format!(
        "# nano-ros real-time compiler: the {} ({}), format {SCHEMA_VERSION}\n",
        what.title(),
        what.name()
    );
    out.push_str(&format!("safety: {}\n", scalar(&value["safety"])));
    if let Some(h) = value["model_sha256"].as_str() {
        out.push_str(&format!("model: sha256 {h}\n"));
    }
    match &value[what.name()] {
        Value::Null => out.push_str("not built: the level above it stopped with an error\n"),
        body => write_text(&mut out, &sorted(body.clone()), 0),
    }
    Ok(out)
}

impl Emit {
    fn title(self) -> &'static str {
        match self {
            Emit::Tir => "timing level",
            Emit::Dir => "dispatch level",
            Emit::Rir => "realized level",
            Emit::Report => "report",
        }
    }
}

/// `value` with every object's keys in sorted order. serde_json keeps
/// insertion order when any crate in the build turns on its order-preserving
/// feature, so without this the CLI and the proc macro could write one level
/// in two orders.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

fn to_value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).expect("every level serialises: it holds no map with a non-string key")
}

/// Lay `value` out as indented `key: value` lines, an object's keys in
/// sorted order ([`sorted`]); a list's items are numbered from 0, so a
/// change to one item shows as a change to its lines alone.
fn write_text(out: &mut String, value: &Value, depth: usize) {
    let pad = "  ".repeat(depth);
    match value {
        Value::Object(map) => write_object(out, map, depth),
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                if is_scalar(item) {
                    out.push_str(&format!("{pad}[{i}] {}\n", scalar(item)));
                } else if is_empty(item) {
                    out.push_str(&format!("{pad}[{i}] {}\n", empty(item)));
                } else {
                    out.push_str(&format!("{pad}[{i}]\n"));
                    write_text(out, item, depth + 1);
                }
            }
        }
        scalar_value => out.push_str(&format!("{pad}{}\n", scalar(scalar_value))),
    }
}

fn write_object(out: &mut String, map: &Map<String, Value>, depth: usize) {
    let pad = "  ".repeat(depth);
    for (key, v) in map {
        if is_scalar(v) {
            out.push_str(&format!("{pad}{key}: {}\n", scalar(v)));
        } else if is_empty(v) {
            out.push_str(&format!("{pad}{key}: {}\n", empty(v)));
        } else {
            out.push_str(&format!("{pad}{key}:\n"));
            write_text(out, v, depth + 1);
        }
    }
}

fn is_scalar(v: &Value) -> bool {
    !matches!(v, Value::Object(_) | Value::Array(_))
}

fn is_empty(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

fn empty(v: &Value) -> &'static str {
    if v.is_array() { "[]" } else { "{}" }
}

/// A scalar as one line: a string keeps its quotes only when it would read
/// as something else (empty, padded, or spanning lines).
fn scalar(v: &Value) -> String {
    match v {
        Value::Null => "none".into(),
        Value::String(s) if s.is_empty() || s.trim() != s || s.contains('\n') || s == "none" => {
            Value::String(s.clone()).to_string()
        }
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

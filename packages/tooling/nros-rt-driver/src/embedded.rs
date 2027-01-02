// GitHub #6645 (RFC-0151 D7): the `nros::main!` road's levels.
//! The levels a compilation embeds in the image it is compiled into.
//!
//! `nros::main!` runs the real-time compiler at expansion time, but it cannot
//! write the levels: rust-analyzer and `cargo check` expand it too, in
//! parallel and with no build directory of their own, so nothing it wrote
//! would be the build's. It embeds them instead, in the object it expands
//! into, in a section that is never loaded ([`SECTION`]): `nros build` reads
//! that section out of the cargo artifact and writes the files, with no
//! compilation of its own. So the files are the bytes the macro computed,
//! and there are no inputs on the reading side to drift from the macro's.
//!
//! The section holds one frame per expansion: [`MAGIC`], the JSON of an
//! [`Embedded`], then a NUL. The JSON states [`crate::SCHEMA_VERSION`], so an
//! artifact a different compiler built is refused, never misread.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    Compilation, Emit, LevelsTo, SCHEMA_VERSION,
    certify::{CallbackCheck, VerdictInputs},
};

/// The section the levels are embedded in. It carries no `SHF_ALLOC`
/// flag, so no loadable segment holds it: it costs no flash and no RAM.
pub const SECTION: &str = ".nros_rt_levels";

/// What the embedded JSON's `schema` states.
pub const SCHEMA: &str = "nros-rt-embedded";

/// The bytes each frame starts with.
pub const MAGIC: &[u8] = b"NROS-RT-LEVELS\n";

/// What one expansion embeds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Embedded {
    /// [`SCHEMA`].
    pub schema: String,
    /// [`SCHEMA_VERSION`] of the compiler that embedded it.
    pub version: u32,
    /// `None`: the expansion compiled no schedule, so the image has no
    /// levels, and any an earlier build wrote are removed.
    pub levels: Option<EmbeddedLevels>,
}

/// The levels of one compilation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddedLevels {
    /// Each level's file contents, by [`Emit::name`], in lowering order.
    pub files: Vec<(String, String)>,
    /// The per-build certificate, when the fixed point ran.
    pub certificate: Option<String>,
    /// What checking the certificate needs of the compilation.
    pub verdicts: Option<VerdictInputs>,
}

impl Embedded {
    /// No schedule was compiled.
    #[must_use]
    pub fn none() -> Self {
        Self {
            schema: SCHEMA.to_string(),
            version: SCHEMA_VERSION,
            levels: None,
        }
    }

    /// One frame of the section: [`MAGIC`], the JSON, a NUL.
    #[must_use]
    pub fn frame(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend(serde_json::to_vec(self).expect("serialisable"));
        out.push(0);
        out
    }

    /// The one expansion's levels in a section's bytes. A section with no
    /// frame, or two that differ, or one a different compiler wrote, is
    /// refused, naming `origin`.
    pub fn from_section(bytes: &[u8], origin: &str) -> Result<Self, String> {
        let mut found: Option<Self> = None;
        for frame in bytes.split(|b| *b == 0).filter(|f| !f.is_empty()) {
            let body = frame.strip_prefix(MAGIC).ok_or_else(|| {
                format!("{origin}: the `{SECTION}` section holds something that is not levels")
            })?;
            let raw: serde_json::Value = serde_json::from_slice(body)
                .map_err(|e| format!("{origin}: the embedded levels are not JSON: {e}"))?;
            let schema = raw.get("schema").and_then(serde_json::Value::as_str);
            let version = raw.get("version").and_then(serde_json::Value::as_u64);
            if schema != Some(SCHEMA) || version != Some(u64::from(SCHEMA_VERSION)) {
                return Err(format!(
                    "{origin}: the embedded levels are {} version {}, and this nros reads {SCHEMA} \
                     version {SCHEMA_VERSION}: the artifact was built by a different nano-ros. \
                     Rebuild it",
                    schema.unwrap_or("an unknown schema"),
                    version.map_or_else(|| "?".to_string(), |v| v.to_string())
                ));
            }
            let e: Self = serde_json::from_value(raw)
                .map_err(|e| format!("{origin}: the embedded levels do not read: {e}"))?;
            match &found {
                Some(f) if *f != e => {
                    return Err(format!(
                        "{origin}: the `{SECTION}` section holds the levels of two different \
                         compilations: more than one `nros::main!` was linked in"
                    ));
                }
                _ => found = Some(e),
            }
        }
        found.ok_or_else(|| format!("{origin}: the `{SECTION}` section holds no levels"))
    }

    /// Write the levels into `to` as [`Compilation::write_levels`] writes
    /// them, then check the certificate with `checker` as
    /// [`Compilation::check_certificate`] does, or clear them when the
    /// expansion compiled none. Returns the verdicts, when a certificate was
    /// checked.
    pub fn write(
        &self,
        to: &LevelsTo,
        checker: Option<&Path>,
    ) -> Result<Option<Vec<CallbackCheck>>, String> {
        let io = |e: std::io::Error| format!("{}: {e}", to.dir.display());
        let Some(levels) = &self.levels else {
            to.clear().map_err(io)?;
            return Ok(None);
        };
        std::fs::create_dir_all(&to.dir).map_err(io)?;
        for (name, contents) in &levels.files {
            let emit = Emit::ALL
                .into_iter()
                .find(|e| e.name() == name)
                .ok_or_else(|| format!("the embedded levels name an unknown level `{name}`"))?;
            let path = to.dir.join(emit.file_name(&to.image));
            if std::fs::read(&path).ok().as_deref() != Some(contents.as_bytes()) {
                std::fs::write(&path, contents).map_err(io)?;
            }
        }
        let cert = to.certificate_path();
        match &levels.certificate {
            Some(text) => {
                if std::fs::read(&cert).ok().as_deref() != Some(text.as_bytes()) {
                    std::fs::write(&cert, text).map_err(io)?;
                }
            }
            None => match std::fs::remove_file(&cert) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
                _ => {}
            },
        }
        let checks = match (&levels.certificate, &levels.verdicts) {
            (Some(jsonl), Some(inputs)) => Some(
                crate::certify::check_into(inputs, jsonl, to, checker)
                    .map_err(|e| format!("{}: {e}", to.image))?,
            ),
            _ => None,
        };
        to.end().map_err(io)?;
        Ok(checks)
    }
}

impl Compilation {
    /// What this compilation embeds: every level's file, as
    /// [`Self::write_levels`] would write it from the SystemModel whose
    /// sha256 is `model_sha256`, and its certificate with what checking it
    /// needs.
    #[must_use]
    pub fn embedded(&self, model_sha256: Option<&str>) -> Embedded {
        let files = Emit::ALL
            .into_iter()
            .zip(self.level_files_from("", model_sha256))
            .map(|(e, f)| (e.name().to_string(), f.contents))
            .collect();
        Embedded {
            schema: SCHEMA.to_string(),
            version: SCHEMA_VERSION,
            levels: Some(EmbeddedLevels {
                files,
                certificate: self.certificate_jsonl(),
                verdicts: self.verdict_inputs(),
            }),
        }
    }
}

/// The lowercase hex sha256 of `bytes`: how the levels name the SystemModel
/// file they are derived from.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

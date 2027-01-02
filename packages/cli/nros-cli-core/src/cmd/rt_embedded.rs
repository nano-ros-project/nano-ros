// GitHub #6645 (RFC-0151 D7).
//! The levels of a `nros::main!` image, written by `nros build`.
//!
//! The macro compiles the image's schedule at expansion time and embeds the
//! levels in the object it expands into, in a section that is never loaded
//! ([`nros_rt_driver::embedded`]). It writes no file itself: rust-analyzer
//! and `cargo check` expand it too, with no build directory of their own.
//! After a build, this reads that section out of the cargo artifact and
//! writes the files where every other road writes its levels
//! (`<build dir>/nros/rt/<image>.<level>.json`), so `--emit` and every other
//! reader find them. There is no compilation here, so the files are the
//! bytes the macro computed.

use std::path::{Path, PathBuf};

use eyre::{Result, eyre};
use nros_rt_driver::{LevelsTo, embedded::Embedded};
use object::{Object, ObjectSection};

use crate::{
    builder::plan::Driver,
    cmd::{build::ResolvedBuild, build_next::BuildOutput},
};

/// Where a `nros::main!` plan's levels go, and the artifacts its section is
/// read from. `None` for a road whose compilation writes its own levels (a
/// C or C++ entry's), or a plan with no build directory.
struct MainRoad {
    to: LevelsTo,
    artifacts: Vec<PathBuf>,
}

fn main_road(p: &ResolvedBuild) -> Option<MainRoad> {
    // `<dir>/nros/sizing/<entry>.toml`: the levels are `<dir>/nros/rt`.
    let nros_dir = p.sizing_descriptor.as_deref()?.parent()?.parent()?;
    let image = p
        .qualified
        .rsplit_once(':')
        .map_or(p.qualified.as_str(), |(_, i)| i)
        .to_string();
    let artifacts = match (&p.driver, p.output.as_ref()?) {
        (Driver::Cargo, out @ BuildOutput::Cargo { .. }) => vec![out.artifact()?],
        (
            Driver::Cargo,
            BuildOutput::CargoStaticlib {
                target_dir,
                triple,
                profile_dir,
                lib,
            },
        ) => {
            let mut d = target_dir.clone();
            if let Some(t) = triple {
                d.push(t);
            }
            vec![d.join(profile_dir).join(format!("lib{lib}.a"))]
        }
        // A Zephyr Rust application: zephyr-lang-rust's staticlib, under the
        // west build directory.
        (Driver::West, BuildOutput::West { build_dir, .. }) => {
            let rust = build_dir.as_deref()?.join("rust");
            let found = rust_staticlibs(&rust);
            if found.is_empty() {
                return None;
            }
            found
        }
        _ => return None,
    };
    Some(MainRoad {
        to: LevelsTo {
            dir: nros_dir.join("rt"),
            image,
            model_sha256: None,
        },
        artifacts,
    })
}

/// zephyr-lang-rust's archives under `dir`: `lib*.a` in its target tree.
fn rust_staticlibs(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let path = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                // cargo's own bookkeeping holds no final archive.
                if !matches!(
                    path.file_name().and_then(|n| n.to_str()),
                    Some("deps" | "build" | "incremental" | ".fingerprint")
                ) {
                    todo.push(path);
                }
            } else if path.extension().is_some_and(|x| x == "a")
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("lib"))
            {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// Before the build: mark each `nros::main!` plan's levels as not yet
/// written, so a build that stops leaves earlier levels flagged as older.
pub fn begin(plans: &[ResolvedBuild]) -> Result<()> {
    for p in plans {
        if let Some(m) = main_road(p) {
            m.to.begin()
                .map_err(|e| eyre!("`{}`: marking {}: {e}", p.qualified, m.to.dir.display()))?;
        }
    }
    Ok(())
}

/// After a build: write each `nros::main!` plan's levels from its
/// artifact's section. An artifact with no section is refused, naming it:
/// the levels are never left empty or stale.
pub fn write(plans: &[ResolvedBuild]) -> Result<()> {
    for p in plans {
        let Some(m) = main_road(p) else { continue };
        let embedded = embedded_in(&m.artifacts).map_err(|e| eyre!("`{}`: {e}", p.qualified))?;
        let checker = crate::codegen::entry::rta_checker(&m.to.dir);
        let checks = embedded
            .write(&m.to, checker.as_deref())
            .map_err(|e| eyre!("`{}`: writing the real-time levels: {e}", p.qualified))?;
        for c in checks.iter().flatten() {
            if let nros_rt_driver::certify::CallbackVerdict::Refused { case } = &c.verdict {
                eprintln!(
                    "warning: the certificate checker refused the bound of `{}` ({} us, case \
                     `{case}`): the analysis's claim is not shown",
                    c.callback, c.analysis_r_us
                );
            }
        }
    }
    Ok(())
}

/// The one expansion's levels embedded in `artifacts`.
fn embedded_in(artifacts: &[PathBuf]) -> Result<Embedded, String> {
    let mut bytes = Vec::new();
    for a in artifacts {
        bytes.extend(read_section(a)?);
    }
    let origin = artifacts
        .iter()
        .map(|a| a.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    if bytes.is_empty() {
        return Err(format!(
            "{origin} holds no `{}` section, so this image's real-time levels cannot be written. \
             The image's `nros::main!` embeds them on every expansion: the artifact was built \
             by an older nano-ros, or the section was stripped. Rebuild it",
            nros_rt_driver::embedded::SECTION
        ));
    }
    Embedded::from_section(&bytes, &origin)
}

/// The bytes of every [`nros_rt_driver::embedded::SECTION`] in `path`: an
/// object file, or each member of an archive.
pub fn read_section(path: &Path) -> Result<Vec<u8>, String> {
    let data = std::fs::read(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let mut out = Vec::new();
    if data.starts_with(b"!<arch>\n") {
        let archive = object::read::archive::ArchiveFile::parse(&*data)
            .map_err(|e| format!("{}: not an archive: {e}", path.display()))?;
        for member in archive.members() {
            let member = member.map_err(|e| format!("{}: {e}", path.display()))?;
            let Ok(body) = member.data(&*data) else {
                continue;
            };
            // A member that is no object (the symbol table, a bitcode
            // file) holds no section.
            if let Ok(file) = object::File::parse(body) {
                section_of(&file, &mut out);
            }
        }
    } else {
        let file = object::File::parse(&*data)
            .map_err(|e| format!("{}: not an object file: {e}", path.display()))?;
        section_of(&file, &mut out);
    }
    Ok(out)
}

fn section_of(file: &object::File<'_>, out: &mut Vec<u8>) {
    if let Some(s) = file.section_by_name(nros_rt_driver::embedded::SECTION)
        && let Ok(d) = s.data()
    {
        out.extend_from_slice(d);
    }
}

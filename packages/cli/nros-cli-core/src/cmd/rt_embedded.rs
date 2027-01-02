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
use object::{Object, ObjectSection, ObjectSymbol};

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
/// artifact's section. An artifact that expands the macro but holds no
/// section is refused, naming it: the levels are never left empty or stale.
/// An image that does not expand it (an owned entry with its own `main`) has
/// no levels, and any an earlier build left are cleared.
pub fn write(plans: &[ResolvedBuild]) -> Result<()> {
    for p in plans {
        let Some(m) = main_road(p) else { continue };
        let Some(embedded) =
            embedded_in(&m.artifacts).map_err(|e| eyre!("`{}`: {e}", p.qualified))?
        else {
            // No `nros::main!` in the image (an owned entry with its own
            // `main`): it has no levels, so none are left from an earlier
            // build and the mark `begin` set is lifted.
            m.to.clear()
                .map_err(|e| eyre!("`{}`: clearing {}: {e}", p.qualified, m.to.dir.display()))?;
            continue;
        };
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

/// A symbol every `nros::main!` expansion defines (`#[used]` and
/// `#[no_mangle]`, beside the levels section): its presence says the image
/// expands the macro, whatever the levels section says.
const MACRO_SYMBOL: &str = "NROS_BOOT_CONFIG";

/// What an artifact holds of `nros::main!`'s output.
#[derive(Debug, Default)]
struct Scanned {
    /// The bytes of every levels section.
    section: Vec<u8>,
    /// Whether [`MACRO_SYMBOL`] is defined.
    macro_symbol: bool,
}

/// The one expansion's levels embedded in `artifacts`; `None` for an image
/// that does not expand `nros::main!`.
fn embedded_in(artifacts: &[PathBuf]) -> Result<Option<Embedded>, String> {
    let mut found = Scanned::default();
    for a in artifacts {
        let s = scan(a)?;
        found.section.extend(s.section);
        found.macro_symbol |= s.macro_symbol;
    }
    let origin = artifacts
        .iter()
        .map(|a| a.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    decide(found, &origin)
}

/// The levels `found` holds, judged by the evidence of the macro: a levels
/// section is read; no section and no macro symbol is an image without
/// `nros::main!`, which has no levels; the macro's symbol with no section
/// is refused, because that image's levels were lost, not absent.
fn decide(found: Scanned, origin: &str) -> Result<Option<Embedded>, String> {
    if !found.section.is_empty() {
        return Embedded::from_section(&found.section, origin).map(Some);
    }
    if !found.macro_symbol {
        return Ok(None);
    }
    Err(format!(
        "{origin} expands `nros::main!` but holds no `{}` section, so this image's real-time \
         levels cannot be written. The macro embeds them on every expansion: the artifact was \
         built by an older nano-ros, or the section was stripped. Rebuild it",
        nros_rt_driver::embedded::SECTION
    ))
}

/// The levels sections and the macro symbol in `path`: an object file, or
/// each member of an archive.
fn scan(path: &Path) -> Result<Scanned, String> {
    let data = std::fs::read(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let mut out = Scanned::default();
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
                scan_file(&file, &mut out);
            }
        }
    } else {
        let file = object::File::parse(&*data)
            .map_err(|e| format!("{}: not an object file: {e}", path.display()))?;
        scan_file(&file, &mut out);
    }
    Ok(out)
}

fn scan_file(file: &object::File<'_>, out: &mut Scanned) {
    if let Some(s) = file.section_by_name(nros_rt_driver::embedded::SECTION)
        && let Ok(d) = s.data()
    {
        out.section.extend_from_slice(d);
    }
    out.macro_symbol |= file
        .symbols()
        .any(|sym| sym.is_definition() && sym.name() == Ok(MACRO_SYMBOL));
}

#[cfg(test)]
mod tests {
    use super::*;

    // GitHub #8329.
    /// An artifact with no levels section and no trace of `nros::main!` (an
    /// owned entry with its own `main`) has no levels: it is not refused.
    #[test]
    fn an_image_without_the_macro_has_no_levels_and_is_not_refused() {
        assert!(matches!(decide(Scanned::default(), "img"), Ok(None)));
        // A real artifact with neither: this test's own executable.
        let exe = std::env::current_exe().unwrap();
        assert!(
            matches!(embedded_in(std::slice::from_ref(&exe)), Ok(None)),
            "{} reads as an image that expands the macro",
            exe.display()
        );
    }

    // GitHub #8329.
    /// An image that expands the macro but whose section is gone is refused,
    /// naming the artifact; a section is read whatever the symbol table says.
    #[test]
    fn a_macro_image_without_its_section_is_refused() {
        let lost = Scanned {
            section: Vec::new(),
            macro_symbol: true,
        };
        let err = decide(lost, "app.elf").unwrap_err();
        assert!(
            err.contains("app.elf") && err.contains("nros::main!"),
            "{err}"
        );
        // A section that is there is read, even with the symbols stripped:
        // garbage in it is a parse error, never "no macro".
        let stripped = Scanned {
            section: b"not a frame".to_vec(),
            macro_symbol: false,
        };
        assert!(decide(stripped, "app.elf").is_err());
    }
}

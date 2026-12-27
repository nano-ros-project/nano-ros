//! After the link: does the image contain a symbol its board forbids?
//!
//! A board states `[board.link] forbidden_symbols` when the firmware its
//! images go into refuses them (GitHub #7728: ArduPilot's post-link scan fails
//! the build on C library stdio, `abort`, `_sbrk`, the newlib lock hooks and
//! more). The check reads the symbol tables directly, so it needs no `nm`:
//!
//! - a linked ELF: every named global, defined or referenced;
//! - a staticlib (an `ar` archive a host links later): what the archive
//!   defines, and what it references that no member of it defines -- the
//!   names the host's link would have to answer. A reference to a name the
//!   host renames with `--wrap` (`host_wraps`) is answered by the host's own
//!   `__wrap_<name>`, so only defining one is refused.

use std::{collections::BTreeSet, path::Path};

use object::{Object, ObjectSymbol, read::archive::ArchiveFile};

use crate::orchestration::board_descriptor::BoardLink;

/// Whether `name` is matched by `pattern`: equal, or, for a pattern ending in
/// `*`, starting with what precedes it.
fn matches(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => name == pattern,
    }
}

/// The global symbol names one object defines and references.
fn object_symbols(bytes: &[u8]) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
    let file = object::File::parse(bytes).map_err(|e| e.to_string())?;
    let mut defined = BTreeSet::new();
    let mut undefined = BTreeSet::new();
    for sym in file.symbols() {
        if sym.is_local() {
            continue;
        }
        let Ok(name) = sym.name() else { continue };
        if name.is_empty() {
            continue;
        }
        if sym.is_undefined() {
            undefined.insert(name.to_string());
        } else {
            defined.insert(name.to_string());
        }
    }
    Ok((defined, undefined))
}

/// What a file shows a later link: for a linked ELF every named global is
/// in `defined` or `needed` as it is; for an archive, `needed` is what it
/// references and no member defines.
#[derive(Debug, Default)]
pub struct Visible {
    pub defined: BTreeSet<String>,
    pub needed: BTreeSet<String>,
    pub archive: bool,
}

/// Read [`Visible`] from an ELF's or an archive's bytes.
pub fn visible_symbols(bytes: &[u8]) -> Result<Visible, String> {
    if let Ok(archive) = ArchiveFile::parse(bytes) {
        let mut defined = BTreeSet::new();
        let mut undefined = BTreeSet::new();
        for member in archive.members() {
            let member = member.map_err(|e| e.to_string())?;
            let data = member.data(bytes).map_err(|e| e.to_string())?;
            // Members that are not objects (a symbol index, a `.rmeta`) carry
            // no symbols the link reads.
            let Ok((d, u)) = object_symbols(data) else {
                continue;
            };
            defined.extend(d);
            undefined.extend(u);
        }
        let needed = undefined.difference(&defined).cloned().collect();
        return Ok(Visible {
            defined,
            needed,
            archive: true,
        });
    }
    let (defined, needed) = object_symbols(bytes)?;
    Ok(Visible {
        defined,
        needed,
        archive: false,
    })
}

/// The offending names in `v`, sorted: every forbidden one it defines, and
/// every forbidden one it needs except, in an archive, those the host wraps.
pub fn offenders(v: &Visible, forbidden: &[String], host_wraps: &[String]) -> Vec<String> {
    let mut out: BTreeSet<String> = forbidden_in(&v.defined, forbidden).into_iter().collect();
    for n in forbidden_in(&v.needed, forbidden) {
        if !(v.archive && host_wraps.iter().any(|w| w == &n)) {
            out.insert(n);
        }
    }
    out.into_iter().collect()
}

/// Every name in `symbols` that one of `forbidden` matches, sorted.
pub fn forbidden_in(symbols: &BTreeSet<String>, forbidden: &[String]) -> Vec<String> {
    symbols
        .iter()
        .filter(|s| forbidden.iter().any(|f| matches(f, s)))
        .cloned()
        .collect()
}

/// Check `file` against the board's lists; `Err` names every offending
/// symbol.
pub fn check_file(file: &Path, link: &BoardLink) -> eyre::Result<()> {
    if link.forbidden_symbols.is_empty() && link.archive_forbidden_definitions.is_empty() {
        return Ok(());
    }
    let bytes = std::fs::read(file).map_err(|e| eyre::eyre!("reading {}: {e}", file.display()))?;
    let v = visible_symbols(&bytes).map_err(|e| eyre::eyre!("reading {}: {e}", file.display()))?;
    let found = offenders(&v, &link.forbidden_symbols, &link.host_wraps);
    let defined = archive_offenders(&v, &link.archive_forbidden_definitions);
    let mut problems = Vec::new();
    if !found.is_empty() {
        problems.push(format!(
            "{} contains {} symbol(s) its board forbids (`[board.link] forbidden_symbols`): {}\n  \
             the firmware it goes into refuses them; take out what pulls them in",
            file.display(),
            found.len(),
            found.join(", ")
        ));
    }
    if !defined.is_empty() {
        problems.push(format!(
            "{} defines {} symbol(s) its host firmware owns (`[board.link] \
             archive_forbidden_definitions`): {}\n  the archive must carry no kernel, HAL, `main` \
             or vector table of its own; build it against the host's kernel \
             (`chibios.host_config_dir`)",
            file.display(),
            defined.len(),
            defined.join(", ")
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(eyre::eyre!(problems.join("\n")))
    }
}

// GitHub #7728.
/// The names in `v` an archive defines and `forbidden` matches, sorted: none
/// for a linked image, which legitimately defines the host's own.
pub fn archive_offenders(v: &Visible, forbidden: &[String]) -> Vec<String> {
    if v.archive {
        forbidden_in(&v.defined, forbidden)
    } else {
        Vec::new()
    }
}

/// After `nros build`: check the image's artifact against its board's list.
pub fn after_build(p: &crate::cmd::build::ResolvedBuild) -> eyre::Result<()> {
    let Some(link) = p
        .descriptor
        .as_ref()
        .and_then(|d| d.link.as_ref())
        .filter(|l| !l.forbidden_symbols.is_empty())
    else {
        return Ok(());
    };
    let Some(artifact) = p
        .output
        .as_ref()
        .and_then(crate::cmd::build_next::BuildOutput::artifact)
        .filter(|a| a.is_file())
    else {
        return Ok(());
    };
    check_file(&artifact, link).map_err(|e| eyre::eyre!("`{}`: {e}", p.qualified))?;
    eprintln!(
        "nros build: `{}`: no symbol its board forbids ({} checked)",
        p.qualified,
        link.forbidden_symbols.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn exact_and_prefix_patterns_match_and_nothing_else_does() {
        let forbidden = vec!["fopen".to_string(), "__retarget_lock_*".to_string()];
        let syms = set(&[
            "fopen",
            "fopen_s",
            "__retarget_lock_acquire_recursive",
            "nros_app_start",
        ]);
        assert_eq!(
            forbidden_in(&syms, &forbidden),
            vec!["__retarget_lock_acquire_recursive", "fopen"]
        );
        assert!(forbidden_in(&set(&["nros_app_start", "malloc"]), &forbidden).is_empty());
    }

    // The scanner reads a real object: this test binary itself names
    // `main` (defined) and at least one libc call (referenced).
    #[test]
    fn a_real_object_yields_its_global_symbols() {
        let exe = std::env::current_exe().expect("test binary path");
        let bytes = std::fs::read(&exe).expect("reading the test binary");
        let v = visible_symbols(&bytes).expect("parsing the test binary");
        assert!(!v.archive);
        assert!(v.defined.iter().any(|s| s == "main"), "defines `main`");
        let forbidden = vec!["main".to_string()];
        assert_eq!(offenders(&v, &forbidden, &forbidden), vec!["main"]);
    }

    // GitHub #7728 -- an archive built for a host-owned kernel may call the
    // kernel but never define it; the linked image may do both.
    #[test]
    fn an_archive_may_call_the_hosts_kernel_but_not_define_it() {
        let set = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
        let forbidden = vec![
            "chSysInit".to_string(),
            "halInit".to_string(),
            "_vectors".to_string(),
        ];
        let calls_only = Visible {
            defined: set(&["nros_platform_task_init"]),
            needed: set(&["chSysInit", "chMtxLock"]),
            archive: true,
        };
        assert!(archive_offenders(&calls_only, &forbidden).is_empty());
        let carries_kernel = Visible {
            defined: set(&["chSysInit", "halInit", "nros_platform_task_init"]),
            needed: set(&[]),
            archive: true,
        };
        assert_eq!(
            archive_offenders(&carries_kernel, &forbidden),
            vec!["chSysInit", "halInit"]
        );
        let linked = Visible {
            archive: false,
            ..carries_kernel
        };
        assert!(archive_offenders(&linked, &forbidden).is_empty());
    }

    // In an archive a host-wrapped name may be referenced, never defined; a
    // linked image is held to the whole list.
    #[test]
    fn a_host_wrapped_reference_passes_only_in_an_archive() {
        let forbidden = vec!["printf".to_string(), "abort".to_string()];
        let wraps = vec!["printf".to_string()];
        let archive = Visible {
            defined: set(&["nros_app_start"]),
            needed: set(&["printf", "abort"]),
            archive: true,
        };
        assert_eq!(offenders(&archive, &forbidden, &wraps), vec!["abort"]);
        let defines = Visible {
            defined: set(&["printf"]),
            needed: set(&[]),
            archive: true,
        };
        assert_eq!(offenders(&defines, &forbidden, &wraps), vec!["printf"]);
        let elf = Visible {
            defined: set(&[]),
            needed: set(&["printf"]),
            archive: false,
        };
        assert_eq!(offenders(&elf, &forbidden, &wraps), vec!["printf"]);
    }
}

//! RFC-0163 D4 (GitHub #8284) -- the image's asset store, as one generated
//! C++ translation unit.
//!
//! The build stages what the image's packages install to `share/` into a
//! directory (cmake/NanoRosAssetStage.cmake). This renders that directory as:
//!
//! - `nros_asset_store` (`<nros/assets.h>`): the entries sorted by path,
//!   bytewise, each naming its bytes in one blob, and the open-file slots;
//! - `nros_ament_index()`: the packages of the image's closure (from
//!   `closure.json`, the list the entry codegen wrote) and the resource
//!   markers under `share/ament_index/resource_index/<type>/`;
//! - `nros_ament_index_prefix()`, the image's install prefix: `/nros` on an
//!   RTOS, whose file layer mounts the store there, and on POSIX a
//!   content-addressed directory the store is written out to once.
//!
//! It is a generated array, not `.incbin` or `objcopy`, so every toolchain and
//! every build road carries it unchanged. The TU is C++ because an image with
//! an index always has a C++ package (the API is C++), and it keeps C linkage
//! for every symbol it defines.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    path::{Path, PathBuf},
};

use eyre::{Result, WrapErr, bail};

/// The resource-marker directory, relative to the prefix.
const RESOURCE_INDEX: &str = "share/ament_index/resource_index/";

/// Every file under `stage`, keyed by its `/`-separated path relative to it.
/// A `BTreeMap` over the path bytes is the bytewise order the reader's binary
/// search needs.
pub fn collect(stage: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    if !stage.exists() {
        return Ok(out);
    }
    let mut stack: Vec<PathBuf> = vec![stage.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in
            std::fs::read_dir(&dir).wrap_err_with(|| format!("reading {}", dir.display()))?
        {
            let entry = entry?;
            let path = entry.path();
            let kind = entry.file_type()?;
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file() {
                let rel = path.strip_prefix(stage).expect("below the stage");
                let mut key = String::new();
                for (i, comp) in rel.components().enumerate() {
                    let Some(s) = comp.as_os_str().to_str() else {
                        bail!("{}: a bundled path must be UTF-8", path.display());
                    };
                    if i > 0 {
                        key.push('/');
                    }
                    key.push_str(s);
                }
                let bytes =
                    std::fs::read(&path).wrap_err_with(|| format!("reading {}", path.display()))?;
                out.insert(key, bytes);
            }
            // Links and special files are not bundled: the replay installs
            // regular files and directories only.
        }
    }
    Ok(out)
}

/// FNV-1a over every path and its bytes: the POSIX materialisation
/// directory's name, so two images with the same files share one copy and a
/// changed file gets a fresh one.
pub fn store_hash(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: &[u8]| {
        for &x in b {
            h ^= u64::from(x);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for (path, bytes) in files {
        eat(path.as_bytes());
        eat(&[0]);
        eat(&(bytes.len() as u64).to_le_bytes());
        eat(bytes);
    }
    format!("{h:016x}")
}

fn c_string(s: &str) -> String {
    let mut out = String::from("\"");
    for b in s.bytes() {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7e => out.push(b as char),
            _ => {
                let _ = write!(out, "\\{b:03o}");
            }
        }
    }
    out.push('"');
    out
}

/// Where the image's install prefix comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prefix {
    /// `/nros`: the platform's file layer mounts the store there.
    Mounted,
    /// POSIX: the store is written out once into
    /// `$XDG_RUNTIME_DIR/nros-assets/<hash>`, else `$TMPDIR/...`, else
    /// `/tmp/...`, and that directory is the prefix.
    Materialised,
}

/// The packages `closure.json` lists.
pub fn closure_packages(closure_json: &Path) -> Result<Vec<String>> {
    let text = std::fs::read_to_string(closure_json)
        .wrap_err_with(|| format!("reading {}", closure_json.display()))?;
    let v: serde_json::Value = serde_json::from_str(&text)
        .wrap_err_with(|| format!("parsing {}", closure_json.display()))?;
    let Some(list) = v.get("packages").and_then(|p| p.as_array()) else {
        bail!("{}: no `packages` list", closure_json.display());
    };
    list.iter()
        .map(|p| {
            p.as_str().map(str::to_owned).ok_or_else(|| {
                eyre::eyre!("{}: a package name is not a string", closure_json.display())
            })
        })
        .collect()
}

/// The store TU for `files` and the closure's `packages`, with `slots`
/// open-file slots.
pub fn render(
    files: &BTreeMap<String, Vec<u8>>,
    packages: &[String],
    prefix: Prefix,
    slots: u32,
) -> Result<String> {
    let total: usize = files.values().map(Vec::len).sum();
    if u32::try_from(total).is_err() {
        bail!("the bundled assets total {total} bytes, more than a store can address (4 GiB)");
    }
    let hash = store_hash(files);
    let mut s = String::new();
    s.push_str(
        "/* The image's asset store. Generated by `nros dev codegen\n \
         * asset-store` from what the image's packages install to share/. Do not edit. */\n\
         #include <stddef.h>\n#include <stdint.h>\n\n\
         #include <ament_index_cpp/nros_index.h>\n#include <nros/assets.h>\n\n",
    );
    // The blob: every file's bytes, in path order.
    let mut offsets = Vec::with_capacity(files.len());
    let _ = writeln!(
        s,
        "static const uint8_t nros_asset_blob_[{}] = {{",
        total.max(1)
    );
    let mut off = 0usize;
    let mut col = 0;
    for bytes in files.values() {
        offsets.push(off);
        for &b in bytes {
            if col == 0 {
                s.push_str("    ");
            }
            let _ = write!(s, "0x{b:02x},");
            col += 1;
            if col == 16 {
                s.push('\n');
                col = 0;
            }
        }
        off += bytes.len();
    }
    if total == 0 {
        s.push_str("    0x00,");
    }
    s.push_str("\n};\n\n");
    let _ = writeln!(
        s,
        "static const nros_asset_entry_t nros_asset_entries_[{}] = {{",
        files.len().max(1)
    );
    for ((path, bytes), off) in files.iter().zip(&offsets) {
        let _ = writeln!(
            s,
            "    {{{}, {}u, {}u, {}u}},",
            c_string(path),
            path.len(),
            off,
            bytes.len()
        );
    }
    if files.is_empty() {
        s.push_str("    {\"\", 0u, 0u, 0u},\n");
    }
    s.push_str("};\n\n");
    let _ = writeln!(
        s,
        "static nros_asset_slot_t nros_asset_slots_[{}];\n",
        slots.max(1)
    );
    s.push_str("#ifdef __cplusplus\nextern \"C\" {\n#endif\n\n");
    let _ = writeln!(
        s,
        "const nros_asset_store_t nros_asset_store = {{\n    (uint32_t)sizeof(nros_asset_store_t), {}u, nros_asset_entries_, nros_asset_blob_, {}u, {}u,\n    nros_asset_slots_,\n}};\n",
        files.len(),
        total,
        slots.max(1)
    );
    // The resource markers, with their content pointing into the blob.
    let markers: Vec<(&str, &str, usize, usize)> = files
        .iter()
        .zip(&offsets)
        .filter_map(|((path, bytes), off)| {
            let rest = path.strip_prefix(RESOURCE_INDEX)?;
            let (ty, name) = rest.split_once('/')?;
            (!name.contains('/')).then_some((ty, name, *off, bytes.len()))
        })
        .collect();
    let _ = writeln!(
        s,
        "static const nros_ament_index_resource_t nros_ament_index_resources_[{}] = {{",
        markers.len().max(1)
    );
    for (ty, name, off, len) in &markers {
        let _ = writeln!(
            s,
            "    {{{}, {}, (const char *)nros_asset_blob_ + {off}, {len}u}},",
            c_string(ty),
            c_string(name)
        );
    }
    if markers.is_empty() {
        s.push_str("    {\"\", \"\", \"\", 0u},\n");
    }
    s.push_str("};\n");
    let _ = writeln!(
        s,
        "static const char *const nros_ament_index_packages_[{}] = {{",
        packages.len().max(1)
    );
    for p in packages {
        let _ = writeln!(s, "    {},", c_string(p));
    }
    if packages.is_empty() {
        s.push_str("    \"\",\n");
    }
    s.push_str("};\n");
    let _ = writeln!(
        s,
        "static const nros_ament_index_t nros_ament_index_ = {{\n    nros_ament_index_packages_, {}u, nros_ament_index_resources_, {}u,\n}};\n\
         const nros_ament_index_t *nros_ament_index(void) {{ return &nros_ament_index_; }}\n",
        packages.len(),
        markers.len()
    );
    match prefix {
        Prefix::Mounted => {
            s.push_str(
                "/* The platform's file layer mounts the store here. */\n\
                 const char *nros_ament_index_prefix(void) { return \"/nros\"; }\n",
            );
        }
        Prefix::Materialised => {
            let _ = writeln!(s, "#define NROS_ASSET_STORE_HASH {}", c_string(&hash));
            s.push_str(POSIX_PREFIX);
        }
    }
    s.push_str("\n#ifdef __cplusplus\n}\n#endif\n");
    Ok(s)
}

/// POSIX: the prefix is a content-addressed directory the store is written
/// out to on the first lookup, read-only, and reused by every later run of an
/// image with the same files. No privilege is needed, and a copied-out binary
/// works. With no writable base directory the first lookup is refused loudly
/// (RFC-0163, the user's ruling 1).
const POSIX_PREFIX: &str = r#"
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static char nros_asset_prefix_[4096];

/* mkdir -p for every parent of `path` (which is modified and restored). */
static int nros_asset_mkparents_(char *path) {
    for (char *p = path + 1; *p != '\0'; ++p) {
        if (*p != '/') {
            continue;
        }
        *p = '\0';
        int rc = mkdir(path, 0755);
        *p = '/';
        if (rc != 0 && errno != EEXIST) {
            return -1;
        }
    }
    return 0;
}

/* Write every file of the store below `root`; then make the tree read-only. */
static int nros_asset_write_tree_(const char *root) {
    char path[4096];
    const nros_asset_store_t *s = &nros_asset_store;
    for (uint32_t i = 0; i < s->entry_count; ++i) {
        const nros_asset_entry_t *e = &s->entries[i];
        int n = snprintf(path, sizeof path, "%s/%s", root, e->path);
        if (n < 0 || (size_t)n >= sizeof path || nros_asset_mkparents_(path) != 0) {
            return -1;
        }
        int fd = open(path, O_WRONLY | O_CREAT | O_EXCL, 0644);
        if (fd < 0) {
            return -1;
        }
        const uint8_t *p = s->blob + e->offset;
        size_t left = e->len;
        while (left > 0) {
            ssize_t w = write(fd, p, left);
            if (w < 0 && errno == EINTR) {
                continue;
            }
            if (w <= 0) {
                close(fd);
                return -1;
            }
            p += w;
            left -= (size_t)w;
        }
        if (fchmod(fd, 0444) != 0 || close(fd) != 0) {
            return -1;
        }
    }
    /* Directories last, so writing the files above needed no permission
     * change: every parent of every file becomes 0555. */
    for (uint32_t i = 0; i < s->entry_count; ++i) {
        int n = snprintf(path, sizeof path, "%s/%s", root, s->entries[i].path);
        if (n < 0 || (size_t)n >= sizeof path) {
            return -1;
        }
        for (char *q = path + strlen(root) + 1; *q != '\0'; ++q) {
            if (*q == '/') {
                *q = '\0';
                (void)chmod(path, 0555);
                *q = '/';
            }
        }
    }
    return chmod(root, 0555);
}

const char *nros_ament_index_prefix(void) {
    static int ready;
    if (ready) {
        return nros_asset_prefix_;
    }
    const char *base = getenv("XDG_RUNTIME_DIR");
    if (base == NULL || base[0] == '\0') {
        base = getenv("TMPDIR");
    }
    if (base == NULL || base[0] == '\0') {
        base = "/tmp";
    }
    char parent[4096];
    int n = snprintf(parent, sizeof parent, "%s/nros-assets/", base);
    int m = snprintf(nros_asset_prefix_, sizeof nros_asset_prefix_, "%s/nros-assets/%s", base,
                     NROS_ASSET_STORE_HASH);
    if (n < 0 || (size_t)n >= sizeof parent || m < 0 || (size_t)m >= sizeof nros_asset_prefix_) {
        nros_ament_index_fatal("ament_index_cpp: the asset directory path is too long", base);
    }
    struct stat st;
    if (stat(nros_asset_prefix_, &st) == 0 && S_ISDIR(st.st_mode)) {
        ready = 1;
        return nros_asset_prefix_;
    }
    /* Build it beside its final name, then rename it into place, so a run
     * that stops half way never leaves a partial tree under the real name. */
    char tmp[4096];
    int t = snprintf(tmp, sizeof tmp, "%s/nros-assets/.%s.%ld", base, NROS_ASSET_STORE_HASH,
                     (long)getpid());
    if (t < 0 || (size_t)t >= sizeof tmp || nros_asset_mkparents_(parent) != 0 ||
        mkdir(tmp, 0755) != 0 || nros_asset_write_tree_(tmp) != 0) {
        nros_ament_index_fatal(
            "ament_index_cpp: cannot write the image's assets (set XDG_RUNTIME_DIR or TMPDIR to "
            "a writable directory)",
            nros_asset_prefix_);
    }
    if (rename(tmp, nros_asset_prefix_) != 0 &&
        !(stat(nros_asset_prefix_, &st) == 0 && S_ISDIR(st.st_mode))) {
        nros_ament_index_fatal("ament_index_cpp: cannot move the image's assets into place",
                               nros_asset_prefix_);
    }
    ready = 1;
    return nros_asset_prefix_;
}
"#;

/// Write `body` to `out` only when it differs, so an unchanged store does not
/// re-compile or re-link anything.
pub fn write_if_changed(out: &Path, body: &str) -> Result<bool> {
    if std::fs::read_to_string(out).is_ok_and(|old| old == body) {
        return Ok(false);
    }
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(out, body).wrap_err_with(|| format!("writing {}", out.display()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> BTreeMap<String, Vec<u8>> {
        let mut f = BTreeMap::new();
        f.insert("share/p/config/a.yaml".into(), b"rate: 1\n".to_vec());
        f.insert(
            "share/ament_index/resource_index/m/p".into(),
            b"hi".to_vec(),
        );
        f.insert("share/p/package.xml".into(), b"<package/>".to_vec());
        f
    }

    #[test]
    fn the_store_is_sorted_and_the_markers_point_into_the_blob() {
        let tu = render(&files(), &["p".to_string()], Prefix::Mounted, 4).unwrap();
        let a = tu
            .find("\"share/ament_index/resource_index/m/p\", 36u")
            .unwrap();
        let b = tu.find("\"share/p/config/a.yaml\"").unwrap();
        let c = tu.find("\"share/p/package.xml\"").unwrap();
        assert!(a < b && b < c, "entries in bytewise path order");
        assert!(tu.contains("{\"m\", \"p\", (const char *)nros_asset_blob_ + 0, 2u}"));
        assert!(tu.contains("nros_ament_index_packages_, 1u, nros_ament_index_resources_, 1u,"));
        assert!(tu.contains("static nros_asset_slot_t nros_asset_slots_[4];"));
        assert!(tu.contains("return \"/nros\""));
        assert!(!tu.contains("getenv"));
    }

    #[test]
    fn posix_materialises_under_a_content_hash() {
        let f = files();
        let tu = render(&f, &[], Prefix::Materialised, 4).unwrap();
        assert!(tu.contains(&format!(
            "#define NROS_ASSET_STORE_HASH \"{}\"",
            store_hash(&f)
        )));
        assert!(tu.contains("XDG_RUNTIME_DIR"));
        let mut g = f.clone();
        g.insert("share/p/config/a.yaml".into(), b"rate: 2\n".to_vec());
        assert_ne!(
            store_hash(&f),
            store_hash(&g),
            "a changed file gets a fresh directory"
        );
    }

    #[test]
    fn an_empty_stage_still_renders_a_valid_store() {
        let tu = render(&BTreeMap::new(), &[], Prefix::Mounted, 4).unwrap();
        assert!(tu.contains("nros_asset_blob_[1]"));
        assert!(tu.contains("(uint32_t)sizeof(nros_asset_store_t), 0u,"));
    }

    #[test]
    fn collect_walks_the_stage_with_slash_paths() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("share/p/config")).unwrap();
        std::fs::write(d.path().join("share/p/config/a.yaml"), b"x").unwrap();
        let f = collect(d.path()).unwrap();
        assert_eq!(f.keys().collect::<Vec<_>>(), ["share/p/config/a.yaml"]);
        assert!(collect(&d.path().join("missing")).unwrap().is_empty());
    }
}

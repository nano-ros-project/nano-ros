//! The ChibiOS/RT port's sources, for a board's build script.
//!
//! A ChibiOS board compiles the kernel, the HAL and this port in ONE `cc`
//! build, with the board's configuration directory (`chconf.h`, `halconf.h`,
//! `mcuconf.h`) on the include path: the port compiles against exactly the
//! kernel configuration the image links, and refuses at compile time one it
//! cannot run on. So the port has no build script of its own; the board calls
//! this, after adding the kernel's and the configuration's include
//! directories to `build`.
//!
//! ```ignore
//! let mut build = cc::Build::new();
//! // ... the kernel's include dirs, the board's config dir, the CPU flags ...
//! nros_board_build::chibios_sources::add_nros_platform_chibios_build(&mut build);
//! nros_cc_flags::compile_commands::compile(&mut build, "chibios");
//! ```

/// The port's C files. The one list of them: a board never names them.
pub const NROS_PLATFORM_CHIBIOS_SOURCES: [&str; 2] = ["platform.c", "timer.c"];

/// Add the port's sources and the canonical platform ABI headers to `build`.
/// The port's own directory goes on the include path too, for a board that
/// installs an allocator through `chibios_context.h`.
pub fn add_nros_platform_chibios_build(build: &mut cc::Build) {
    let src_dir = nros_build_paths::nros_platform_chibios_src();
    build.include(nros_build_paths::nros_platform_cffi_include());
    build.include(&src_dir);
    for f in NROS_PLATFORM_CHIBIOS_SOURCES {
        build.file(src_dir.join(f));
    }
    // GitHub #7728 -- the image's priority ceiling (`chibios.priority_ceiling`),
    // when it states one; the port's own default (NORMALPRIO) otherwise.
    if let Some(ceiling) = priority_ceiling() {
        build.define(
            "NROS_CHIBIOS_PRIORITY_CEILING",
            ceiling.to_string().as_str(),
        );
    }
    // The sources and every header they open are declared by the compiler's
    // own depfiles, as for the ThreadX port: the caller compiles `build` and
    // calls `nros_cc_flags::header_deps::emit_header_deps`.
    nros_cc_flags::header_deps::track_header_deps(build);
}

// GitHub #7728.
/// The host's kernel, for an image whose host firmware owns `main` and the
/// ChibiOS kernel (ArduPilot): what the image states through the
/// `chibios.host_*` knobs. Stating `chibios.host_config_dir` selects the
/// external-kernel build, and then every other field is required: the port
/// compiles against exactly the kernel it links into, and the layout it
/// asserts is the one the host's own build reports, never a guess.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKernel {
    /// The directory holding the host's `chconf.h`, `halconf.h`, `mcuconf.h`.
    pub config_dir: std::path::PathBuf,
    /// The host's kernel, port, HAL and OSAL include directories.
    pub include_dirs: Vec<std::path::PathBuf>,
    /// `sizeof(thread_t)` in the host's build.
    pub sizeof_thread: usize,
    /// `sizeof(mutex_t)` in the host's build.
    pub sizeof_mutex: usize,
    /// `sizeof(semaphore_t)` in the host's build.
    pub sizeof_semaphore: usize,
}

/// The external-kernel build the image states, or `None` for the board's
/// self-hosted build. Panics (stopping the build) naming each `chibios.host_*`
/// knob that `chibios.host_config_dir` requires and nothing states.
#[must_use]
pub fn host_kernel() -> Option<HostKernel> {
    let config_dir = nros_zephyr_build::knob("NROS_CHIBIOS_HOST_CONFIG_DIR")
        .stated_str()
        .filter(|s| !s.is_empty())?;
    let include_dirs = nros_zephyr_build::knob("NROS_CHIBIOS_HOST_INCLUDE_DIRS").stated_str();
    // Each read in place, through the one knob reader, so a knob census sees
    // every name at its reader.
    let positive = |v: Option<usize>| v.filter(|&n| n > 0);
    let (thread, mutex, semaphore) = (
        positive(
            nros_zephyr_build::knob("NROS_CHIBIOS_HOST_SIZEOF_THREAD")
                .strict_env()
                .stated(),
        ),
        positive(
            nros_zephyr_build::knob("NROS_CHIBIOS_HOST_SIZEOF_MUTEX")
                .strict_env()
                .stated(),
        ),
        positive(
            nros_zephyr_build::knob("NROS_CHIBIOS_HOST_SIZEOF_SEMAPHORE")
                .strict_env()
                .stated(),
        ),
    );
    let mut missing = Vec::new();
    if include_dirs.as_deref().is_none_or(str::is_empty) {
        missing.push("chibios.host_include_dirs");
    }
    for (v, name) in [
        (thread, "chibios.host_sizeof_thread"),
        (mutex, "chibios.host_sizeof_mutex"),
        (semaphore, "chibios.host_sizeof_semaphore"),
    ] {
        if v.is_none() {
            missing.push(name);
        }
    }
    assert!(
        missing.is_empty(),
        "chibios.host_config_dir = {config_dir} selects the external-kernel build, which also \
         needs {}: the host's include dirs and the layout its own build reports, never a guess",
        missing.join(", ")
    );
    let config_dir = std::path::PathBuf::from(config_dir);
    assert!(
        config_dir.join("chconf.h").is_file(),
        "chibios.host_config_dir = {}: no chconf.h there",
        config_dir.display()
    );
    println!("cargo:rerun-if-changed={}", config_dir.display());
    Some(HostKernel {
        config_dir,
        include_dirs: include_dirs
            .unwrap_or_default()
            .split(':')
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from)
            .collect(),
        sizeof_thread: thread.unwrap_or_default(),
        sizeof_mutex: mutex.unwrap_or_default(),
        sizeof_semaphore: semaphore.unwrap_or_default(),
    })
}

/// Compile against `host` and carry its layout into the port's asserts.
pub fn apply_host_kernel(build: &mut cc::Build, host: &HostKernel) {
    build.include(&host.config_dir);
    build.includes(&host.include_dirs);
    build.define("NROS_CHIBIOS_HOST_KERNEL", "1");
    for (name, v) in [
        ("NROS_CHIBIOS_HOST_SIZEOF_THREAD", host.sizeof_thread),
        ("NROS_CHIBIOS_HOST_SIZEOF_MUTEX", host.sizeof_mutex),
        ("NROS_CHIBIOS_HOST_SIZEOF_SEMAPHORE", host.sizeof_semaphore),
    ] {
        build.define(name, v.to_string().as_str());
    }
}

/// The image's ChibiOS priority ceiling, through the one knob ladder: `None`
/// when nothing states it. A stated value outside `LOWPRIO..=HIGHPRIO`
/// (1..=255) stops the build rather than reaching the port's clamp.
#[must_use]
pub fn priority_ceiling() -> Option<u8> {
    let v = nros_zephyr_build::knob("NROS_CHIBIOS_PRIORITY_CEILING")
        .strict_env()
        .stated()?;
    match u8::try_from(v) {
        Ok(c) if c >= 1 => Some(c),
        _ => panic!(
            "chibios.priority_ceiling = {v}: a ChibiOS priority is 1 (LOWPRIO) to 255 (HIGHPRIO)"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every listed source exists, and every C file in the port is listed, so
    // a file added to the port cannot be left out of a board's build.
    #[test]
    fn the_source_list_is_the_ports_c_files() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../platform/nros-platform-chibios/src");
        let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".c"))
            .collect();
        on_disk.sort();
        let mut listed: Vec<String> = NROS_PLATFORM_CHIBIOS_SOURCES
            .iter()
            .map(|s| s.to_string())
            .collect();
        listed.sort();
        assert_eq!(listed, on_disk);
    }
}

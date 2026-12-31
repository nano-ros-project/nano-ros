//! Builds ChibiOS/RT + HAL for the Nucleo-H753ZI and links the image with
//! ChibiOS's own startup and linker script.
//!
//! * The ChibiOS tree comes from the one ladder (`[source.chibios]` in
//!   `nros-sdk-index.toml`): fetched into the store, never committed.
//! * WHICH files to compile, the include dirs and the linker-script dir are
//!   ChibiOS's facts, asked of its own make fragments through
//!   `chibios-sources.mk` -- never a list written here.
//! * The platform port (`nros-platform-chibios`) is compiled in the same
//!   build, against the same config.
//! * The kernel/HAL/MCU config is this board's `config/` (`chconf.h` mirrors a
//!   host flight firmware's kernel options; `c/board_chibios.c` refuses drift).

use nros_cc_flags::opt::NrosOptLevel as _; // GitHub #7696: a size profile reaches the C
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

struct Lists {
    csrc: Vec<PathBuf>,
    asm: Vec<PathBuf>,
    inc: Vec<PathBuf>,
    lddir: PathBuf,
}

fn chibios_lists(chibios: &Path, confdir: &Path, mk: &Path) -> Lists {
    let out = Command::new("make")
        .arg("-s")
        .arg("-f")
        .arg(mk)
        .arg(format!("CHIBIOS={}", chibios.display()))
        .arg(format!("CONFDIR={}", confdir.display()))
        .arg("print")
        .output()
        .unwrap_or_else(|e| panic!("nros-board-nucleo-h753zi-chibios: could not run make: {e}"));
    assert!(
        out.status.success(),
        "nros-board-nucleo-h753zi-chibios: `make -f {}` failed:\n{}",
        mk.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).expect("make printed UTF-8");
    let mut lists = Lists {
        csrc: Vec::new(),
        asm: Vec::new(),
        inc: Vec::new(),
        lddir: PathBuf::new(),
    };
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let key = words.next().unwrap_or_default();
        let mut paths = words.map(PathBuf::from);
        match key {
            "CSRC" => lists.csrc.extend(paths),
            "ASMXSRC" | "ASMSRC" => lists.asm.extend(paths),
            "INC" => lists.inc.extend(paths),
            "LDDIR" => lists.lddir = paths.next_back().unwrap_or_default(),
            _ => {}
        }
    }
    assert!(
        !lists.csrc.is_empty() && lists.lddir.is_dir(),
        "nros-board-nucleo-h753zi-chibios: ChibiOS's make fragments listed no sources \
         (is {} a ChibiOS 21.11 tree?)",
        chibios.display()
    );
    lists
}

/// The CPU and ABI flags for this target, from the ChibiOS platform's
/// `[arch.*]` profile: the one answer the rest of the tree reads too.
fn arch_cflags() -> Vec<String> {
    use nros_board_build::arch_flags;
    let target = env::var("TARGET").expect("cargo sets TARGET");
    let roots = arch_flags::platform_search_path()
        .expect("nros-board-nucleo-h753zi-chibios: no nano-ros platform descriptor root above it");
    for file in nros_board_build::platform_config::platform_descriptor_files(&roots) {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    match arch_flags::cflags_for_target(&roots, "chibios", &target) {
        Ok(Some(flags)) => flags,
        Ok(None) => panic!(
            "nros-board-nucleo-h753zi-chibios: no [arch.*] profile of platform `chibios` \
             admits TARGET=`{target}` (declared: {})",
            arch_flags::describe_profiles(&roots, "chibios")
        ),
        Err(e) => panic!("nros-board-nucleo-h753zi-chibios: reading arch profiles: {e}"),
    }
}

fn main() {
    // GitHub #7728 -- the ceiling the port is compiled with, as a Rust const,
    // so `nros::main!` can judge an image's sched task table against it in the
    // image's own crate (a const assertion), never by reading the knob itself.
    let ceiling = nros_board_build::chibios_sources::priority_ceiling().unwrap_or(128);
    let out = PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(
        out.join("chibios_ceiling.rs"),
        format!(
            "/// The highest ChibiOS priority this image's tasks map under \
             (`chibios.priority_ceiling`; NORMALPRIO, 128, when nothing states it).\n\
             pub const PRIORITY_CEILING: u8 = {ceiling};\n"
        ),
    )
    .expect("write chibios_ceiling.rs");
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let confdir = manifest.join("config");
    let mk = manifest.join("chibios-sources.mk");
    let shim = manifest.join("c/board_chibios.c");
    let no_unwind = manifest.join("c/no_unwind.c");
    for p in [&confdir, &mk, &shim, &no_unwind] {
        println!("cargo:rerun-if-changed={}", p.display());
    }
    println!("cargo:rerun-if-changed=build.rs");

    println!("cargo::rustc-check-cfg=cfg(nros_chibios_host_kernel)");

    // Host builds (a workspace `cargo check`, rustdoc) compile the Rust side
    // only; the C side is a Cortex-M7 build.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("none") {
        return;
    }

    // GitHub #7728 -- the external-kernel build: a host firmware (ArduPilot)
    // owns main, the kernel and the HAL, so this archive carries the port and
    // the shim only, compiled against the HOST's headers and config, with no
    // kernel, HAL, vector table or linker script of its own.
    if let Some(host) = nros_board_build::chibios_sources::host_kernel() {
        println!("cargo:rustc-cfg=nros_chibios_host_kernel");
        let mut build = cc::Build::new();
        build
            .compiler("arm-none-eabi-gcc")
            .file(&shim)
            .file(&no_unwind)
            .flag("-fomit-frame-pointer")
            .define("CORTEX_USE_FPU", "TRUE")
            .nros_opt_level("2")
            .warnings(false);
        nros_board_build::chibios_sources::apply_host_kernel(&mut build, &host);
        for flag in arch_cflags() {
            build.flag(&flag);
        }
        nros_cc_flags::header_deps::track_header_deps(&mut build);
        nros_board_build::chibios_sources::add_nros_platform_chibios_build(&mut build);
        nros_board_build::can_unsupported::add_defaults(&mut build, "nucleo-h753zi-chibios");
        nros_cc_flags::compile_commands::compile(&mut build, "nros_board_chibios");
        nros_cc_flags::header_deps::emit_header_deps(&PathBuf::from(
            env::var("OUT_DIR").expect("cargo sets OUT_DIR"),
        ));
        return;
    }

    let chibios = nros_build_paths::locate::source("chibios");
    let lists = chibios_lists(&chibios, &confdir, &mk);

    let mut build = cc::Build::new();
    build
        .compiler("arm-none-eabi-gcc")
        .include(&confdir)
        .includes(&lists.inc)
        .files(&lists.csrc)
        .files(&lists.asm)
        .file(&shim)
        .file(&no_unwind)
        .flag("-fomit-frame-pointer")
        .define("CORTEX_USE_FPU", "TRUE")
        .nros_opt_level("2")
        .warnings(false);
    for flag in arch_cflags() {
        build.flag(&flag);
    }
    nros_cc_flags::header_deps::track_header_deps(&mut build);
    // The ChibiOS platform port (`nros-platform-chibios`), compiled against
    // this board's kernel config like the kernel itself.
    nros_board_build::chibios_sources::add_nros_platform_chibios_build(&mut build);
    // No CAN backend on this board: the weak fail-loud defaults, naming it.
    nros_board_build::can_unsupported::add_defaults(&mut build, "nucleo-h753zi-chibios");
    nros_cc_flags::compile_commands::compile(&mut build, "nros_board_chibios");
    nros_cc_flags::header_deps::emit_header_deps(&PathBuf::from(
        env::var("OUT_DIR").expect("cargo sets OUT_DIR"),
    ));

    // The script's INCLUDEs (rules_*.ld) resolve through this search dir. The
    // script itself, the stack sizes and the linker (ChibiOS's scripts use GNU
    // ld syntax rust-lld does not parse) are the board descriptor's
    // `cargo_config`: a dependency's `rustc-link-arg` never reaches the image.
    println!("cargo:rustc-link-search={}", lists.lddir.display());
}

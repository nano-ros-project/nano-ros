//! A Rust image that publishes links its publish staging region.
//!
//! A Rust publish serialises into its publisher's own staging slot, a slice of
//! `nros_node::executor::tx_slots::TX_REGION`, so no stack frame scales with
//! the message (GitHub #7888). The component road is how a workspace image
//! publishes: `nros::main!` registers the components, each declared
//! publisher is created by the runtime, and `ctx.publish` serialises. The
//! first cut claimed slots only for publishers made through the typed
//! constructor, so a component image claimed none: on the FreeRTOS talker the
//! region was gone from the link, `POOL` was folded to one byte, and every
//! component publish still serialised into a stack array the size of its
//! message. The native talker kept the region for another reason, so it did
//! not show the gap.
//!
//! Whether the region is linked is a link-time fact no unit test sees, so
//! this reads the linked ELF.

use nros_tests::{
    TestResult,
    fixtures::{
        build_native_workspace_rust_entry, build_workspace_rust_cross_entry,
        freertos::build_freertos_talker,
    },
};
use std::{path::Path, process::Command};

/// The `nm` that reads a FreeRTOS (Cortex-M) image.
const ARM_NM: &str = "arm-none-eabi-nm";
/// The `nm` that reads a host image.
const HOST_NM: &str = "nm";

/// `nm -S` over a prebuilt artifact (reading, not building).
fn nm_sized_symbols(nm: &str, binary: &Path) -> String {
    let available = Command::new(nm)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !available {
        nros_tests::unmet!(
            "{nm} is not on PATH; the linked image at {} cannot be read \
             symbolically on this host",
            binary.display()
        );
    }
    let out = Command::new(nm)
        .arg("-S")
        .arg(binary)
        .output()
        .unwrap_or_else(|e| panic!("{nm} -S {}: {e}", binary.display()));
    assert!(
        out.status.success(),
        "{nm} failed on {}: the image exists, so this is a toolchain fault",
        binary.display()
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The size `nm -S` reports for the first symbol whose line contains `name`.
fn symbol_size(syms: &str, name: &str) -> Option<u64> {
    syms.lines().filter(|l| l.contains(name)).find_map(|l| {
        let mut words = l.split_whitespace();
        let _addr = words.next()?;
        u64::from_str_radix(words.next()?, 16).ok()
    })
}

/// Assert `binary`, a Rust image with a component publisher, links a
/// non-empty publish staging region.
fn assert_links_staging_region(nm: &str, binary: &Path) {
    let syms = nm_sized_symbols(nm, binary);
    // Positive control: a Rust image opens its executor over the default
    // backing. Without it this is not the image the test is about.
    assert!(
        syms.contains("EXECUTOR_BACKING"),
        "{} links no Rust executor backing, so it is not a Rust image",
        binary.display()
    );
    let size = symbol_size(&syms, "TX_REGION");
    assert!(
        size.is_some_and(|s| s > 0),
        "{} links no publish staging region (TX_REGION: {size:?}), so its \
         component publishers claimed no slot and serialise on the stack. \
         The component runtime must create each declared publisher with \
         `create_generic_publisher_staged`.",
        binary.display()
    );
}

/// The image the gap was measured on: the Rust workspace's FreeRTOS entry
/// (row `workspace-rust-qemu-freertos`), every publisher a component's.
#[test]
fn a_freertos_rust_workspace_image_links_its_publish_staging_region() -> TestResult<()> {
    let entry = build_workspace_rust_cross_entry(
        "workspace-rust-qemu-freertos",
        "thumbv7m-none-eabi",
        "freertos_entry",
    )?;
    assert_links_staging_region(ARM_NM, &entry);
    Ok(())
}

/// The one-package FreeRTOS talker, on the same component road.
#[test]
fn a_freertos_rust_component_image_links_its_publish_staging_region() -> TestResult<()> {
    assert_links_staging_region(ARM_NM, build_freertos_talker()?);
    Ok(())
}

#[test]
fn a_host_rust_component_image_links_its_publish_staging_region() -> TestResult<()> {
    assert_links_staging_region(HOST_NM, build_native_workspace_rust_entry()?);
    Ok(())
}

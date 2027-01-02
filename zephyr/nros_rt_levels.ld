/*
 * GitHub #6645 -- the real-time levels a Rust image's `nros::main!` embeds
 * (`.nros_rt_levels`, no SHF_ALLOC), given an output section of their own so
 * the link places them instead of warning about an orphan: Zephyr links with
 * `--orphan-handling=warn` by default (CONFIG_LINKER_ORPHAN_SECTION_WARN).
 * Included by zephyr/CMakeLists.txt through `zephyr_linker_sources(SECTIONS
 * ...)`.
 *
 * INFO: not allocated, so no loadable segment holds it and it costs the
 * image no flash and no RAM. `nros build` reads the levels out of the Rust
 * archive, not out of this image. An image with no Rust entry has no such
 * input, and the empty output section is dropped.
 */
.nros_rt_levels 0 (INFO) :
{
    KEEP(*(.nros_rt_levels))
}

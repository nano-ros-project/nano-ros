//! GitHub #7728 fixture -- the start/stop entry on ChibiOS. `system.toml`
//! states `[image.ss] entry_shape = "start-stop"`, so `nros::main!` emits no
//! `main`: it exports `nros_app_start` / `nros_app_stop`, and `host/main.c`
//! (which owns `main` and the kernel) links this archive and calls them.

#![no_std]

nros::main!(launch = "ss_bringup");

// The board leaves the panic ending to the image (`panic = "own"`): report it
// on the console and stop this thread, as the conformance image does. The
// host firmware's own threads keep running.
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    nros_board_nucleo_h753zi_chibios::console_line(format_args!("nros: panicked: {info}"));
    loop {
        core::hint::spin_loop();
    }
}

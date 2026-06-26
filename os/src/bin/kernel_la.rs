//! Minimal LoongArch64 kernel entry used while bringing up the backend.

#![deny(missing_docs)]
#![deny(warnings)]
#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;

#[path = "../arch/loongarch64/mod.rs"]
mod loongarch64;

global_asm!(include_str!("../arch/loongarch64/entry.S"));

/// Early LoongArch64 Rust entry.
#[no_mangle]
pub extern "C" fn rust_main_la() -> ! {
    let _ = (
        loongarch64::platform::KERNEL_BASE,
        loongarch64::platform::UART_BASE,
        loongarch64::platform::UART_SIZE,
        loongarch64::platform::UART_CLOCK_FREQ,
        loongarch64::platform::LOW_MEMORY_BASE,
        loongarch64::platform::LOW_MEMORY_SIZE,
        loongarch64::platform::HIGH_MEMORY_BASE,
        loongarch64::platform::HIGH_MEMORY_SIZE,
    );
    loongarch64::platform::console_write_str("[kernel-la] Hello from LoongArch64\n");
    loongarch64::platform::halt();
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    loongarch64::platform::console_write_fmt(format_args!("[kernel-la] panic: {info}\n"));
    loongarch64::platform::halt();
}

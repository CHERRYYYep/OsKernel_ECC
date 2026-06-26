//! LoongArch64 QEMU virt platform hooks.

use core::fmt::{self, Write};
use core::ptr::{read_volatile, write_volatile};

/// QEMU virt kernel base used by the LoongArch64 linker script.
pub const KERNEL_BASE: usize = 0x9000_0000;

/// UART base from QEMU `virt` DTB: `serial@1fe001e0`.
pub const UART_BASE: usize = 0x1fe0_01e0;

/// UART register window size reported by QEMU `virt` DTB.
pub const UART_SIZE: usize = 0x100;

/// UART clock frequency reported by QEMU `virt` DTB.
pub const UART_CLOCK_FREQ: usize = 100_000_000;

/// Low memory window reported by QEMU `virt` DTB.
pub const LOW_MEMORY_BASE: usize = 0;

/// Low memory window size reported by QEMU `virt` DTB.
pub const LOW_MEMORY_SIZE: usize = 0x1000_0000;

/// High memory window base reported by QEMU `virt` DTB.
pub const HIGH_MEMORY_BASE: usize = KERNEL_BASE;

/// High memory window size reported by QEMU `virt` DTB.
pub const HIGH_MEMORY_SIZE: usize = 0x3000_0000;

const UART_THR: usize = 0;
const UART_LSR: usize = 5;
const UART_LSR_THRE: u8 = 1 << 5;

struct Console;

impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        console_write_str(s);
        Ok(())
    }
}

/// Write one byte to the LoongArch64 early UART.
pub fn console_putchar(byte: u8) {
    if byte == b'\n' {
        console_putchar(b'\r');
    }
    while unsafe { read_uart(UART_LSR) } & UART_LSR_THRE == 0 {
        core::hint::spin_loop();
    }
    unsafe {
        write_uart(UART_THR, byte);
    }
}

/// Write a string to the LoongArch64 early UART.
pub fn console_write_str(s: &str) {
    for byte in s.bytes() {
        console_putchar(byte);
    }
}

/// Write formatted text to the LoongArch64 early UART.
pub fn console_write_fmt(args: fmt::Arguments<'_>) {
    let _ = Console.write_fmt(args);
}

/// Read the current LoongArch64 timer value.
///
/// The early backend has not wired the QEMU virt timer yet, so this returns a
/// stable placeholder and keeps the unsupported state explicit in logs.
pub fn read_timer() -> usize {
    0
}

/// Program the next LoongArch64 timer interrupt.
///
/// Timer interrupts are not enabled in the early backend yet.
pub fn set_timer(_next: usize) {
    console_write_str("[kernel-la] timer set unsupported\n");
}

/// Shut down the LoongArch64 platform.
///
/// A real QEMU exit or firmware reset path is not wired yet, so this reports
/// the limitation and halts.
pub fn shutdown() -> ! {
    console_write_str("[kernel-la] shutdown unsupported; halt\n");
    halt();
}

/// Halt the LoongArch64 CPU in a low-power loop.
pub fn halt() -> ! {
    loop {
        core::hint::spin_loop();
    }
}

unsafe fn read_uart(offset: usize) -> u8 {
    // SAFETY: The caller guarantees `offset` selects a byte-wide register in
    // the QEMU `virt` ns16550a UART MMIO window. Volatile is required because
    // device registers are not normal memory.
    unsafe { read_volatile((UART_BASE + offset) as *const u8) }
}

unsafe fn write_uart(offset: usize, value: u8) {
    // SAFETY: The caller guarantees `offset` selects a byte-wide register in
    // the QEMU `virt` ns16550a UART MMIO window. Volatile is required because
    // device registers are not normal memory.
    unsafe { write_volatile((UART_BASE + offset) as *mut u8, value) };
}

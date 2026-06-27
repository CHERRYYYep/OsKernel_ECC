//! RISC-V 64 platform hooks for the current QEMU virt target.

/// Clock frequency used by timer code on the current QEMU virt platform.
pub use crate::board::CLOCK_FREQ;
/// Memory-mapped I/O ranges required by the current QEMU virt platform.
pub use crate::board::MMIO;

/// End of physical memory used by the RISC-V frame allocator.
pub const MEMORY_END: usize = 0x8800_0000;

use crate::board::QEMUExit;

/// Write one byte to the platform console.
pub fn console_putchar(c: usize) {
    super::sbi::console_putchar(c);
}

/// Read one byte from the platform console, or `usize::MAX` if none is ready.
pub fn console_getchar() -> usize {
    super::sbi::console_getchar()
}

/// Program the next platform timer interrupt.
pub fn set_timer(timer: usize) {
    super::sbi::set_timer(timer);
}

/// Read the current architecture timer counter.
pub fn read_timer() -> usize {
    riscv::register::time::read()
}

/// Shut down the current platform.
pub fn shutdown() -> ! {
    super::sbi::shutdown()
}

/// Exit QEMU with a successful status on the current platform.
pub fn exit_success() -> ! {
    crate::board::QEMU_EXIT_HANDLE.exit_success()
}

/// Exit QEMU with a failure status on the current platform.
pub fn exit_failure() -> ! {
    crate::board::QEMU_EXIT_HANDLE.exit_failure()
}

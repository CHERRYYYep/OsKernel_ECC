//! LoongArch64 QEMU virt platform constants.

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

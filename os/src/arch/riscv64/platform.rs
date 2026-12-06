//! RISC-V 64 platform hooks and QEMU `virt` board definitions.

use core::arch::asm;

/// Machine string reported by `uname`.
pub const UTS_MACHINE: &[u8] = b"riscv64\0";

/// Clock frequency used by timer code on the QEMU `virt` platform.
pub const CLOCK_FREQ: usize = 12_500_000;

/// Kernel stack size per task on RISC-V 64.
pub const KERNEL_STACK_SIZE: usize = 4096 * 2;

/// End of physical memory used by the RISC-V frame allocator (256 MiB window
/// starting at `0x8000_0000`, compatible with `-m 256M` and larger RAM sizes).
pub const MEMORY_END: usize = 0x9000_0000;

/// Memory-mapped I/O ranges required by the RISC-V QEMU `virt` platform.
pub const MMIO: &[(usize, usize)] = &[
    (0x0010_0000, 0x00_2000), // VIRT_TEST/RTC in virt machine
    (0x1000_0000, 0x00_1000), // UART0 in virt machine
    (0x1000_1000, 0x00_8000), // VirtIO MMIO slots 0..7 in virt machine
];

const VIRT_TEST_ADDR: u64 = 0x10_0000;
const EXIT_SUCCESS: u32 = 0x5555;
const EXIT_FAILURE_FLAG: u32 = 0x3333;
const EXIT_FAILURE: u32 = (1 << 16) | EXIT_FAILURE_FLAG;

fn qemu_exit(code: u32) -> ! {
    let exit_va = super::paging::phys_to_kernel_addr(VIRT_TEST_ADDR as usize);
    unsafe {
        // SAFETY: `VIRT_TEST_ADDR` is mapped in `MMIO` at its higher-half
        // linear address and corresponds to the QEMU `virt` sifive_test finisher.
        asm!(
            "sw {0}, 0({1})",
            in(reg) code,
            in(reg) exit_va,
        );
        loop {
            asm!("wfi", options(nomem, nostack));
        }
    }
}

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
    qemu_exit(EXIT_SUCCESS)
}

/// Exit QEMU with a failure status on the current platform.
pub fn exit_failure() -> ! {
    qemu_exit(EXIT_FAILURE)
}

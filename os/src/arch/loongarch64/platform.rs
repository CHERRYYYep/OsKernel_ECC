//! LoongArch64 QEMU virt platform hooks.

use core::arch::asm;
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

/// Timer frequency used by generic timer code on QEMU `virt`.
pub const CLOCK_FREQ: usize = 100_000_000;

/// Low memory window reported by QEMU `virt` DTB.
pub const LOW_MEMORY_BASE: usize = 0;

/// Low memory window size reported by QEMU `virt` DTB.
pub const LOW_MEMORY_SIZE: usize = 0x1000_0000;

/// High memory window base reported by QEMU `virt` DTB.
pub const HIGH_MEMORY_BASE: usize = KERNEL_BASE;

/// High memory window size reported by QEMU `virt` DTB.
pub const HIGH_MEMORY_SIZE: usize = 0x3000_0000;

/// End of physical memory used by the planned LoongArch64 frame allocator.
pub const MEMORY_END: usize = HIGH_MEMORY_BASE + HIGH_MEMORY_SIZE;

/// Memory-mapped I/O ranges required by the LoongArch64 QEMU `virt` platform.
pub const MMIO: &[(usize, usize)] = &[
    (UART_BASE, UART_SIZE),
    (0x1800_4000, 0x0000_c000),
    (0x2000_0000, 0x0800_0000),
    (0x4000_0000, 0x4000_0000),
];

const UART_THR: usize = 0;
const UART_LSR: usize = 5;
const UART_LSR_THRE: u8 = 1 << 5;
const CSR_CRMD: usize = 0x0;
const CSR_TCFG: usize = 0x41;
const CSR_TICLR: usize = 0x44;
const CRMD_PG: usize = 1 << 4;
const DMW_PABITS: usize = 48;
const DMW0_BASE: usize = 0x8000usize << DMW_PABITS;
const PA_MASK: usize = (1usize << DMW_PABITS) - 1;
const TCFG_ENABLE: usize = 1 << 0;
const TCFG_INITVAL_SHIFT: usize = 2;

struct Console;

impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        console_write_str(s);
        Ok(())
    }
}

/// Write one byte to the LoongArch64 early UART.
pub fn console_putchar(byte: usize) {
    let byte = byte as u8;
    if byte == b'\n' {
        console_putchar(b'\r' as usize);
    }
    while unsafe { read_uart(UART_LSR) } & UART_LSR_THRE == 0 {
        core::hint::spin_loop();
    }
    unsafe {
        write_uart(UART_THR, byte);
    }
}

/// Read one byte from the LoongArch64 early UART.
pub fn console_getchar() -> usize {
    usize::MAX
}

/// Write a string to the LoongArch64 early UART.
pub fn console_write_str(s: &str) {
    for byte in s.bytes() {
        console_putchar(byte as usize);
    }
}

/// Write formatted text to the LoongArch64 early UART.
pub fn console_write_fmt(args: fmt::Arguments<'_>) {
    let _ = Console.write_fmt(args);
}

/// Read the current LoongArch64 timer value.
pub fn read_timer() -> usize {
    let ticks: usize;
    unsafe {
        // SAFETY: `rdtime.d` reads the architectural stable counter and does
        // not mutate memory or privilege state.
        asm!("rdtime.d {ticks}, $r0", ticks = out(reg) ticks, options(nomem, nostack));
    }
    ticks
}

/// Program the next LoongArch64 timer interrupt.
///
/// The early backend programs the per-CPU timer CSR but does not enable global
/// interrupts or enter the scheduler yet.
pub fn set_timer(next: usize) {
    let now = read_timer();
    let max_delta = usize::MAX >> TCFG_INITVAL_SHIFT;
    let delta = next.saturating_sub(now).clamp(1, max_delta);
    let config = (delta << TCFG_INITVAL_SHIFT) | TCFG_ENABLE;
    unsafe {
        // SAFETY: `CSR.TICLR` acknowledges a pending local timer interrupt,
        // and `CSR.TCFG` programs the local timer. This early single-core path
        // has not enabled interrupt dispatch yet, so only the local timer CSR
        // state is changed.
        asm!(
            "csrwr {clear}, {ticlr}",
            "csrwr {config}, {tcfg}",
            clear = in(reg) 1usize,
            ticlr = const CSR_TICLR,
            config = in(reg) config,
            tcfg = const CSR_TCFG,
            options(nomem, nostack)
        );
    }
    console_write_fmt(format_args!(
        "[kernel-la] timer set next={next} delta={delta}\n"
    ));
}

/// Shut down the LoongArch64 platform.
///
/// A real QEMU exit or firmware reset path is not wired yet, so this reports
/// the limitation and halts.
pub fn shutdown() -> ! {
    console_write_str("[kernel-la] shutdown unsupported; halt\n");
    halt();
}

/// Exit QEMU with success if the platform supports it.
///
/// QEMU LoongArch64 `virt` exit MMIO is not wired in this backend yet.
pub fn exit_success() -> ! {
    console_write_str("[kernel-la] exit success unsupported; halt\n");
    halt();
}

/// Exit QEMU with failure if the platform supports it.
///
/// QEMU LoongArch64 `virt` exit MMIO is not wired in this backend yet.
pub fn exit_failure() -> ! {
    console_write_str("[kernel-la] exit failure unsupported; halt\n");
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
    unsafe { read_volatile(uart_register_addr(offset) as *const u8) }
}

unsafe fn write_uart(offset: usize, value: u8) {
    // SAFETY: The caller guarantees `offset` selects a byte-wide register in
    // the QEMU `virt` ns16550a UART MMIO window. Volatile is required because
    // device registers are not normal memory.
    unsafe { write_volatile(uart_register_addr(offset) as *mut u8, value) };
}

fn uart_register_addr(offset: usize) -> usize {
    let physical = UART_BASE + offset;
    if paging_enabled() {
        DMW0_BASE | (physical & PA_MASK)
    } else {
        physical
    }
}

fn paging_enabled() -> bool {
    let crmd: usize;
    unsafe {
        // SAFETY: `CSR.CRMD` is readable in kernel privilege. The read only
        // snapshots processor state and does not access Rust-managed memory.
        asm!("csrrd {crmd}, {csr}", crmd = out(reg) crmd, csr = const CSR_CRMD, options(nomem, nostack));
    }
    crmd & CRMD_PG != 0
}

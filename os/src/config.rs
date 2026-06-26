//! Constants in the kernel

#[allow(unused)]

/// user app's stack size
pub const USER_STACK_SIZE: usize = 256 * 1024;
/// kernel stack size
pub const KERNEL_STACK_SIZE: usize = 4096 * 2;
/// kernel heap size
pub const KERNEL_HEAP_SIZE: usize = 0x400_0000;
/// physical memory end address
pub const MEMORY_END: usize = 0x88000000;
/// page size : 4KB
pub use crate::arch::riscv64::paging::PAGE_SIZE;
/// page size bits: 12
pub use crate::arch::riscv64::paging::PAGE_SIZE_BITS;
/// the virtual addr of trapoline
pub use crate::arch::riscv64::paging::TRAMPOLINE;
/// the virtual addr of trap context
pub use crate::arch::riscv64::paging::TRAP_CONTEXT_BASE;
/// qemu board info
pub use crate::arch::platform::{CLOCK_FREQ, MMIO};

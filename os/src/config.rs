//! Constants in the kernel

#[allow(unused)]

/// user app's stack size
pub const USER_STACK_SIZE: usize = 256 * 1024;
/// kernel stack size
#[cfg(not(target_arch = "loongarch64"))]
pub const KERNEL_STACK_SIZE: usize = 4096 * 2;
/// kernel stack size
#[cfg(target_arch = "loongarch64")]
pub const KERNEL_STACK_SIZE: usize = 4096 * 4;
/// kernel heap size
pub const KERNEL_HEAP_SIZE: usize = 0x400_0000;
/// page size : 4KB
pub use crate::arch::paging::PAGE_SIZE;
/// page size bits: 12
pub use crate::arch::paging::PAGE_SIZE_BITS;
/// the virtual addr of trapoline
pub use crate::arch::paging::TRAMPOLINE;
/// the virtual addr of trap context
pub use crate::arch::paging::TRAP_CONTEXT_BASE;
/// physical memory end address
pub use crate::arch::platform::MEMORY_END;
/// qemu board info
pub use crate::arch::platform::{CLOCK_FREQ, MMIO};

//! Architecture-independent kernel constants and platform re-exports.

/// User application stack size.
pub const USER_STACK_SIZE: usize = 256 * 1024;
/// Kernel stack size per task (defined by the active architecture platform).
pub use crate::arch::platform::KERNEL_STACK_SIZE;
/// Kernel heap size.
pub const KERNEL_HEAP_SIZE: usize = 0x400_0000;
/// Page size (4 KiB).
pub use crate::arch::paging::PAGE_SIZE;
/// Page size shift bits.
pub use crate::arch::paging::PAGE_SIZE_BITS;
/// Virtual address of the trap trampoline page.
pub use crate::arch::paging::TRAMPOLINE;
/// Base virtual address of per-task trap contexts.
pub use crate::arch::paging::TRAP_CONTEXT_BASE;
/// End of usable physical memory.
pub use crate::arch::platform::MEMORY_END;
/// Platform clock frequency and MMIO ranges.
pub use crate::arch::platform::{CLOCK_FREQ, MMIO};

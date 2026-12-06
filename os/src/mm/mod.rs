//! Memory management implementation
//!
//! SV39 page-based virtual-memory architecture for RV64 systems, and
//! everything about memory management, like frame allocator, page table,
//! map area and memory set, is implemented here.
//!
//! Every task or process has a memory_set to control its virtual memory.

mod address;
mod frame_allocator;
mod heap_allocator;
mod memory_set;
mod memory_set_user;
mod page_table;
mod page_table_user;
mod pte;

pub use address::{PhysAddr, PhysPageNum, StepByOne, VPNRange, VirtAddr, VirtPageNum};
#[cfg(target_arch = "loongarch64")]
pub use frame_allocator::frame_alloc_contiguous;
pub use frame_allocator::{frame_alloc, frame_dealloc, init_frame_allocator, FrameTracker};
pub use heap_allocator::init_heap;
pub use memory_set::remap_test;
pub use memory_set::{kernel_token, MapPermission, MemorySet, KERNEL_SPACE};
pub use memory_set_user::ElfInfo;
pub use page_table::PageTable;
pub use page_table_user::{
    ensure_current_user_range_writable, translated_byte_buffer, translated_ref, translated_refmut,
    translated_str, translated_writable_byte_buffer, UserBuffer, UserBufferIterator,
};
pub use pte::PTEFlags;
pub use pte::PageTableEntry;

/// initiate heap allocator, frame allocator and kernel space
pub fn init() {
    heap_allocator::init_heap();
    frame_allocator::init_frame_allocator();
    crate::arch::paging::init_kernel_space(kernel_token());
}

//! LoongArch64 paging preparation hooks.
//!
//! Paging is intentionally disabled in the current LoongArch64 bring-up path.
//! This module records the page-size assumptions and provides a single status
//! hook so upper boot code can report the current state without touching the
//! RISC-V SV39 implementation.

use super::platform;

/// Page size used by the planned LoongArch64 paging backend.
pub const PAGE_SIZE: usize = 4096;

/// Page size shift used by the planned LoongArch64 paging backend.
pub const PAGE_SIZE_BITS: usize = 12;

/// Number of entries in one 4 KiB page table page.
pub const PTE_COUNT: usize = PAGE_SIZE / core::mem::size_of::<usize>();

/// Planned page table levels for LoongArch64 4 KiB pages.
pub const PAGE_TABLE_LEVELS: usize = 4;

/// Current LoongArch64 paging state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PagingStatus {
    /// Paging is not enabled and no TLB/page-table switch is performed.
    Disabled,
}

/// Return the current LoongArch64 paging state.
pub fn status() -> PagingStatus {
    PagingStatus::Disabled
}

/// Report the current paging state through the early console.
pub fn report_status() {
    let status = status();
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging status={status:?} page_size={} page_bits={} levels={} pte_count={}\n",
        PAGE_SIZE, PAGE_SIZE_BITS, PAGE_TABLE_LEVELS, PTE_COUNT
    ));
}

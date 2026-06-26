//! LoongArch64 paging preparation hooks.
//!
//! Paging is intentionally disabled in the current LoongArch64 bring-up path.
//! This module records the LA64 4 KiB page-table assumptions and exposes the
//! same small shape used by the RISC-V paging backend without switching the
//! running address space yet.

use super::platform;
use core::arch::asm;

/// Page size used by the LoongArch64 paging backend.
pub const PAGE_SIZE: usize = 4096;

/// Page size shift used by the LoongArch64 paging backend.
pub const PAGE_SIZE_BITS: usize = 12;

/// Physical address width used by the current QEMU `virt` memory layout.
pub const PA_WIDTH: usize = 48;

/// Virtual address width used by the planned 4-level LA64 page tables.
pub const VA_WIDTH: usize = 48;

/// Physical page number width used by the LoongArch64 paging backend.
pub const PPN_WIDTH: usize = PA_WIDTH - PAGE_SIZE_BITS;

/// Virtual page number width used by the LoongArch64 paging backend.
pub const VPN_WIDTH: usize = VA_WIDTH - PAGE_SIZE_BITS;

/// Number of entries in one 4 KiB page table page.
pub const PTE_COUNT: usize = PAGE_SIZE / core::mem::size_of::<usize>();

/// Page table levels for LoongArch64 4 KiB pages.
pub const PAGE_TABLE_LEVELS: usize = 4;

/// Mask selecting one LoongArch64 VPN index.
pub const VPN_INDEX_MASK: usize = PTE_COUNT - 1;

/// Bit shift of the physical page number inside a LoongArch64 PTE.
pub const PTE_PPN_SHIFT: usize = PAGE_SIZE_BITS;

/// Mask for the physical page number field inside a LoongArch64 PTE.
pub const PTE_PPN_MASK: usize = (1usize << PPN_WIDTH) - 1;

/// Valid mapping bit in a LoongArch64 PTE.
pub const PTE_FLAG_VALID: usize = 1 << 0;

/// Dirty/writable mapping bit in a LoongArch64 PTE.
pub const PTE_FLAG_DIRTY: usize = 1 << 1;

/// Privilege level field shift in a LoongArch64 PTE.
pub const PTE_PLV_SHIFT: usize = 2;

/// Privilege level field mask in a LoongArch64 PTE.
pub const PTE_PLV_MASK: usize = 0b11 << PTE_PLV_SHIFT;

/// Cache attribute field shift in a LoongArch64 PTE.
pub const PTE_MAT_SHIFT: usize = 4;

/// Cache attribute field mask in a LoongArch64 PTE.
pub const PTE_MAT_MASK: usize = 0b11 << PTE_MAT_SHIFT;

/// Global mapping bit in a LoongArch64 PTE.
pub const PTE_FLAG_GLOBAL: usize = 1 << 6;

/// No-read protection bit in a LoongArch64 PTE.
pub const PTE_FLAG_NO_READ: usize = 1usize << 61;

/// No-execute protection bit in a LoongArch64 PTE.
pub const PTE_FLAG_NO_EXECUTE: usize = 1usize << 62;

/// Restricted privilege level enable bit in a LoongArch64 PTE.
pub const PTE_FLAG_RESTRICTED_PLV: usize = 1usize << 63;

/// Kernel privilege level encoded in a LoongArch64 PTE.
pub const PTE_PLV_KERNEL: usize = 0 << PTE_PLV_SHIFT;

/// User privilege level encoded in a LoongArch64 PTE.
pub const PTE_PLV_USER: usize = 3 << PTE_PLV_SHIFT;

/// Strongly ordered uncached memory attribute.
pub const PTE_MAT_STRONG_ORDERED_UNCACHED: usize = 0 << PTE_MAT_SHIFT;

/// Coherent cached memory attribute used for normal RAM.
pub const PTE_MAT_COHERENT_CACHED: usize = 1 << PTE_MAT_SHIFT;

/// Weakly ordered uncached memory attribute used for MMIO mappings.
pub const PTE_MAT_WEAK_ORDERED_UNCACHED: usize = 2 << PTE_MAT_SHIFT;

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

/// Mask a physical address to the supported width.
pub const fn mask_phys_addr(addr: usize) -> usize {
    addr & ((1usize << PA_WIDTH) - 1)
}

/// Mask a physical page number to the supported width.
pub const fn mask_phys_page_num(ppn: usize) -> usize {
    ppn & PTE_PPN_MASK
}

/// Mask a virtual address to the supported LA64 canonical low bits.
pub const fn mask_virt_addr(addr: usize) -> usize {
    addr & ((1usize << VA_WIDTH) - 1)
}

/// Mask a virtual page number to the supported LA64 canonical low bits.
pub const fn mask_virt_page_num(vpn: usize) -> usize {
    vpn & ((1usize << VPN_WIDTH) - 1)
}

/// Sign-extend a masked LA64 virtual address to `usize`.
pub const fn sign_extend_virt_addr(addr: usize) -> usize {
    if addr >= (1usize << (VA_WIDTH - 1)) {
        addr | (!((1usize << VA_WIDTH) - 1))
    } else {
        addr
    }
}

/// Extract the physical page number field from a LoongArch64 PTE.
pub const fn pte_ppn(bits: usize) -> usize {
    (bits >> PTE_PPN_SHIFT) & PTE_PPN_MASK
}

/// Build raw LoongArch64 PTE bits from a physical page number and flag bits.
pub const fn pte_bits(ppn: usize, flags: usize) -> usize {
    ((ppn & PTE_PPN_MASK) << PTE_PPN_SHIFT) | encode_generic_flags(flags as u8)
}

const fn raw_pte_bits(ppn: usize, flags: usize) -> usize {
    ((ppn & PTE_PPN_MASK) << PTE_PPN_SHIFT) | flags
}

/// Extract generic page-table flags from raw LoongArch64 PTE bits.
pub const fn pte_flags(bits: usize) -> u8 {
    let mut flags = 0u8;
    if bits & PTE_FLAG_VALID != 0 {
        flags |= 1 << 0;
    }
    if bits & PTE_FLAG_NO_READ == 0 {
        flags |= 1 << 1;
    }
    if bits & PTE_FLAG_DIRTY != 0 {
        flags |= 1 << 2;
    }
    if bits & PTE_FLAG_NO_EXECUTE == 0 {
        flags |= 1 << 3;
    }
    if bits & PTE_PLV_MASK == PTE_PLV_USER {
        flags |= 1 << 4;
    }
    if bits & PTE_FLAG_GLOBAL != 0 {
        flags |= 1 << 5;
    }
    flags
}

/// Extract the root physical page number from a LoongArch64 page-table token.
pub const fn token_ppn(token: usize) -> usize {
    token & PTE_PPN_MASK
}

/// Build a LoongArch64 page-table token from a root physical page number.
pub const fn make_token(root_ppn: usize) -> usize {
    root_ppn & PTE_PPN_MASK
}

/// Break a virtual page number into LoongArch64 page-table indexes.
pub fn vpn_indexes(mut vpn: usize) -> [usize; PAGE_TABLE_LEVELS] {
    let mut idx = [0usize; PAGE_TABLE_LEVELS];
    for i in (0..PAGE_TABLE_LEVELS).rev() {
        idx[i] = vpn & VPN_INDEX_MASK;
        vpn >>= 9;
    }
    idx
}

const fn encode_generic_flags(flags: u8) -> usize {
    let mut bits = 0usize;
    if flags & (1 << 0) != 0 {
        bits |= PTE_FLAG_VALID;
    }
    if flags & (1 << 2) != 0 {
        bits |= PTE_FLAG_DIRTY;
    }
    if flags & (1 << 4) != 0 {
        bits |= PTE_PLV_USER;
    } else {
        bits |= PTE_PLV_KERNEL;
    }
    if flags & (1 << 5) != 0 {
        bits |= PTE_FLAG_GLOBAL;
    }
    bits |= PTE_MAT_COHERENT_CACHED;
    if flags & (1 << 1) == 0 {
        bits |= PTE_FLAG_NO_READ;
    }
    if flags & (1 << 3) == 0 {
        bits |= PTE_FLAG_NO_EXECUTE;
    }
    bits
}

/// Flush all address translations from the local TLB.
pub fn flush_tlb_all() {
    unsafe {
        // SAFETY: `invtlb 0x0, $r0, $r0` invalidates local TLB entries. The
        // early LoongArch64 path runs in kernel privilege and does not depend
        // on live translated mappings because paging is not enabled yet.
        asm!("invtlb 0x0, $r0, $r0", options(nomem, nostack));
    }
}

/// Record an address-space switch request.
///
/// The early LoongArch64 backend does not yet program `CSR.PGDL`/`CSR.PGDH`,
/// page-walk CSRs, or enable translated addressing, so this function is only a
/// checked boundary for the future `mm::init` integration.
pub fn activate_token(token: usize) {
    let _root_ppn = token_ppn(token);
    flush_tlb_all();
}

/// Report the current paging state through the early console.
pub fn report_status() {
    let status = status();
    let sample_va = platform::KERNEL_BASE >> PAGE_SIZE_BITS;
    let sample_indexes = vpn_indexes(sample_va);
    let sample_token = make_token(platform::KERNEL_BASE >> PAGE_SIZE_BITS);
    let sample_pte = pte_bits(platform::KERNEL_BASE >> PAGE_SIZE_BITS, 0b0000_1111);
    let sample_user_pte = pte_bits(0, 0b0001_0111);
    let sample_mmio_pte = raw_pte_bits(
        platform::UART_BASE >> PAGE_SIZE_BITS,
        PTE_FLAG_VALID
            | PTE_FLAG_DIRTY
            | PTE_FLAG_GLOBAL
            | PTE_PLV_KERNEL
            | PTE_MAT_WEAK_ORDERED_UNCACHED
            | PTE_FLAG_NO_EXECUTE,
    );
    let sample_strong_pte = raw_pte_bits(
        0,
        PTE_FLAG_VALID
            | PTE_PLV_KERNEL
            | PTE_MAT_STRONG_ORDERED_UNCACHED
            | PTE_FLAG_NO_READ
            | PTE_FLAG_RESTRICTED_PLV,
    );
    let sample_masks = (
        mask_phys_addr(usize::MAX),
        mask_phys_page_num(usize::MAX),
        mask_virt_addr(usize::MAX),
        mask_virt_page_num(usize::MAX),
        sign_extend_virt_addr(1usize << (VA_WIDTH - 1)),
    );
    let field_masks = PTE_PLV_MASK | PTE_MAT_MASK;
    let sample_flags = (
        pte_flags(sample_pte),
        pte_flags(sample_user_pte),
        pte_flags(sample_mmio_pte),
        pte_flags(sample_strong_pte),
    );
    let flush_addr = flush_tlb_all as *const () as usize;
    let activate_addr = activate_token as *const () as usize;
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging status={status:?} page_size={} page_bits={} levels={} pte_count={} pa_width={} va_width={}\n",
        PAGE_SIZE, PAGE_SIZE_BITS, PAGE_TABLE_LEVELS, PTE_COUNT, PA_WIDTH, VA_WIDTH
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging sample vpn_width={} vpn_indexes={sample_indexes:?} token={sample_token:#x} token_ppn={:#x}\n",
        VPN_WIDTH,
        token_ppn(sample_token)
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging pte kernel={sample_pte:#x} user={sample_user_pte:#x} mmio={sample_mmio_pte:#x} strong={sample_strong_pte:#x} flags={sample_flags:?} ppn={:#x} masks={sample_masks:?} field_masks={field_masks:#x}\n",
        pte_ppn(sample_pte)
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging hooks flush={flush_addr:#x} activate={activate_addr:#x}\n"
    ));
}

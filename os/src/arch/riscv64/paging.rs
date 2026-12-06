//! RISC-V 64 SV39 paging constants and helpers.

use core::arch::asm;

use riscv::register::satp;

/// Page size in bytes used by SV39.
pub const PAGE_SIZE: usize = 0x1000;
/// Page offset width used by SV39.
pub const PAGE_SIZE_BITS: usize = 0xc;
/// Physical address width used by this SV39 kernel.
pub const PA_WIDTH: usize = 56;
/// Virtual address width used by SV39.
pub const VA_WIDTH: usize = 39;
/// Physical page number width used by this SV39 kernel.
pub const PPN_WIDTH: usize = PA_WIDTH - PAGE_SIZE_BITS;
/// Virtual page number width used by SV39.
pub const VPN_WIDTH: usize = VA_WIDTH - PAGE_SIZE_BITS;
/// Number of page-table levels in SV39.
pub const PAGE_TABLE_LEVELS: usize = 3;
/// Number of entries in one SV39 page-table page.
pub const PTE_COUNT: usize = 512;
/// Mask selecting one SV39 VPN index.
pub const VPN_INDEX_MASK: usize = PTE_COUNT - 1;
/// Bit shift of the physical page number inside an SV39 PTE.
pub const PTE_PPN_SHIFT: usize = 10;
/// Mask for the physical page number field inside an SV39 PTE.
pub const PTE_PPN_MASK: usize = (1usize << PPN_WIDTH) - 1;
/// SV39 mode value for `satp`.
pub const SATP_MODE: usize = 8;
/// Base virtual address of the higher-half kernel direct linear mapping.
///
/// Maps physical addresses `PA` to `KERNEL_VIRT_OFFSET + PA` in SV39 high half
/// (`L2[256..512]`, `0xffff_ffc0_0000_0000..0xffff_ffff_ffff_ffff`).
pub const KERNEL_VIRT_OFFSET: usize = 0xffff_ffc0_0000_0000;
/// Top-level (L2) index where the shared kernel higher-half begins.
pub const KERNEL_HIGH_HALF_L2_START: usize = 256;
/// Top-level (L2) index reserved for dynamic kernel stacks in `KERNEL_SPACE`.
pub const KERNEL_STACK_L2_INDEX: usize = 511;
/// Upper ceiling virtual address for kernel stacks inside `L2[511]`.
pub const TRAMPOLINE: usize = usize::MAX - PAGE_SIZE + 1;
/// Base virtual address of per-thread trap-context backing frames in the top of
/// the low half (`L2[255]`, `U = 0` kernel-only so user space cannot access it
/// and it never collides with shared kernel `L2[256..512]`).
pub const TRAP_CONTEXT_BASE: usize = (1usize << (VA_WIDTH - 1)) - 2 * PAGE_SIZE;

const USER_VA_LIMIT: usize = TRAP_CONTEXT_BASE - 64 * PAGE_SIZE;

/// Optional `[start, end)` low virtual-address window reserved for shared
/// kernel-only page-table subtrees in user address spaces.
///
/// RISC-V SV39 maps the kernel in the high half (`L2[256..512]`), so no low
/// mid-address window is reserved.
pub const fn reserved_user_va_range() -> Option<(usize, usize)> {
    None
}

/// Return whether `[start, end)` overlaps the reserved upper user guard or
/// higher-half kernel virtual address space.
pub const fn overlaps_reserved_kernel_va(start: usize, end: usize) -> bool {
    start >= USER_VA_LIMIT || end > USER_VA_LIMIT
}

/// Mask a physical address to the supported width.
pub const fn mask_phys_addr(addr: usize) -> usize {
    addr & ((1usize << PA_WIDTH) - 1)
}

/// Mask a physical page number to the supported width.
pub const fn mask_phys_page_num(ppn: usize) -> usize {
    ppn & ((1usize << PPN_WIDTH) - 1)
}

/// Convert a physical address to its higher-half kernel linear virtual address.
pub const fn phys_to_kernel_addr(addr: usize) -> usize {
    mask_phys_addr(addr) | KERNEL_VIRT_OFFSET
}

/// Convert a higher-half kernel linear virtual address back to its physical address.
pub const fn kernel_to_phys_addr(addr: usize) -> usize {
    addr.wrapping_sub(KERNEL_VIRT_OFFSET)
}

/// Mask a virtual address to the SV39 canonical low bits.
pub const fn mask_virt_addr(addr: usize) -> usize {
    addr & ((1usize << VA_WIDTH) - 1)
}

/// Mask a virtual page number to the SV39 canonical low bits.
pub const fn mask_virt_page_num(vpn: usize) -> usize {
    vpn & ((1usize << VPN_WIDTH) - 1)
}

/// Sign-extend a masked SV39 virtual address to `usize`.
pub const fn sign_extend_virt_addr(addr: usize) -> usize {
    if addr >= (1usize << (VA_WIDTH - 1)) {
        addr | (!((1usize << VA_WIDTH) - 1))
    } else {
        addr
    }
}

/// Extract the physical page number field from an SV39 PTE.
pub const fn pte_ppn(bits: usize) -> usize {
    (bits >> PTE_PPN_SHIFT) & PTE_PPN_MASK
}

/// Build raw SV39 PTE bits from a physical page number and flag bits
/// (including `RSW[0]` at bit 8 for software Copy-on-Write).
pub const fn pte_bits(ppn: usize, flags: usize) -> usize {
    (ppn << PTE_PPN_SHIFT) | (flags & 0x1ff)
}

/// Extract generic page-table flags (`V..D` and `RSW[0]` COW bit) from raw SV39 PTE bits.
pub const fn pte_flags(bits: usize) -> u16 {
    (bits & 0x1ff) as u16
}

/// Extract the root physical page number from an SV39 `satp` token.
pub const fn token_ppn(token: usize) -> usize {
    token & PTE_PPN_MASK
}

/// Build an SV39 `satp` token from a root physical page number.
pub const fn make_token(root_ppn: usize) -> usize {
    (SATP_MODE << 60) | root_ppn
}

/// Break a virtual page number into SV39 page-table indexes.
pub fn vpn_indexes(mut vpn: usize) -> [usize; PAGE_TABLE_LEVELS] {
    let mut idx = [0usize; PAGE_TABLE_LEVELS];
    for i in (0..PAGE_TABLE_LEVELS).rev() {
        idx[i] = vpn & VPN_INDEX_MASK;
        vpn >>= 9;
    }
    idx
}

/// Flush all address translations from the local TLB.
pub fn flush_tlb_all() {
    // SAFETY: `sfence.vma` is the architectural RISC-V instruction used after
    // modifying page tables or switching address spaces. It does not access
    // Rust-managed memory directly.
    unsafe {
        asm!("sfence.vma");
    }
}

/// Activate an SV39 address space token.
pub fn activate_token(token: usize) {
    // The caller provides an SV39 `satp` token built from a live root
    // page-table page. Switching `satp` is required to activate the address
    // space before flushing stale translations.
    satp::write(token);
    flush_tlb_all();
}

/// Activate the kernel address space during early boot.
pub fn init_kernel_space(token: usize) {
    activate_token(token);
}

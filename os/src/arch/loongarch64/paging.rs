//! LoongArch64 4-level paging, PTE encoding, and TLB management.

use core::arch::asm;
use core::sync::atomic::{compiler_fence, Ordering};

/// Page size used by the LoongArch64 paging backend.
pub const PAGE_SIZE: usize = 4096;

/// Page size shift used by the LoongArch64 paging backend.
pub const PAGE_SIZE_BITS: usize = 12;

/// Physical address width used by the QEMU `virt` memory layout.
pub const PA_WIDTH: usize = 48;

/// Virtual address width used by the 4-level LA64 page tables.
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

/// Reserved user virtual address for the LoongArch64 trap-return page.
///
/// QEMU `virt` reports 47 usable virtual-address bits, so keep this below that
/// architectural limit instead of using an all-ones RISC-V-style high address.
pub const TRAMPOLINE: usize = (1usize << 47) - PAGE_SIZE;

/// Reserved user virtual address for per-task LoongArch64 trap contexts.
pub const TRAP_CONTEXT_BASE: usize = TRAMPOLINE - PAGE_SIZE;

/// Reserved user-executable virtual address for the LoongArch64 `rt_sigreturn` stub.
pub const SIGRETURN_TRAMPOLINE: usize = TRAP_CONTEXT_BASE - 64 * PAGE_SIZE;

/// Virtual start of the 1 GiB L1 slot (`L0 = 0, L1 = 2`) that contains the
/// kernel's identical RAM mapping `[0x9000_0000, 0xc000_0000)` and is shared as
/// a kernel-only (`PLV = 0`) page-table subtree into every user address space.
pub const KERNEL_SHARED_L1_START: usize = 0x8000_0000;

/// Exclusive virtual end of the shared kernel-only L1 slot.
pub const KERNEL_SHARED_L1_END: usize = 0xc000_0000;

/// Top-level (L0) page-table index for the shared kernel-only L1 subtree.
pub const KERNEL_SHARED_L0_INDEX: usize = 0;

/// Second-level (L1) page-table index for the shared kernel-only L1 subtree.
pub const KERNEL_SHARED_L1_INDEX: usize = 2;

/// Optional `[start, end)` low virtual-address window reserved for shared
/// kernel-only page-table subtrees in user address spaces.
pub const fn reserved_user_va_range() -> Option<(usize, usize)> {
    Some((KERNEL_SHARED_L1_START, KERNEL_SHARED_L1_END))
}

/// Return whether `[start, end)` overlaps the reserved shared kernel VA window.
pub const fn overlaps_reserved_kernel_va(start: usize, end: usize) -> bool {
    start < KERNEL_SHARED_L1_END && end > KERNEL_SHARED_L1_START
}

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

/// Kernel privilege level encoded in a LoongArch64 PTE.
pub const PTE_PLV_KERNEL: usize = 0 << PTE_PLV_SHIFT;

/// User privilege level encoded in a LoongArch64 PTE.
pub const PTE_PLV_USER: usize = 3 << PTE_PLV_SHIFT;

/// Coherent cached memory attribute used for normal RAM.
pub const PTE_MAT_COHERENT_CACHED: usize = 1 << PTE_MAT_SHIFT;

const CSR_CRMD: usize = 0x0;
const CSR_PGDL: usize = 0x19;
const CSR_PGDH: usize = 0x1a;
const CSR_PWCTL0: usize = 0x1c;
const CSR_PWCTL1: usize = 0x1d;
const CSR_STLBPGSIZE: usize = 0x1e;
const CSR_RVACFG: usize = 0x1f;
const CSR_DMWIN0: usize = 0x180;
const CSR_DMWIN1: usize = 0x181;

const CRMD_DA: usize = 1 << 3;
const CRMD_PG: usize = 1 << 4;
const DMW_PABITS: usize = 48;
const DMW_PLV0: usize = 1 << 0;
const DMW_MAT_COHERENT_CACHED: usize = 1 << 4;
const DMW0_BASE: usize = 0x8000usize << DMW_PABITS;
const DMW1_BASE: usize = 0x9000usize << DMW_PABITS;

const PWCTL0_PTBASE_SHIFT: usize = 0;
const PWCTL0_PTWIDTH_SHIFT: usize = 5;
const PWCTL0_DIR0BASE_SHIFT: usize = 10;
const PWCTL0_DIR0WIDTH_SHIFT: usize = 15;
const PWCTL0_DIR1BASE_SHIFT: usize = 20;
const PWCTL0_DIR1WIDTH_SHIFT: usize = 25;
const PWCTL0_PTEW_SHIFT: usize = 30;
const PWCTL1_DIR2BASE_SHIFT: usize = 0;
const PWCTL1_DIR2WIDTH_SHIFT: usize = 6;
const PWCTL1_DIR3BASE_SHIFT: usize = 12;
const PWCTL1_DIR3WIDTH_SHIFT: usize = 18;
const PWCTL1_PTW_SHIFT: usize = 24;
const PAGE_WALK_WIDTH: usize = 9;
const PAGE_WALK_PTEW_64BIT: usize = 1;
const PAGE_WALK_PTW_64BIT: usize = 1;

#[no_mangle]
static mut LOONGARCH_TLB_REFILL_COUNT: usize = 0;

#[no_mangle]
static mut LOONGARCH_TLB_REFILL_BADV: usize = 0;

struct PageWalkConfig {
    pwctl0: usize,
    pwctl1: usize,
    stlbpgsize: usize,
    rvacfg: usize,
}

const fn planned_page_walk_config() -> PageWalkConfig {
    PageWalkConfig {
        pwctl0: (PAGE_SIZE_BITS << PWCTL0_PTBASE_SHIFT)
            | (PAGE_WALK_WIDTH << PWCTL0_PTWIDTH_SHIFT)
            | ((PAGE_SIZE_BITS + PAGE_WALK_WIDTH) << PWCTL0_DIR0BASE_SHIFT)
            | (PAGE_WALK_WIDTH << PWCTL0_DIR0WIDTH_SHIFT)
            | ((PAGE_SIZE_BITS + PAGE_WALK_WIDTH * 2) << PWCTL0_DIR1BASE_SHIFT)
            | (PAGE_WALK_WIDTH << PWCTL0_DIR1WIDTH_SHIFT)
            | (PAGE_WALK_PTEW_64BIT << PWCTL0_PTEW_SHIFT),
        pwctl1: ((PAGE_SIZE_BITS + PAGE_WALK_WIDTH * 3) << PWCTL1_DIR2BASE_SHIFT)
            | (PAGE_WALK_WIDTH << PWCTL1_DIR2WIDTH_SHIFT)
            | (0 << PWCTL1_DIR3BASE_SHIFT)
            | (0 << PWCTL1_DIR3WIDTH_SHIFT)
            | (PAGE_WALK_PTW_64BIT << PWCTL1_PTW_SHIFT),
        stlbpgsize: PAGE_SIZE_BITS,
        rvacfg: 0,
    }
}

/// Mask a physical address to the supported width.
pub const fn mask_phys_addr(addr: usize) -> usize {
    addr & ((1usize << PA_WIDTH) - 1)
}

/// Mask a physical page number to the supported width.
pub const fn mask_phys_page_num(ppn: usize) -> usize {
    ppn & PTE_PPN_MASK
}

/// Convert a physical address to a kernel-accessible address.
pub fn phys_to_kernel_addr(addr: usize) -> usize {
    let pa = mask_phys_addr(addr);
    if (read_csr::<CSR_CRMD>() & CRMD_PG) != 0 {
        DMW1_BASE | pa
    } else {
        pa
    }
}

/// Convert a kernel linear/direct-mapped address back to its physical address.
pub const fn kernel_to_phys_addr(addr: usize) -> usize {
    mask_phys_addr(addr)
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

/// Build raw LoongArch64 PTE bits from a physical page number and generic flags.
pub const fn pte_bits(ppn: usize, flags: usize) -> usize {
    ((ppn & PTE_PPN_MASK) << PTE_PPN_SHIFT) | encode_generic_flags(flags as u8)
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
        // SAFETY: `invtlb 0x0, $r0, $r0` invalidates all local TLB entries at
        // PLV0 without touching Rust memory.
        asm!("invtlb 0x0, $r0, $r0", options(nomem, nostack));
    }
}

/// Install a LoongArch64 address-space root token and flush local TLB entries.
pub fn activate_token(token: usize) {
    install_token_root(token, planned_page_walk_config());
    flush_tlb_all();
}

/// Prepare the kernel address space during early boot.
///
/// LoongArch64 remains in `DA=1` direct addressing until the first user
/// `trap_return` enables `CRMD.PG`.
pub fn init_kernel_space(_token: usize) {}

/// Install a LoongArch64 address-space root token and enable translated access.
pub fn activate_token_and_enable_paging(token: usize) {
    install_token_root(token, planned_page_walk_config());
    flush_tlb_all();
    let target_crmd = (read_csr::<CSR_CRMD>() | CRMD_PG) & !CRMD_DA;
    compiler_fence(Ordering::SeqCst);
    write_csr::<CSR_CRMD>(target_crmd);
    compiler_fence(Ordering::SeqCst);
}

fn install_token_root(token: usize, plan: PageWalkConfig) {
    let root_addr = token_ppn(token) << PAGE_SIZE_BITS;
    compiler_fence(Ordering::Release);
    write_csr::<CSR_PWCTL0>(plan.pwctl0);
    write_csr::<CSR_PWCTL1>(plan.pwctl1);
    write_csr::<CSR_STLBPGSIZE>(plan.stlbpgsize);
    write_csr::<CSR_RVACFG>(plan.rvacfg);
    write_csr::<CSR_DMWIN0>(DMW0_BASE | DMW_PLV0);
    write_csr::<CSR_DMWIN1>(DMW1_BASE | DMW_MAT_COHERENT_CACHED | DMW_PLV0);
    write_csr::<CSR_PGDL>(root_addr);
    write_csr::<CSR_PGDH>(root_addr);
    compiler_fence(Ordering::Acquire);
}

fn read_csr<const CSR: usize>() -> usize {
    let value: usize;
    unsafe {
        // SAFETY: The caller supplies a LoongArch64 CSR readable at PLV0.
        asm!("csrrd {value}, {csr}", value = out(reg) value, csr = const CSR, options(nomem, nostack));
    }
    value
}

fn write_csr<const CSR: usize>(value: usize) {
    unsafe {
        // SAFETY: The caller supplies a LoongArch64 CSR writable at PLV0.
        asm!("csrwr {value}, {csr}", value = inout(reg) value => _, csr = const CSR, options(nomem, nostack));
    }
}

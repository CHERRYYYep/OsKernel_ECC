//! LoongArch64 paging preparation hooks.
//!
//! Paging is intentionally disabled in the current LoongArch64 bring-up path.
//! This module records the LA64 4 KiB page-table assumptions and exposes the
//! same small shape used by the RISC-V paging backend without switching the
//! running address space yet.

use super::platform;
use core::arch::asm;
use core::ptr::{addr_of_mut, write_bytes};
use core::sync::atomic::{compiler_fence, Ordering};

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

/// Reserved user virtual address for the LoongArch64 trap-return page.
///
/// QEMU `virt` currently reports 47 usable virtual-address bits. Keep this
/// below that architectural limit instead of using an all-ones RISC-V-style
/// high address, which faults before the user trap context can be restored.
pub const TRAMPOLINE: usize = (1usize << 47) - PAGE_SIZE;

/// Reserved user virtual address for per-task LoongArch64 trap contexts.
pub const TRAP_CONTEXT_BASE: usize = TRAMPOLINE - PAGE_SIZE;

/// Reserved user-executable virtual address for the LoongArch64 `rt_sigreturn` stub.
pub const SIGRETURN_TRAMPOLINE: usize = TRAP_CONTEXT_BASE - 64 * PAGE_SIZE;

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

/// CSR number for the current mode register.
pub const CSR_CRMD: usize = 0x0;

/// CSR number for the low-half page directory root.
pub const CSR_PGDL: usize = 0x19;

/// CSR number for the high-half page directory root.
pub const CSR_PGDH: usize = 0x1a;

/// CSR number for page-walk control word 0.
pub const CSR_PWCTL0: usize = 0x1c;

/// CSR number for page-walk control word 1.
pub const CSR_PWCTL1: usize = 0x1d;

/// CSR number for STLB page size.
pub const CSR_STLBPGSIZE: usize = 0x1e;

/// CSR number for reduced virtual address configuration.
pub const CSR_RVACFG: usize = 0x1f;

/// CSR number for direct mapped window 0.
pub const CSR_DMWIN0: usize = 0x180;

/// CSR number for direct mapped window 1.
pub const CSR_DMWIN1: usize = 0x181;

const CSR_EENTRY: usize = 0xc;
const CSR_ASID: usize = 0x18;
const CSR_TLBRENTRY: usize = 0x88;
const CSR_TLBRBADV: usize = 0x89;
const CSR_TLBRERA: usize = 0x8a;
const CSR_TLBREHI: usize = 0x8e;
const CSR_TLBRPRMD: usize = 0x8f;
const CSR_TLBIDX: usize = 0x10;
const CSR_TLBEHI: usize = 0x11;
const CSR_TLBELO0: usize = 0x12;
const CSR_TLBELO1: usize = 0x13;
const CRMD_PG: usize = 1 << 4;
const CRMD_DA: usize = 1 << 3;
const DMW_PABITS: usize = 48;
const DMW_PLV0: usize = 1 << 0;
const DMW_MAT_COHERENT_CACHED: usize = 1 << 4;
const DMW0_BASE: usize = 0x8000usize << DMW_PABITS;
const DMW1_BASE: usize = 0x9000usize << DMW_PABITS;
const TLBIDX_INDEX_MASK: usize = 0xfff;
const TLBIDX_PS_SHIFT: usize = 24;
const TLBIDX_PS_MASK: usize = 0x3f << TLBIDX_PS_SHIFT;
const TLBIDX_EHINV: usize = 1 << 31;
const TLB_PAIR_SIZE: usize = PAGE_SIZE * 2;
const TLB_ENTRYHI_VPPN_MASK: usize = !((TLB_PAIR_SIZE) - 1);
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
const EARLY_TABLE_COUNT: usize = 7;
const EARLY_TABLE_ROOT: usize = 0;
const EARLY_SHARED_L1: usize = 1;
const EARLY_KERNEL_L2: usize = 2;
const EARLY_KERNEL_L3: usize = 3;
const EARLY_KERNEL_L3_NEXT: usize = 4;
const EARLY_UART_L2: usize = 5;
const EARLY_UART_L3: usize = 6;
const GENERIC_FLAG_V: usize = 1 << 0;
const GENERIC_FLAG_R: usize = 1 << 1;
const GENERIC_FLAG_W: usize = 1 << 2;
const GENERIC_FLAG_X: usize = 1 << 3;
const LINUX_PAGE_PRESENT: usize = 1 << 7;
const LINUX_PAGE_WRITE: usize = 1 << 8;
const LINUX_PAGE_MODIFIED: usize = 1 << 9;
const LINUX_PAGE_PROTNONE: usize = 1 << 10;
const LINUX_PAGE_SPECIAL: usize = 1 << 11;
const LINUX_PAGE_PRESENT_INVALID: usize = 1usize << 60;
const LINUX_PAGE_KERNEL_FLAGS: usize = PTE_FLAG_VALID
    | PTE_FLAG_DIRTY
    | PTE_FLAG_GLOBAL
    | PTE_PLV_KERNEL
    | PTE_MAT_COHERENT_CACHED
    | LINUX_PAGE_PRESENT
    | LINUX_PAGE_WRITE;
const LINUX_PAGE_KERNEL_WUC_FLAGS: usize = PTE_FLAG_VALID
    | PTE_FLAG_DIRTY
    | PTE_FLAG_GLOBAL
    | PTE_PLV_KERNEL
    | PTE_MAT_WEAK_ORDERED_UNCACHED
    | LINUX_PAGE_PRESENT
    | LINUX_PAGE_WRITE;
const CPUCFG1_PAGING: usize = 1 << 2;
const CPUCFG1_PABITS_SHIFT: usize = 4;
const CPUCFG1_VABITS_SHIFT: usize = 12;
const CPUCFG_ADDR_BITS_MASK: usize = 0xff;
const CPUCFG2_LSPW: usize = 1 << 21;
const CPUCFG2_PTW: usize = 1 << 24;
const CPUCFG3_SPW_LVL_SHIFT: usize = 8;
const CPUCFG3_SPW_LVL_MASK: usize = 0b111;
const CPUCFG3_RVA: usize = 1 << 12;
const CPUCFG3_RVAMAX_SHIFT: usize = 13;
const CPUCFG3_RVAMAX_MASK: usize = 0xf;

#[repr(align(4096))]
struct EarlyPageTablePage {
    entries: [usize; PTE_COUNT],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct EarlyPageWalkInstall {
    pgdl: usize,
    pgdh: usize,
    pwctl0: usize,
    pwctl1: usize,
    stlbpgsize: usize,
    rvacfg: usize,
    dmwin0: usize,
    dmwin1: usize,
    installed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct EarlyWalkReadiness {
    kernel_entry: Option<usize>,
    trap_entry: Option<usize>,
    boot_stack_entry: Option<usize>,
    early_table_entry: Option<usize>,
    uart_entry: Option<usize>,
    kernel_current_dmw: bool,
    uart_current_dmw: bool,
    kernel_dmw_alias: usize,
    uart_dmw_alias: usize,
    root_table_entry: usize,
    l1_table_entry: usize,
    l2_table_entry: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PageWalkLayoutReport {
    ptbase: usize,
    ptwidth: usize,
    dir_bases: [usize; PAGE_TABLE_LEVELS - 1],
    dir_widths: [usize; PAGE_TABLE_LEVELS - 1],
    pte_width_64: bool,
    page_table_width_64: bool,
    covers_vpn: bool,
    matches_software_walk: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TranslationEnableReadiness {
    current_crmd: usize,
    target_crmd: usize,
    eentry: usize,
    root_addr: usize,
    root_match: bool,
    csr_match: bool,
    dmw_match: bool,
    eentry_match: bool,
    eentry_walk: bool,
    report_walk: bool,
    enable_check_walk: bool,
    prerequisites_met: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LinuxCompatPteReport {
    kernel_flags: usize,
    kernel_linux_flags: usize,
    kernel_missing_flags: usize,
    kernel_extra_flags: usize,
    uart_flags: usize,
    uart_linux_wuc_flags: usize,
    uart_missing_flags: usize,
    uart_extra_flags: usize,
    table_flags: usize,
    table_linux_software_flags: usize,
    software_bit_mask: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct HardwareWalkCapabilityReport {
    cpucfg0: usize,
    cpucfg1: usize,
    cpucfg2: usize,
    cpucfg3: usize,
    paging: bool,
    ptw: bool,
    lspw: bool,
    rva: bool,
    pa_bits: usize,
    va_bits: usize,
    spw_levels: usize,
    rvamax: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TlbRefillVectorReport {
    eentry: usize,
    tlbrentry: usize,
    tlbr_alias_match: bool,
    tlbr_walk: bool,
    tlbrbadv: usize,
    tlbrera: usize,
    tlbrehi: usize,
    tlbrprmd: usize,
    asid: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct EarlyTlbFillProbeReport {
    entryhi: usize,
    entrylo0: usize,
    entrylo1: usize,
    searched_index: usize,
    search_hit: bool,
    read_index: usize,
    read_pagesize: usize,
    read_entryhi: usize,
    read_entrylo0: usize,
    read_entrylo1: usize,
    low_matches: bool,
    high_matches: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ActivateTokenProbeReport {
    token: usize,
    root_addr: usize,
    pgdl: usize,
    pgdh: usize,
    pwctl0: usize,
    pwctl1: usize,
    stlbpgsize: usize,
    rvacfg: usize,
    dmwin0: usize,
    dmwin1: usize,
    root_match: bool,
    csr_match: bool,
    dmw_match: bool,
    paging_enabled: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TranslationProbeReport {
    attempted: bool,
    before_crmd: usize,
    enabled_crmd: usize,
    restored_crmd: usize,
    pairs_filled: usize,
    refill_before: usize,
    refill_after: usize,
    refill_last_badv: usize,
    refill_lsr: usize,
    kernel_complete: bool,
    tlb_ready: bool,
}

#[no_mangle]
static mut LOONGARCH_TLB_REFILL_COUNT: usize = 0;

#[no_mangle]
static mut LOONGARCH_TLB_REFILL_BADV: usize = 0;

#[no_mangle]
static mut EARLY_PAGE_TABLES: [EarlyPageTablePage; EARLY_TABLE_COUNT] = [const {
    EarlyPageTablePage {
        entries: [0; PTE_COUNT],
    }
}; EARLY_TABLE_COUNT];

/// Current LoongArch64 paging state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PagingStatus {
    /// Paging is not enabled and no TLB/page-table switch is performed.
    Disabled,
    /// Paging is enabled in `CSR.CRMD`.
    Enabled,
}

/// Snapshot of the LoongArch64 paging-related CSRs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PagingRegisters {
    /// Current mode register.
    pub crmd: usize,
    /// Low-half page directory root.
    pub pgdl: usize,
    /// High-half page directory root.
    pub pgdh: usize,
    /// Page-walk control word 0.
    pub pwctl0: usize,
    /// Page-walk control word 1.
    pub pwctl1: usize,
    /// STLB page size register.
    pub stlbpgsize: usize,
    /// Reduced virtual address configuration register.
    pub rvacfg: usize,
    /// Direct mapped window 0.
    pub dmwin0: usize,
    /// Direct mapped window 1.
    pub dmwin1: usize,
}

/// Planned 4-level LoongArch64 page-walk control values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PageWalkConfig {
    /// Value for `CSR.PWCTL0`.
    pub pwctl0: usize,
    /// Value for `CSR.PWCTL1`.
    pub pwctl1: usize,
    /// Value for `CSR.STLBPGSIZE`.
    pub stlbpgsize: usize,
    /// Value for `CSR.RVACFG`.
    pub rvacfg: usize,
}

/// Snapshot of the early LoongArch64 root table built for paging bring-up.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EarlyRootTableReport {
    /// Physical page number of the early root table.
    pub root_ppn: usize,
    /// Future token derived from the early root table.
    pub token: usize,
    /// Kernel sample virtual page indexes.
    pub kernel_indexes: [usize; PAGE_TABLE_LEVELS],
    /// First kernel range leaf PTE bits.
    pub kernel_first_leaf: usize,
    /// Last kernel range leaf PTE bits.
    pub kernel_last_leaf: usize,
    /// First covered kernel virtual address.
    pub kernel_start: usize,
    /// End of the covered kernel virtual address range.
    pub kernel_end: usize,
    /// Number of mapped kernel pages.
    pub kernel_pages: usize,
    /// Whether the current fixed early tables covered the whole kernel range.
    pub kernel_complete: bool,
    /// UART sample virtual page indexes.
    pub uart_indexes: [usize; PAGE_TABLE_LEVELS],
    /// UART sample leaf PTE bits.
    pub uart_leaf: usize,
}

/// Return the current LoongArch64 paging state.
pub fn status() -> PagingStatus {
    let crmd = read_csr::<CSR_CRMD>();
    if crmd & CRMD_PG == 0 {
        PagingStatus::Disabled
    } else {
        PagingStatus::Enabled
    }
}

/// Read the LoongArch64 paging-related CSRs used by the planned backend.
pub fn read_registers() -> PagingRegisters {
    PagingRegisters {
        crmd: read_csr::<CSR_CRMD>(),
        pgdl: read_csr::<CSR_PGDL>(),
        pgdh: read_csr::<CSR_PGDH>(),
        pwctl0: read_csr::<CSR_PWCTL0>(),
        pwctl1: read_csr::<CSR_PWCTL1>(),
        stlbpgsize: read_csr::<CSR_STLBPGSIZE>(),
        rvacfg: read_csr::<CSR_RVACFG>(),
        dmwin0: read_csr::<CSR_DMWIN0>(),
        dmwin1: read_csr::<CSR_DMWIN1>(),
    }
}

/// Return the planned 4-level page-walk control values for 4 KiB pages.
pub const fn planned_page_walk_config() -> PageWalkConfig {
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

/// Build a minimal early root table for the current kernel and UART pages.
///
/// The table is a construction and inspection target only. The current
/// LoongArch64 path installs the table and page-walk CSRs for validation, but
/// does not enable translated addressing.
pub fn build_early_root_table() -> EarlyRootTableReport {
    let root_ppn = early_table_ppn(EARLY_TABLE_ROOT);
    let kernel_start = kernel_start();
    let kernel_end = kernel_end();
    let kernel_start_ppn = kernel_start >> PAGE_SIZE_BITS;
    let kernel_pages = page_count(kernel_start, kernel_end);
    let kernel_indexes = vpn_indexes(kernel_start_ppn);
    let kernel_last_ppn = kernel_start_ppn.saturating_add(kernel_pages.saturating_sub(1));
    let kernel_last_indexes = vpn_indexes(kernel_last_ppn);
    let kernel_flags = GENERIC_FLAG_V | GENERIC_FLAG_R | GENERIC_FLAG_W | GENERIC_FLAG_X;
    let uart_indexes = vpn_indexes(platform::UART_BASE >> PAGE_SIZE_BITS);
    let uart_leaf = raw_pte_bits(
        platform::UART_BASE >> PAGE_SIZE_BITS,
        PTE_FLAG_VALID
            | PTE_FLAG_DIRTY
            | PTE_FLAG_GLOBAL
            | PTE_PLV_KERNEL
            | PTE_MAT_WEAK_ORDERED_UNCACHED
            | PTE_FLAG_NO_EXECUTE,
    );
    let first_leaf_pages = (PTE_COUNT - kernel_indexes[3]).min(kernel_pages);
    let remaining_leaf_pages = kernel_pages.saturating_sub(first_leaf_pages);
    let kernel_complete = kernel_pages != 0
        && kernel_indexes[0] == kernel_last_indexes[0]
        && kernel_indexes[1] == kernel_last_indexes[1]
        && kernel_last_indexes[2] <= kernel_indexes[2] + 1
        && remaining_leaf_pages <= PTE_COUNT;
    unsafe {
        // SAFETY: `EARLY_PAGE_TABLES` is private to the single-core early
        // LoongArch64 path. This function runs after `.bss` is cleared and
        // before any paging hardware consumes these tables.
        clear_early_tables();
        link_table(EARLY_TABLE_ROOT, kernel_indexes[0], EARLY_SHARED_L1);
        link_table(EARLY_SHARED_L1, kernel_indexes[1], EARLY_KERNEL_L2);
        link_table(EARLY_KERNEL_L2, kernel_indexes[2], EARLY_KERNEL_L3);
        if kernel_complete {
            map_leaf_range(
                EARLY_KERNEL_L3,
                kernel_indexes[3],
                kernel_start_ppn,
                first_leaf_pages,
                kernel_flags,
            );
            if remaining_leaf_pages != 0 {
                link_table(EARLY_KERNEL_L2, kernel_indexes[2] + 1, EARLY_KERNEL_L3_NEXT);
                map_leaf_range(
                    EARLY_KERNEL_L3_NEXT,
                    0,
                    kernel_start_ppn + first_leaf_pages,
                    remaining_leaf_pages,
                    kernel_flags,
                );
            }
        }
        link_table(EARLY_SHARED_L1, uart_indexes[1], EARLY_UART_L2);
        link_table(EARLY_UART_L2, uart_indexes[2], EARLY_UART_L3);
        write_entry(EARLY_UART_L3, uart_indexes[3], uart_leaf);
        if uart_indexes[3] + 1 < PTE_COUNT {
            write_entry(
                EARLY_UART_L3,
                uart_indexes[3] + 1,
                raw_pte_bits(
                    (platform::UART_BASE >> PAGE_SIZE_BITS) + 1,
                    PTE_FLAG_VALID
                        | PTE_FLAG_DIRTY
                        | PTE_FLAG_GLOBAL
                        | PTE_PLV_KERNEL
                        | PTE_MAT_WEAK_ORDERED_UNCACHED
                        | PTE_FLAG_NO_EXECUTE,
                ),
            );
        }
    }
    let kernel_first_leaf = if kernel_complete {
        pte_bits(kernel_start_ppn, kernel_flags)
    } else {
        0
    };
    let kernel_last_leaf = if kernel_complete {
        pte_bits(kernel_last_ppn, kernel_flags)
    } else {
        0
    };
    EarlyRootTableReport {
        root_ppn,
        token: make_token(root_ppn),
        kernel_indexes,
        kernel_first_leaf,
        kernel_last_leaf,
        kernel_start,
        kernel_end,
        kernel_pages,
        kernel_complete,
        uart_indexes,
        uart_leaf,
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

const fn raw_pte_flags(bits: usize) -> usize {
    bits & !(PTE_PPN_MASK << PTE_PPN_SHIFT)
}

const fn table_pte_bits(ppn: usize) -> usize {
    raw_pte_bits(ppn, PTE_FLAG_VALID)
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

/// Install a LoongArch64 address-space root token.
///
/// This programs the root, page-walk and DMW CSRs used by the software refill
/// path, then flushes stale local TLB entries. It intentionally does not set
/// `CSR.CRMD.PG`; callers still need a fully mapped kernel, refill path and
/// trap-return path before enabling translated execution permanently.
pub fn activate_token(token: usize) {
    install_token_root(token, planned_page_walk_config());
    flush_tlb_all();
}

/// Install a LoongArch64 address-space root token and enable translated access.
pub fn activate_token_and_enable_paging(token: usize) {
    install_token_root(token, planned_page_walk_config());
    flush_tlb_all();
    let target_crmd = (read_csr::<CSR_CRMD>() | CRMD_PG) & !CRMD_DA;
    compiler_fence(Ordering::SeqCst);
    write_csr::<CSR_CRMD>(target_crmd);
    compiler_fence(Ordering::SeqCst);
}

/// Install a user token and restore a kernel token without enabling paging.
pub fn probe_install_restore_token(user_token: usize, kernel_token: usize) -> TokenInstallProbe {
    let before = read_registers();
    let user = install_token_root(user_token, planned_page_walk_config());
    flush_tlb_all();
    let user_registers = read_registers();
    let restored = install_token_root(kernel_token, planned_page_walk_config());
    flush_tlb_all();
    let restored_registers = read_registers();
    let user_root = token_ppn(user_token) << PAGE_SIZE_BITS;
    let kernel_root = token_ppn(kernel_token) << PAGE_SIZE_BITS;
    TokenInstallProbe {
        user_token,
        kernel_token,
        user_root,
        kernel_root,
        before_pgdl: before.pgdl,
        user_pgdl: user_registers.pgdl,
        restored_pgdl: restored_registers.pgdl,
        user_match: user.root_match
            && user.csr_match
            && user.dmw_match
            && user_registers.pgdl == user_root
            && user_registers.pgdh == user_root,
        restored_match: restored.root_match
            && restored.csr_match
            && restored.dmw_match
            && restored_registers.pgdl == kernel_root
            && restored_registers.pgdh == kernel_root,
        pg_enabled: restored_registers.crmd & CRMD_PG != 0,
    }
}

/// Install a user token, briefly enable paging, then restore the kernel token.
///
/// The probe stays in kernel privilege and only performs volatile byte reads
/// from caller-provided addresses that must already be mapped in the user
/// address space. It verifies that the current refill path can walk the user
/// root without entering real user code.
pub fn probe_user_paging_window(
    user_token: usize,
    kernel_token: usize,
    kernel_probe_addr: usize,
    user_probe_addr: usize,
) -> UserPagingProbe {
    let before = read_registers();
    let before_refill = read_refill_count();
    install_token_root(user_token, planned_page_walk_config());
    flush_tlb_all();
    let installed = read_registers();
    let target_crmd = (installed.crmd | CRMD_PG) & !CRMD_DA;
    compiler_fence(Ordering::SeqCst);
    write_csr::<CSR_CRMD>(target_crmd);
    compiler_fence(Ordering::SeqCst);
    let enabled = read_registers();
    let kernel_byte = unsafe { read_probe_byte(kernel_probe_addr) };
    let after_kernel_refill = read_refill_count();
    let user_byte = unsafe { read_probe_byte(user_probe_addr) };
    let after_user_refill = read_refill_count();
    let last_badv = read_refill_badv();
    compiler_fence(Ordering::SeqCst);
    write_csr::<CSR_CRMD>(before.crmd);
    compiler_fence(Ordering::SeqCst);
    install_token_root(kernel_token, planned_page_walk_config());
    flush_tlb_all();
    let restored = read_registers();
    UserPagingProbe {
        user_token,
        kernel_token,
        kernel_probe_addr,
        user_probe_addr,
        before_crmd: before.crmd,
        enabled_crmd: enabled.crmd,
        restored_crmd: restored.crmd,
        user_pgdl: installed.pgdl,
        restored_pgdl: restored.pgdl,
        kernel_byte,
        user_byte,
        refill_before: before_refill,
        refill_after_kernel: after_kernel_refill,
        refill_after_user: after_user_refill,
        refill_last_badv: last_badv,
        user_match: installed.pgdl == (token_ppn(user_token) << PAGE_SIZE_BITS)
            && installed.pgdh == (token_ppn(user_token) << PAGE_SIZE_BITS),
        restored_match: restored.pgdl == (token_ppn(kernel_token) << PAGE_SIZE_BITS)
            && restored.pgdh == (token_ppn(kernel_token) << PAGE_SIZE_BITS)
            && restored.crmd == before.crmd,
        pg_enabled: enabled.crmd & CRMD_PG != 0,
    }
}

/// Result of a controlled LoongArch64 token install/restore probe.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TokenInstallProbe {
    /// User address-space token that was installed first.
    pub user_token: usize,
    /// Kernel address-space token restored after the user token.
    pub kernel_token: usize,
    /// Physical root address derived from `user_token`.
    pub user_root: usize,
    /// Physical root address derived from `kernel_token`.
    pub kernel_root: usize,
    /// `PGDL` value before the probe.
    pub before_pgdl: usize,
    /// `PGDL` value observed after installing the user token.
    pub user_pgdl: usize,
    /// `PGDL` value observed after restoring the kernel token.
    pub restored_pgdl: usize,
    /// Whether the user token install matched all expected CSRs.
    pub user_match: bool,
    /// Whether the kernel token restore matched all expected CSRs.
    pub restored_match: bool,
    /// Whether paging was enabled at the end of the probe.
    pub pg_enabled: bool,
}

/// Result of a controlled LoongArch64 user-root paging window probe.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserPagingProbe {
    /// User address-space token installed for the paging window.
    pub user_token: usize,
    /// Kernel address-space token restored after the paging window.
    pub kernel_token: usize,
    /// Kernel virtual address read while the user token was active.
    pub kernel_probe_addr: usize,
    /// User virtual address read while the user token was active.
    pub user_probe_addr: usize,
    /// `CRMD` before the probe.
    pub before_crmd: usize,
    /// `CRMD` observed after enabling paging.
    pub enabled_crmd: usize,
    /// `CRMD` observed after restoring direct-address mode.
    pub restored_crmd: usize,
    /// `PGDL` observed after installing the user token.
    pub user_pgdl: usize,
    /// `PGDL` observed after restoring the kernel token.
    pub restored_pgdl: usize,
    /// Byte read from `kernel_probe_addr`.
    pub kernel_byte: u8,
    /// Byte read from `user_probe_addr`.
    pub user_byte: u8,
    /// Refill count before enabling paging.
    pub refill_before: usize,
    /// Refill count after reading `kernel_probe_addr`.
    pub refill_after_kernel: usize,
    /// Refill count after reading `user_probe_addr`.
    pub refill_after_user: usize,
    /// Last bad virtual address recorded by the refill path.
    pub refill_last_badv: usize,
    /// Whether the user token was installed into both root CSRs.
    pub user_match: bool,
    /// Whether the kernel token and original `CRMD` were restored.
    pub restored_match: bool,
    /// Whether paging was actually enabled during the window.
    pub pg_enabled: bool,
}

/// Report the current paging state through the early console.
pub fn report_status() {
    let status = status();
    let before = read_registers();
    let plan = planned_page_walk_config();
    let early_root = build_early_root_table();
    let install = install_early_page_walk(&early_root, plan);
    let readiness = inspect_early_walk_readiness();
    let walk_layout = inspect_page_walk_layout(plan);
    let after = read_registers();
    let hardware_walk = inspect_hardware_walk_capability();
    let refill_vector = inspect_tlb_refill_vector();
    let tlb_probe = inspect_early_tlb_fill_probe(&early_root);
    let activate_probe = inspect_activate_token_probe(early_root.token, plan);
    let translation_ready = inspect_translation_enable_readiness(
        &early_root,
        activate_probe,
        &readiness,
        walk_layout,
    );
    let translation_probe =
        inspect_translation_probe(&early_root, &translation_ready, &tlb_probe);
    let linux_compat = inspect_linux_compat_pte_report(&early_root, &readiness);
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
        "[kernel-la] paging status={status:?} crmd={:#x} da={} pg={} page_size={} page_bits={} levels={} pte_count={} pa_width={} va_width={}\n",
        before.crmd,
        (before.crmd & CRMD_DA) != 0,
        (before.crmd & CRMD_PG) != 0,
        PAGE_SIZE,
        PAGE_SIZE_BITS,
        PAGE_TABLE_LEVELS,
        PTE_COUNT,
        PA_WIDTH,
        VA_WIDTH
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging csr-before pgdl={:#x} pgdh={:#x} pwctl0={:#x} pwctl1={:#x} stlbps={:#x} rvacfg={:#x} dmw0={:#x} dmw1={:#x}\n",
        before.pgdl,
        before.pgdh,
        before.pwctl0,
        before.pwctl1,
        before.stlbpgsize,
        before.rvacfg,
        before.dmwin0,
        before.dmwin1
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging planned pwctl0={:#x} pwctl1={:#x} stlbps={:#x} rvacfg={:#x}\n",
        plan.pwctl0, plan.pwctl1, plan.stlbpgsize, plan.rvacfg
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging walk-layout pt=({},{}) dirs={:?}/{:?} pte64={} table64={} covers_vpn={} software_match={}\n",
        walk_layout.ptbase,
        walk_layout.ptwidth,
        walk_layout.dir_bases,
        walk_layout.dir_widths,
        walk_layout.pte_width_64,
        walk_layout.page_table_width_64,
        walk_layout.covers_vpn,
        walk_layout.matches_software_walk
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging hw-walk cpucfg=({:#x},{:#x},{:#x},{:#x}) paging={} ptw={} lspw={} rva={} pa_bits={} va_bits={} spw_levels={} rvamax={}\n",
        hardware_walk.cpucfg0,
        hardware_walk.cpucfg1,
        hardware_walk.cpucfg2,
        hardware_walk.cpucfg3,
        hardware_walk.paging,
        hardware_walk.ptw,
        hardware_walk.lspw,
        hardware_walk.rva,
        hardware_walk.pa_bits,
        hardware_walk.va_bits,
        hardware_walk.spw_levels,
        hardware_walk.rvamax
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging install installed={} pgdl={:#x} pgdh={:#x} pwctl0={:#x} pwctl1={:#x} stlbps={:#x} rvacfg={:#x} dmw0={:#x} dmw1={:#x}\n",
        install.installed,
        install.pgdl,
        install.pgdh,
        install.pwctl0,
        install.pwctl1,
        install.stlbpgsize,
        install.rvacfg,
        install.dmwin0,
        install.dmwin1
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging activate-token token={:#x} root={:#x} pgdl={:#x} pgdh={:#x} root_match={} csr_match={} dmw_match={} pg={}\n",
        activate_probe.token,
        activate_probe.root_addr,
        activate_probe.pgdl,
        activate_probe.pgdh,
        activate_probe.root_match,
        activate_probe.csr_match,
        activate_probe.dmw_match,
        activate_probe.paging_enabled
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging csr-after pgdl={:#x} pgdh={:#x} pwctl0={:#x} pwctl1={:#x} stlbps={:#x} rvacfg={:#x} da={} pg={}\n",
        after.pgdl,
        after.pgdh,
        after.pwctl0,
        after.pwctl1,
        after.stlbpgsize,
        after.rvacfg,
        (after.crmd & CRMD_DA) != 0,
        (after.crmd & CRMD_PG) != 0
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging early root_ppn={:#x} token={:#x} kernel={:#x}..{:#x} pages={} complete={} kernel_idx={:?} first_leaf={:#x} last_leaf={:#x} kernel_flags={:#x} uart_idx={:?} uart_leaf={:#x} uart_flags={:#x}\n",
        early_root.root_ppn,
        early_root.token,
        early_root.kernel_start,
        early_root.kernel_end,
        early_root.kernel_pages,
        early_root.kernel_complete,
        early_root.kernel_indexes,
        early_root.kernel_first_leaf,
        early_root.kernel_last_leaf,
        pte_flags(early_root.kernel_first_leaf),
        early_root.uart_indexes,
        early_root.uart_leaf,
        pte_flags(early_root.uart_leaf)
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging readiness kernel_walk={} trap_walk={} stack_walk={} table_walk={} uart_walk={} kernel_dmw_current={} uart_dmw_current={} kernel_dmw_alias={:#x} uart_dmw_alias={:#x} table_entries=({:#x},{:#x},{:#x}) table_raw_flags=({:#x},{:#x},{:#x})\n",
        readiness.kernel_entry.is_some(),
        readiness.trap_entry.is_some(),
        readiness.boot_stack_entry.is_some(),
        readiness.early_table_entry.is_some(),
        readiness.uart_entry.is_some(),
        readiness.kernel_current_dmw,
        readiness.uart_current_dmw,
        readiness.kernel_dmw_alias,
        readiness.uart_dmw_alias,
        readiness.root_table_entry,
        readiness.l1_table_entry,
        readiness.l2_table_entry,
        raw_pte_flags(readiness.root_table_entry),
        raw_pte_flags(readiness.l1_table_entry),
        raw_pte_flags(readiness.l2_table_entry)
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging translation-ready prerequisites={} current_crmd={:#x} target_crmd={:#x} root={:#x} root_match={} csr_match={} dmw_match={} eentry={:#x} eentry_match={} eentry_walk={} report_walk={} enable_check_walk={}\n",
        translation_ready.prerequisites_met,
        translation_ready.current_crmd,
        translation_ready.target_crmd,
        translation_ready.root_addr,
        translation_ready.root_match,
        translation_ready.csr_match,
        translation_ready.dmw_match,
        translation_ready.eentry,
        translation_ready.eentry_match,
        translation_ready.eentry_walk,
        translation_ready.report_walk,
        translation_ready.enable_check_walk
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging tlbr eentry={:#x} tlbrentry={:#x} alias_match={} tlbr_walk={} badv={:#x} era={:#x} ehi={:#x} prmd={:#x} asid={:#x}\n",
        refill_vector.eentry,
        refill_vector.tlbrentry,
        refill_vector.tlbr_alias_match,
        refill_vector.tlbr_walk,
        refill_vector.tlbrbadv,
        refill_vector.tlbrera,
        refill_vector.tlbrehi,
        refill_vector.tlbrprmd,
        refill_vector.asid
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging tlbfill entryhi={:#x} entrylo0={:#x} entrylo1={:#x} search_hit={} searched_index={:#x} read_index={:#x} read_ps={} read_entryhi={:#x} read_entrylo0={:#x} read_entrylo1={:#x} low_match={} high_match={}\n",
        tlb_probe.entryhi,
        tlb_probe.entrylo0,
        tlb_probe.entrylo1,
        tlb_probe.search_hit,
        tlb_probe.searched_index,
        tlb_probe.read_index,
        tlb_probe.read_pagesize,
        tlb_probe.read_entryhi,
        tlb_probe.read_entrylo0,
        tlb_probe.read_entrylo1,
        tlb_probe.low_matches,
        tlb_probe.high_matches
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging pg-probe attempted={} before_crmd={:#x} enabled_crmd={:#x} restored_crmd={:#x} pairs_filled={} kernel_complete={} tlb_ready={}\n",
        translation_probe.attempted,
        translation_probe.before_crmd,
        translation_probe.enabled_crmd,
        translation_probe.restored_crmd,
        translation_probe.pairs_filled,
        translation_probe.kernel_complete,
        translation_probe.tlb_ready
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging refill-probe before={} after={} delta={} last_badv={:#x} lsr={:#x}\n",
        translation_probe.refill_before,
        translation_probe.refill_after,
        translation_probe
            .refill_after
            .saturating_sub(translation_probe.refill_before),
        translation_probe.refill_last_badv,
        translation_probe.refill_lsr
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
        "[kernel-la] paging linux-compat kernel_flags={:#x} linux_kernel={:#x} missing={:#x} extra={:#x} uart_flags={:#x} linux_wuc={:#x} uart_missing={:#x} uart_extra={:#x} table_flags={:#x} table_linux_sw={:#x} sw_mask={:#x}\n",
        linux_compat.kernel_flags,
        linux_compat.kernel_linux_flags,
        linux_compat.kernel_missing_flags,
        linux_compat.kernel_extra_flags,
        linux_compat.uart_flags,
        linux_compat.uart_linux_wuc_flags,
        linux_compat.uart_missing_flags,
        linux_compat.uart_extra_flags,
        linux_compat.table_flags,
        linux_compat.table_linux_software_flags,
        linux_compat.software_bit_mask
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging hooks flush={flush_addr:#x} activate={activate_addr:#x}\n"
    ));
}

fn inspect_hardware_walk_capability() -> HardwareWalkCapabilityReport {
    let cpucfg0 = read_cpucfg(0);
    let cpucfg1 = read_cpucfg(1);
    let cpucfg2 = read_cpucfg(2);
    let cpucfg3 = read_cpucfg(3);
    HardwareWalkCapabilityReport {
        cpucfg0,
        cpucfg1,
        cpucfg2,
        cpucfg3,
        paging: cpucfg1 & CPUCFG1_PAGING != 0,
        ptw: cpucfg2 & CPUCFG2_PTW != 0,
        lspw: cpucfg2 & CPUCFG2_LSPW != 0,
        rva: cpucfg3 & CPUCFG3_RVA != 0,
        pa_bits: (cpucfg1 >> CPUCFG1_PABITS_SHIFT) & CPUCFG_ADDR_BITS_MASK,
        va_bits: (cpucfg1 >> CPUCFG1_VABITS_SHIFT) & CPUCFG_ADDR_BITS_MASK,
        spw_levels: (cpucfg3 >> CPUCFG3_SPW_LVL_SHIFT) & CPUCFG3_SPW_LVL_MASK,
        rvamax: (cpucfg3 >> CPUCFG3_RVAMAX_SHIFT) & CPUCFG3_RVAMAX_MASK,
    }
}

fn inspect_tlb_refill_vector() -> TlbRefillVectorReport {
    extern "C" {
        fn loongarch_tlb_refill_entry();
    }
    let eentry = read_csr::<CSR_EENTRY>();
    let tlbrentry = read_csr::<CSR_TLBRENTRY>();
    let expected_tlbrentry =
        DMW1_BASE | mask_phys_addr(loongarch_tlb_refill_entry as *const () as usize);
    TlbRefillVectorReport {
        eentry,
        tlbrentry,
        tlbr_alias_match: tlbrentry == expected_tlbrentry,
        tlbr_walk: software_walk_leaf(tlbrentry).is_some(),
        tlbrbadv: read_csr::<CSR_TLBRBADV>(),
        tlbrera: read_csr::<CSR_TLBRERA>(),
        tlbrehi: read_csr::<CSR_TLBREHI>(),
        tlbrprmd: read_csr::<CSR_TLBRPRMD>(),
        asid: read_csr::<CSR_ASID>(),
    }
}

fn inspect_early_tlb_fill_probe(early_root: &EarlyRootTableReport) -> EarlyTlbFillProbeReport {
    let pair_base = early_root.kernel_start & TLB_ENTRYHI_VPPN_MASK;
    let low_leaf = software_walk_leaf(pair_base).unwrap_or(0);
    let high_leaf = software_walk_leaf(pair_base + PAGE_SIZE).unwrap_or(0);
    let entryhi = pair_base;
    let entrylo0 = low_leaf;
    let entrylo1 = high_leaf;

    flush_tlb_all();
    fill_tlb_pair(pair_base);
    write_csr::<CSR_TLBEHI>(entryhi);
    tlb_search();
    let searched_tlbidx = read_csr::<CSR_TLBIDX>();
    let search_hit = searched_tlbidx & TLBIDX_EHINV == 0;
    if search_hit {
        tlb_read();
    }
    let read_tlbidx = read_csr::<CSR_TLBIDX>();
    let read_entryhi = read_csr::<CSR_TLBEHI>();
    let read_entrylo0 = read_csr::<CSR_TLBELO0>();
    let read_entrylo1 = read_csr::<CSR_TLBELO1>();
    let read_pagesize = (read_tlbidx & TLBIDX_PS_MASK) >> TLBIDX_PS_SHIFT;
    flush_tlb_all();

    EarlyTlbFillProbeReport {
        entryhi,
        entrylo0,
        entrylo1,
        searched_index: searched_tlbidx & TLBIDX_INDEX_MASK,
        search_hit,
        read_index: read_tlbidx & TLBIDX_INDEX_MASK,
        read_pagesize,
        read_entryhi,
        read_entrylo0,
        read_entrylo1,
        low_matches: read_entrylo0 == entrylo0,
        high_matches: read_entrylo1 == entrylo1,
    }
}

fn inspect_translation_probe(
    early_root: &EarlyRootTableReport,
    translation_ready: &TranslationEnableReadiness,
    tlb_probe: &EarlyTlbFillProbeReport,
) -> TranslationProbeReport {
    let tlb_ready = tlb_probe.search_hit
        && tlb_probe.read_pagesize == PAGE_SIZE_BITS
        && tlb_probe.low_matches
        && tlb_probe.high_matches;
    let mut report = TranslationProbeReport {
        attempted: false,
        before_crmd: read_csr::<CSR_CRMD>(),
        enabled_crmd: 0,
        restored_crmd: 0,
        pairs_filled: 0,
        refill_before: read_refill_count(),
        refill_after: read_refill_count(),
        refill_last_badv: read_refill_badv(),
        refill_lsr: 0,
        kernel_complete: early_root.kernel_complete,
        tlb_ready,
    };
    if !translation_ready.prerequisites_met || !tlb_ready {
        report.restored_crmd = report.before_crmd;
        return report;
    }

    let pairs_filled = fill_kernel_tlb_pairs(early_root);
    compiler_fence(Ordering::SeqCst);
    write_csr::<CSR_CRMD>(translation_ready.target_crmd);
    compiler_fence(Ordering::SeqCst);
    let enabled_crmd = read_csr::<CSR_CRMD>();
    let refill_before = read_refill_count();
    let refill_lsr = unsafe { read_refill_probe_uart_lsr() };
    let refill_after = read_refill_count();
    let refill_last_badv = read_refill_badv();
    platform::console_write_fmt(format_args!(
        "[kernel-la] paging pg-probe-live crmd={enabled_crmd:#x} pairs_filled={pairs_filled}\n"
    ));
    compiler_fence(Ordering::SeqCst);
    write_csr::<CSR_CRMD>(report.before_crmd);
    compiler_fence(Ordering::SeqCst);
    let restored_crmd = read_csr::<CSR_CRMD>();
    flush_tlb_all();

    report.attempted = true;
    report.enabled_crmd = enabled_crmd;
    report.restored_crmd = restored_crmd;
    report.pairs_filled = pairs_filled;
    report.refill_before = refill_before;
    report.refill_after = refill_after;
    report.refill_last_badv = refill_last_badv;
    report.refill_lsr = refill_lsr;
    report
}

fn read_refill_count() -> usize {
    unsafe {
        // SAFETY: The early LoongArch64 path is single-core at this point.
        // Volatile is used because the refill assembly updates this symbol
        // outside Rust's aliasing model while the PG probe is running.
        core::ptr::read_volatile(addr_of_mut!(LOONGARCH_TLB_REFILL_COUNT))
    }
}

fn read_refill_badv() -> usize {
    unsafe {
        // SAFETY: See `read_refill_count`; the assembly refill path writes
        // this diagnostic word before returning from the refill exception.
        core::ptr::read_volatile(addr_of_mut!(LOONGARCH_TLB_REFILL_BADV))
    }
}

fn inspect_linux_compat_pte_report(
    early_root: &EarlyRootTableReport,
    readiness: &EarlyWalkReadiness,
) -> LinuxCompatPteReport {
    let kernel_flags = raw_pte_flags(early_root.kernel_first_leaf);
    let uart_flags = raw_pte_flags(early_root.uart_leaf);
    let table_flags = raw_pte_flags(readiness.root_table_entry)
        | raw_pte_flags(readiness.l1_table_entry)
        | raw_pte_flags(readiness.l2_table_entry);
    let software_bit_mask = LINUX_PAGE_PRESENT
        | LINUX_PAGE_WRITE
        | LINUX_PAGE_MODIFIED
        | LINUX_PAGE_PROTNONE
        | LINUX_PAGE_SPECIAL
        | LINUX_PAGE_PRESENT_INVALID;
    LinuxCompatPteReport {
        kernel_flags,
        kernel_linux_flags: LINUX_PAGE_KERNEL_FLAGS,
        kernel_missing_flags: LINUX_PAGE_KERNEL_FLAGS & !kernel_flags,
        kernel_extra_flags: kernel_flags & !LINUX_PAGE_KERNEL_FLAGS,
        uart_flags,
        uart_linux_wuc_flags: LINUX_PAGE_KERNEL_WUC_FLAGS,
        uart_missing_flags: LINUX_PAGE_KERNEL_WUC_FLAGS & !uart_flags,
        uart_extra_flags: uart_flags & !LINUX_PAGE_KERNEL_WUC_FLAGS,
        table_flags,
        table_linux_software_flags: table_flags & software_bit_mask,
        software_bit_mask,
    }
}

fn inspect_translation_enable_readiness(
    early_root: &EarlyRootTableReport,
    activate_probe: ActivateTokenProbeReport,
    readiness: &EarlyWalkReadiness,
    walk_layout: PageWalkLayoutReport,
) -> TranslationEnableReadiness {
    extern "C" {
        fn loongarch_trap_entry();
    }
    let eentry = read_csr::<CSR_EENTRY>();
    let eentry_match = eentry == loongarch_trap_entry as *const () as usize;
    let eentry_walk = software_walk_leaf(eentry).is_some();
    let report_walk = software_walk_leaf(report_status as *const () as usize).is_some();
    let enable_check_walk =
        software_walk_leaf(inspect_translation_enable_readiness as *const () as usize).is_some();
    let current_crmd = read_csr::<CSR_CRMD>();
    let target_crmd = (current_crmd | CRMD_PG) & !CRMD_DA;
    let prerequisites_met = early_root.kernel_complete
        && walk_layout.matches_software_walk
        && activate_probe.root_match
        && activate_probe.csr_match
        && activate_probe.dmw_match
        && eentry_match
        && eentry_walk
        && report_walk
        && enable_check_walk
        && readiness.kernel_entry.is_some()
        && readiness.trap_entry.is_some()
        && readiness.boot_stack_entry.is_some()
        && readiness.early_table_entry.is_some()
        && readiness.uart_entry.is_some()
        && current_crmd & CRMD_PG == 0;
    TranslationEnableReadiness {
        current_crmd,
        target_crmd,
        eentry,
        root_addr: activate_probe.root_addr,
        root_match: activate_probe.root_match,
        csr_match: activate_probe.csr_match,
        dmw_match: activate_probe.dmw_match,
        eentry_match,
        eentry_walk,
        report_walk,
        enable_check_walk,
        prerequisites_met,
    }
}

fn inspect_activate_token_probe(token: usize, plan: PageWalkConfig) -> ActivateTokenProbeReport {
    activate_token(token);
    let registers = read_registers();
    let root_addr = token_ppn(token) << PAGE_SIZE_BITS;
    ActivateTokenProbeReport {
        token,
        root_addr,
        pgdl: registers.pgdl,
        pgdh: registers.pgdh,
        pwctl0: registers.pwctl0,
        pwctl1: registers.pwctl1,
        stlbpgsize: registers.stlbpgsize,
        rvacfg: registers.rvacfg,
        dmwin0: registers.dmwin0,
        dmwin1: registers.dmwin1,
        root_match: registers.pgdl == root_addr && registers.pgdh == root_addr,
        csr_match: registers.pwctl0 == plan.pwctl0
            && registers.pwctl1 == plan.pwctl1
            && registers.stlbpgsize == plan.stlbpgsize
            && registers.rvacfg == plan.rvacfg,
        dmw_match: registers.dmwin0 == planned_dmwin0() && registers.dmwin1 == planned_dmwin1(),
        paging_enabled: registers.crmd & CRMD_PG != 0,
    }
}

fn read_csr<const CSR: usize>() -> usize {
    let value: usize;
    unsafe {
        // SAFETY: The caller supplies a LoongArch64 CSR number that is
        // readable at the current kernel privilege level. `csrrd` only reads
        // processor state and does not touch Rust-managed memory.
        asm!("csrrd {value}, {csr}", value = out(reg) value, csr = const CSR, options(nomem, nostack));
    }
    value
}

fn read_cpucfg(index: usize) -> usize {
    let value: usize;
    unsafe {
        // SAFETY: `cpucfg` reads architectural CPU feature data selected by
        // the register operand. It does not access Rust-managed memory.
        asm!("cpucfg {value}, {index}", value = out(reg) value, index = in(reg) index, options(nomem, nostack));
    }
    value
}

fn write_csr<const CSR: usize>(value: usize) {
    unsafe {
        // SAFETY: The caller supplies a LoongArch64 CSR number that is
        // writable at the current kernel privilege level. `csrwr` writes the
        // previous CSR value back into the register operand, so the operand is
        // modeled as clobbered instead of a pure input.
        asm!("csrwr {value}, {csr}", value = inout(reg) value => _, csr = const CSR, options(nomem, nostack));
    }
}

fn tlb_fill() {
    unsafe {
        // SAFETY: The caller has populated `TLBIDX`, `TLBEHI`, `TLBELO0` and
        // `TLBELO1` with a complete 4 KiB pair mapping. Paging remains off
        // during this probe, and the entry is flushed before returning.
        asm!("tlbfill", options(nomem, nostack));
    }
}

fn fill_kernel_tlb_pairs(early_root: &EarlyRootTableReport) -> usize {
    if !early_root.kernel_complete {
        return 0;
    }
    let start = early_root.kernel_start & TLB_ENTRYHI_VPPN_MASK;
    let end = align_up(early_root.kernel_end, TLB_PAIR_SIZE);
    let mut pairs = 0;
    let mut pair_base = start;
    while pair_base < end {
        fill_tlb_pair(pair_base);
        pairs += 1;
        pair_base += TLB_PAIR_SIZE;
    }
    pairs
}

fn fill_tlb_pair(pair_base: usize) {
    let entrylo0 = software_walk_leaf(pair_base).unwrap_or(0);
    let entrylo1 = software_walk_leaf(pair_base + PAGE_SIZE).unwrap_or(0);
    write_csr::<CSR_TLBIDX>(PAGE_SIZE_BITS << TLBIDX_PS_SHIFT);
    write_csr::<CSR_TLBEHI>(pair_base & TLB_ENTRYHI_VPPN_MASK);
    write_csr::<CSR_TLBELO0>(entrylo0);
    write_csr::<CSR_TLBELO1>(entrylo1);
    tlb_fill();
}

unsafe fn read_refill_probe_uart_lsr() -> usize {
    let addr = platform::UART_BASE + 5;
    // SAFETY: The caller invokes this only during the controlled PG probe,
    // after the early root table has mapped the UART page. The low MMIO
    // virtual address is intentionally not prefilled, so this volatile read
    // must exercise the TLB refill vector.
    unsafe { core::ptr::read_volatile(addr as *const u8) as usize }
}

unsafe fn read_probe_byte(addr: usize) -> u8 {
    // SAFETY: Callers only pass addresses that were checked against the
    // currently installed address-space root before enabling paging. Volatile
    // keeps the probe load observable and prevents the compiler from folding
    // it away across the paging window.
    unsafe { core::ptr::read_volatile(addr as *const u8) }
}

fn tlb_search() {
    unsafe {
        // SAFETY: `tlbsrch` searches using the current `TLBEHI`/`ASID` state
        // and reports the result in `TLBIDX`. It does not access Rust memory.
        asm!("tlbsrch", options(nomem, nostack));
    }
}

fn tlb_read() {
    unsafe {
        // SAFETY: `tlbrd` reads the TLB entry selected by `TLBIDX` into TLB
        // CSRs. The caller only invokes it after `tlbsrch` reports a hit.
        asm!("tlbrd", options(nomem, nostack));
    }
}

fn install_early_page_walk(
    early_root: &EarlyRootTableReport,
    plan: PageWalkConfig,
) -> EarlyPageWalkInstall {
    if !early_root.kernel_complete {
        return EarlyPageWalkInstall {
            pgdl: 0,
            pgdh: 0,
            pwctl0: plan.pwctl0,
            pwctl1: plan.pwctl1,
            stlbpgsize: plan.stlbpgsize,
            rvacfg: plan.rvacfg,
            dmwin0: planned_dmwin0(),
            dmwin1: planned_dmwin1(),
            installed: false,
        };
    }
    let install = install_token_root(make_token(early_root.root_ppn), plan);
    EarlyPageWalkInstall {
        pgdl: install.pgdl,
        pgdh: install.pgdh,
        pwctl0: install.pwctl0,
        pwctl1: install.pwctl1,
        stlbpgsize: install.stlbpgsize,
        rvacfg: install.rvacfg,
        dmwin0: install.dmwin0,
        dmwin1: install.dmwin1,
        installed: true,
    }
}

fn install_token_root(token: usize, plan: PageWalkConfig) -> ActivateTokenProbeReport {
    let root_addr = token_ppn(token) << PAGE_SIZE_BITS;
    let dmwin0 = planned_dmwin0();
    let dmwin1 = planned_dmwin1();
    compiler_fence(Ordering::Release);
    write_csr::<CSR_PWCTL0>(plan.pwctl0);
    write_csr::<CSR_PWCTL1>(plan.pwctl1);
    write_csr::<CSR_STLBPGSIZE>(plan.stlbpgsize);
    write_csr::<CSR_RVACFG>(plan.rvacfg);
    write_csr::<CSR_DMWIN0>(dmwin0);
    write_csr::<CSR_DMWIN1>(dmwin1);
    write_csr::<CSR_PGDL>(root_addr);
    write_csr::<CSR_PGDH>(root_addr);
    compiler_fence(Ordering::Acquire);
    ActivateTokenProbeReport {
        token,
        root_addr,
        pgdl: root_addr,
        pgdh: root_addr,
        pwctl0: plan.pwctl0,
        pwctl1: plan.pwctl1,
        stlbpgsize: plan.stlbpgsize,
        rvacfg: plan.rvacfg,
        dmwin0,
        dmwin1,
        root_match: true,
        csr_match: true,
        dmw_match: true,
        paging_enabled: read_csr::<CSR_CRMD>() & CRMD_PG != 0,
    }
}

const fn planned_dmwin0() -> usize {
    DMW0_BASE | DMW_PLV0
}

const fn planned_dmwin1() -> usize {
    DMW1_BASE | DMW_MAT_COHERENT_CACHED | DMW_PLV0
}

fn inspect_page_walk_layout(plan: PageWalkConfig) -> PageWalkLayoutReport {
    let ptbase = field(plan.pwctl0, PWCTL0_PTBASE_SHIFT, 5);
    let ptwidth = field(plan.pwctl0, PWCTL0_PTWIDTH_SHIFT, 5);
    let dir_bases = [
        field(plan.pwctl0, PWCTL0_DIR0BASE_SHIFT, 5),
        field(plan.pwctl0, PWCTL0_DIR1BASE_SHIFT, 5),
        field(plan.pwctl1, PWCTL1_DIR2BASE_SHIFT, 6),
    ];
    let dir_widths = [
        field(plan.pwctl0, PWCTL0_DIR0WIDTH_SHIFT, 5),
        field(plan.pwctl0, PWCTL0_DIR1WIDTH_SHIFT, 5),
        field(plan.pwctl1, PWCTL1_DIR2WIDTH_SHIFT, 6),
    ];
    let pte_width_64 = field(plan.pwctl0, PWCTL0_PTEW_SHIFT, 2) == PAGE_WALK_PTEW_64BIT;
    let page_table_width_64 = field(plan.pwctl1, PWCTL1_PTW_SHIFT, 1) == PAGE_WALK_PTW_64BIT;
    let covers_vpn = ptbase == PAGE_SIZE_BITS
        && ptwidth == PAGE_WALK_WIDTH
        && dir_bases[0] == PAGE_SIZE_BITS + PAGE_WALK_WIDTH
        && dir_bases[1] == PAGE_SIZE_BITS + PAGE_WALK_WIDTH * 2
        && dir_bases[2] == PAGE_SIZE_BITS + PAGE_WALK_WIDTH * 3
        && dir_widths == [PAGE_WALK_WIDTH; PAGE_TABLE_LEVELS - 1]
        && ptbase + ptwidth + dir_widths.iter().sum::<usize>() == PAGE_SIZE_BITS + VPN_WIDTH;
    PageWalkLayoutReport {
        ptbase,
        ptwidth,
        dir_bases,
        dir_widths,
        pte_width_64,
        page_table_width_64,
        covers_vpn,
        matches_software_walk: covers_vpn && pte_width_64 && page_table_width_64,
    }
}

const fn field(value: usize, shift: usize, width: usize) -> usize {
    (value >> shift) & ((1usize << width) - 1)
}

const fn align_up(value: usize, align: usize) -> usize {
    (value + align - 1) & !(align - 1)
}

fn inspect_early_walk_readiness() -> EarlyWalkReadiness {
    extern "C" {
        fn _start();
        fn loongarch_trap_entry();
        fn boot_stack_top();
    }
    let kernel_entry = _start as *const () as usize;
    let trap_entry = loongarch_trap_entry as *const () as usize;
    let boot_stack = boot_stack_top as *const () as usize - core::mem::size_of::<usize>();
    let early_table = early_table_addr(EARLY_TABLE_ROOT);
    let kernel_dmw_alias = DMW1_BASE | mask_phys_addr(kernel_entry);
    let uart_dmw_alias = DMW0_BASE | mask_phys_addr(platform::UART_BASE);
    let kernel_indexes = vpn_indexes(kernel_entry >> PAGE_SIZE_BITS);
    EarlyWalkReadiness {
        kernel_entry: software_walk_leaf(kernel_entry),
        trap_entry: software_walk_leaf(trap_entry),
        boot_stack_entry: software_walk_leaf(boot_stack),
        early_table_entry: software_walk_leaf(early_table),
        uart_entry: software_walk_leaf(platform::UART_BASE),
        kernel_current_dmw: dmw_matches_current_address(kernel_entry, planned_dmwin1()),
        uart_current_dmw: dmw_matches_current_address(platform::UART_BASE, planned_dmwin0()),
        kernel_dmw_alias,
        uart_dmw_alias,
        root_table_entry: early_table_entry(EARLY_TABLE_ROOT, kernel_indexes[0]),
        l1_table_entry: early_table_entry(EARLY_SHARED_L1, kernel_indexes[1]),
        l2_table_entry: early_table_entry(EARLY_KERNEL_L2, kernel_indexes[2]),
    }
}

fn software_walk_leaf(addr: usize) -> Option<usize> {
    let indexes = vpn_indexes(addr >> PAGE_SIZE_BITS);
    let mut table = EARLY_TABLE_ROOT;
    for (level, index) in indexes.into_iter().enumerate() {
        let entry = early_table_entry(table, index);
        if entry & PTE_FLAG_VALID == 0 {
            return None;
        }
        if level == PAGE_TABLE_LEVELS - 1 {
            return Some(entry);
        }
        table = early_table_index_from_ppn(pte_ppn(entry))?;
    }
    None
}

fn early_table_entry(table: usize, index: usize) -> usize {
    if table >= EARLY_TABLE_COUNT || index >= PTE_COUNT {
        return 0;
    }
    unsafe {
        // SAFETY: Bounds are checked above, and the early table storage is
        // private to the single-core LoongArch64 early boot path.
        let base = addr_of_mut!(EARLY_PAGE_TABLES) as *mut EarlyPageTablePage;
        (*base.add(table)).entries[index]
    }
}

fn early_table_index_from_ppn(ppn: usize) -> Option<usize> {
    let base = early_table_ppn(EARLY_TABLE_ROOT);
    let offset = ppn.checked_sub(base)?;
    if offset < EARLY_TABLE_COUNT {
        Some(offset)
    } else {
        None
    }
}

fn dmw_matches_current_address(addr: usize, dmwin: usize) -> bool {
    let segment = dmwin & (0xffffusize << DMW_PABITS);
    segment != 0 && (addr & (0xffffusize << DMW_PABITS)) == segment
}

fn early_table_ppn(index: usize) -> usize {
    early_table_addr(index) >> PAGE_SIZE_BITS
}

fn early_table_addr(index: usize) -> usize {
    unsafe {
        // SAFETY: `index` is selected from the private early page-table page
        // constants in this module and is below `EARLY_TABLE_COUNT`.
        let base = addr_of_mut!(EARLY_PAGE_TABLES) as *mut EarlyPageTablePage;
        base.add(index) as usize
    }
}

unsafe fn clear_early_tables() {
    // SAFETY: The caller has exclusive early-boot access to the static table
    // storage. `write_bytes` clears exactly the allocated table array.
    unsafe {
        write_bytes(
            addr_of_mut!(EARLY_PAGE_TABLES) as *mut u8,
            0,
            core::mem::size_of::<[EarlyPageTablePage; EARLY_TABLE_COUNT]>(),
        );
    }
}

unsafe fn link_table(parent: usize, index: usize, child: usize) {
    // SAFETY: The caller passes valid private table indexes and a VPN index
    // produced by `vpn_indexes`, so the selected entry is within bounds.
    unsafe {
        write_entry(parent, index, table_pte_bits(early_table_ppn(child)));
    }
}

unsafe fn map_leaf_range(
    table: usize,
    start_index: usize,
    start_ppn: usize,
    page_count: usize,
    flags: usize,
) {
    for offset in 0..page_count {
        // SAFETY: The caller has checked that `start_index + page_count`
        // stays within one leaf table.
        unsafe {
            write_entry(
                table,
                start_index + offset,
                pte_bits(start_ppn + offset, flags),
            );
        }
    }
}

unsafe fn write_entry(table: usize, index: usize, value: usize) {
    // SAFETY: The caller ensures `table < EARLY_TABLE_COUNT` and
    // `index < PTE_COUNT`. All accesses target the private early table array.
    unsafe {
        let base = addr_of_mut!(EARLY_PAGE_TABLES) as *mut EarlyPageTablePage;
        (*base.add(table)).entries[index] = value;
    }
}

fn kernel_start() -> usize {
    extern "C" {
        fn skernel();
    }
    skernel as *const () as usize
}

fn kernel_end() -> usize {
    extern "C" {
        fn ekernel();
    }
    ekernel as *const () as usize
}

fn page_count(start: usize, end: usize) -> usize {
    if end <= start {
        return 0;
    }
    let Some(size) = end.checked_sub(start) else {
        return 0;
    };
    let misalignment = start & (PAGE_SIZE - 1);
    let Some(covered_size) = size.checked_add(misalignment) else {
        return 0;
    };
    covered_size.div_ceil(PAGE_SIZE)
}

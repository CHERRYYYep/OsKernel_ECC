//! Address Space [`MemorySet`] management of Process

use super::{frame_alloc, FrameTracker};
use super::{PTEFlags, PageTable, PageTableEntry};
use super::{PhysAddr, PhysPageNum, VirtAddr, VirtPageNum};
use super::{StepByOne, VPNRange};
#[cfg(target_arch = "riscv64")]
use crate::config::{MEMORY_END, MMIO};
use crate::config::PAGE_SIZE;
use crate::sync::UPSafeCell;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use lazy_static::*;

#[cfg(target_arch = "riscv64")]
extern "C" {
    fn stext();
    fn etext();
    fn srodata();
    fn erodata();
    fn sdata();
    fn edata();
    fn sbss_with_stack();
    fn ebss();
    fn ekernel();
}

lazy_static! {
    /// The kernel's initial memory mapping(kernel address space)
    pub static ref KERNEL_SPACE: Arc<UPSafeCell<MemorySet>> =
        Arc::new(unsafe { UPSafeCell::new(MemorySet::new_kernel()) });
}

/// the kernel token
pub fn kernel_token() -> usize {
    KERNEL_SPACE.exclusive_access().token()
}

/// address space
pub struct MemorySet {
    /// page table
    pub page_table: PageTable,
    /// areas
    pub areas: Vec<MapArea>,
}

impl MemorySet {
    /// Fallibly create a new empty `MemorySet`, returning `None` on OOM.
    pub fn try_new_bare() -> Option<Self> {
        Some(Self {
            page_table: PageTable::try_new()?,
            areas: Vec::new(),
        })
    }
    /// Create a new empty `MemorySet`.
    pub fn new_bare() -> Self {
        Self {
            page_table: PageTable::new(),
            areas: Vec::new(),
        }
    }
    /// Get he page table token
    pub fn token(&self) -> usize {
        self.page_table.token()
    }
    /// Add a new MapArea into this MemorySet.
    /// Assuming that there are no conflicts in the virtual address
    /// space.
    pub(super) fn push(&mut self, mut map_area: MapArea, data: Option<&[u8]>) {
        map_area.map(&mut self.page_table);
        if let Some(data) = data {
            map_area.copy_data(&mut self.page_table, data);
        }
        self.areas.push(map_area);
    }
    /// Fallibly map per-architecture user trampoline pages (not tracked in `self.areas`).
    ///
    /// - RISC-V 64 runs a higher-half kernel with shared `L2[256..512]` and needs
    ///   no user trampoline page.
    /// - LoongArch64 runs its kernel in hardware `DMW1` and only maps the
    ///   user-executable `rt_sigreturn` stub at `SIGRETURN_TRAMPOLINE`.
    pub(super) fn try_map_trampoline(&mut self) -> bool {
        #[cfg(target_arch = "loongarch64")]
        {
            extern "C" {
                fn loongarch_sigreturn_trampoline();
            }
            let sigtramp_pa = crate::arch::paging::kernel_to_phys_addr(
                loongarch_sigreturn_trampoline as *const () as usize,
            );
            return self.page_table.try_map(
                VirtAddr::from(crate::arch::paging::SIGRETURN_TRAMPOLINE).into(),
                PhysAddr::from(sigtramp_pa).into(),
                PTEFlags::R | PTEFlags::X | PTEFlags::U,
            );
        }
        #[cfg(not(target_arch = "loongarch64"))]
        {
            true
        }
    }

    /// Map per-architecture user trampoline pages (not tracked in `self.areas`).
    pub(super) fn map_trampoline(&mut self) {
        assert!(
            self.try_map_trampoline(),
            "map_trampoline failed due to out of memory or conflict"
        );
    }
    /// Build the kernel address space.
    ///
    /// - On RISC-V 64, maps higher-half kernel sections, linear RAM, and MMIO,
    ///   and pre-allocates `L2[511]` for dynamic `KernelStack`s.
    /// - On LoongArch64, the kernel runs entirely in hardware `DMW0`/`DMW1`
    ///   windows, bypassing page tables and TLB completely (0 kernel mappings).
    pub fn new_kernel() -> Self {
        #[cfg(target_arch = "riscv64")]
        {
            let mut memory_set = Self::new_bare();
            memory_set
                .page_table
                .ensure_kernel_l2_slot(crate::arch::paging::KERNEL_STACK_L2_INDEX);
            memory_set.map_kernel_linear_sections();
            memory_set.map_mmio_ranges();
            memory_set
        }
        #[cfg(target_arch = "loongarch64")]
        {
            Self::new_bare()
        }
    }

    /// Install architecture-required kernel mappings into a newly built user address space.
    ///
    /// - On RISC-V 64, shares `KERNEL_SPACE`'s higher-half top-level entries
    ///   (`L2[256..512]`).
    /// - On LoongArch64, this is a no-op: the kernel runs in hardware `DMW0`/`DMW1`
    ///   and user page tables contain purely user-space mappings.
    pub(super) fn map_user_kernel_mappings(&mut self) {
        #[cfg(target_arch = "riscv64")]
        {
            let kernel_space = KERNEL_SPACE.exclusive_access();
            self.page_table
                .share_kernel_high_half(&kernel_space.page_table);
        }
    }

    #[cfg(target_arch = "riscv64")]
    fn map_kernel_linear_sections(&mut self) {
        // map kernel sections
        let stext = stext as *const () as usize;
        let etext = etext as *const () as usize;
        let srodata = srodata as *const () as usize;
        let erodata = erodata as *const () as usize;
        let sdata = sdata as *const () as usize;
        let edata = edata as *const () as usize;
        let sbss_with_stack = sbss_with_stack as *const () as usize;
        let ebss = ebss as *const () as usize;
        let ekernel = ekernel as *const () as usize;
        info!(".text [{:#x}, {:#x})", stext, etext);
        info!(".rodata [{:#x}, {:#x})", srodata, erodata);
        info!(".data [{:#x}, {:#x})", sdata, edata);
        info!(".bss [{:#x}, {:#x})", sbss_with_stack, ebss);
        info!("mapping .text section");
        self.push(
            MapArea::new(
                stext.into(),
                etext.into(),
                MapType::Identical,
                MapPermission::R | MapPermission::X,
            ),
            None,
        );
        info!("mapping .rodata section");
        self.push(
            MapArea::new(
                srodata.into(),
                erodata.into(),
                MapType::Identical,
                MapPermission::R,
            ),
            None,
        );
        info!("mapping .data section");
        self.push(
            MapArea::new(
                sdata.into(),
                edata.into(),
                MapType::Identical,
                MapPermission::R | MapPermission::W,
            ),
            None,
        );
        info!("mapping .bss section");
        self.push(
            MapArea::new(
                sbss_with_stack.into(),
                ebss.into(),
                MapType::Identical,
                MapPermission::R | MapPermission::W,
            ),
            None,
        );
        info!("mapping physical memory");
        let memory_end_va = crate::arch::paging::phys_to_kernel_addr(MEMORY_END);
        self.push(
            MapArea::new(
                ekernel.into(),
                memory_end_va.into(),
                MapType::Identical,
                MapPermission::R | MapPermission::W,
            ),
            None,
        );
    }

    #[cfg(target_arch = "riscv64")]
    fn map_mmio_ranges(&mut self) {
        info!("mapping memory-mapped registers");
        for pair in MMIO {
            let start_va = crate::arch::paging::phys_to_kernel_addr((*pair).0);
            let end_va = crate::arch::paging::phys_to_kernel_addr((*pair).0 + (*pair).1);
            self.push(
                MapArea::new(
                    start_va.into(),
                    end_va.into(),
                    MapType::Identical,
                    MapPermission::R | MapPermission::W,
                ),
                None,
            );
        }
    }
    /// Translate a virtual page number to a page table entry
    pub fn translate(&self, vpn: VirtPageNum) -> Option<PageTableEntry> {
        self.page_table.translate(vpn)
    }
}

pub struct MapArea {
    pub vpn_range: VPNRange,
    pub data_frames: BTreeMap<VirtPageNum, Arc<FrameTracker>>,
    pub map_type: MapType,
    pub map_perm: MapPermission,
    /// Whether frames in this area are shared into child processes on fork.
    pub shared: bool,
}

impl MapArea {
    pub fn new(
        start_va: VirtAddr,
        end_va: VirtAddr,
        map_type: MapType,
        map_perm: MapPermission,
    ) -> Self {
        let start_vpn: VirtPageNum = start_va.floor();
        let end_vpn: VirtPageNum = end_va.ceil();
        Self {
            vpn_range: VPNRange::new(start_vpn, end_vpn),
            data_frames: BTreeMap::new(),
            map_type,
            map_perm,
            shared: false,
        }
    }

    pub(super) fn map_one_checked(&mut self, page_table: &mut PageTable, vpn: VirtPageNum) -> bool {
        let Some(pte_flags) = PTEFlags::from_bits(u16::from(self.map_perm.bits)) else {
            return false;
        };
        let ppn: PhysPageNum;
        match self.map_type {
            MapType::Identical => {
                let va: usize = VirtAddr::from(vpn).into();
                let pa = crate::arch::paging::kernel_to_phys_addr(va);
                ppn = PhysAddr::from(pa).floor();
                if !page_table.try_map(vpn, ppn, pte_flags) {
                    return false;
                }
            }
            MapType::Framed => {
                let Some(frame) = frame_alloc() else {
                    return false;
                };
                let frame = Arc::new(frame);
                ppn = frame.ppn;
                if !page_table.try_map(vpn, ppn, pte_flags) {
                    return false;
                }
                self.data_frames.insert(vpn, frame);
            }
        }
        true
    }
    pub fn map_one(&mut self, page_table: &mut PageTable, vpn: VirtPageNum) {
        assert!(self.map_one_checked(page_table, vpn));
    }
    pub fn map(&mut self, page_table: &mut PageTable) {
        for vpn in self.vpn_range {
            self.map_one(page_table, vpn);
        }
    }

    /// data: start-aligned but maybe with shorter length
    /// assume that all frames were cleared before
    pub fn copy_data(&mut self, page_table: &mut PageTable, data: &[u8]) {
        self.copy_data_with_offset(page_table, 0, data);
    }

    /// Copy data into an area whose first byte may start inside the first page.
    pub(super) fn copy_data_with_offset(
        &mut self,
        page_table: &mut PageTable,
        mut page_offset: usize,
        data: &[u8],
    ) {
        assert_eq!(self.map_type, MapType::Framed);
        let mut start: usize = 0;
        let mut current_vpn = self.vpn_range.get_start();
        let len = data.len();
        loop {
            let copy_len = (PAGE_SIZE - page_offset).min(len - start);
            let src = &data[start..start + copy_len];
            let dst = &mut page_table
                .translate(current_vpn)
                .unwrap()
                .ppn()
                .get_bytes_array()[page_offset..page_offset + src.len()];
            dst.copy_from_slice(src);
            start += copy_len;
            if start >= len {
                break;
            }
            current_vpn.step();
            page_offset = 0;
        }
    }
}

#[derive(Copy, Clone, PartialEq, Debug)]
pub enum MapType {
    Identical,
    Framed,
}

bitflags! {
    /// map permission corresponding to that in pte: `R W X U`
    pub struct MapPermission: u8 {
        ///Readable
        const R = 1 << 1;
        ///Writable
        const W = 1 << 2;
        ///Excutable
        const X = 1 << 3;
        ///Accessible in U mode
        const U = 1 << 4;
    }
}

/// Verify kernel page-table section permissions (RISC-V 64 SV39).
///
/// LoongArch64 runs its kernel in hardware `DMW1` direct mapping without
/// kernel page-table entries, so this test is a no-op there.
#[allow(unused)]
pub fn remap_test() {
    #[cfg(target_arch = "riscv64")]
    {
        let mut kernel_space = KERNEL_SPACE.exclusive_access();
        let mid_text: VirtAddr =
            ((stext as *const () as usize + etext as *const () as usize) / 2).into();
        let mid_rodata: VirtAddr =
            ((srodata as *const () as usize + erodata as *const () as usize) / 2).into();
        let mid_data: VirtAddr =
            ((sdata as *const () as usize + edata as *const () as usize) / 2).into();
        assert!(!kernel_space
            .page_table
            .translate(mid_text.floor())
            .unwrap()
            .writable(),);
        assert!(!kernel_space
            .page_table
            .translate(mid_rodata.floor())
            .unwrap()
            .writable(),);
        assert!(!kernel_space
            .page_table
            .translate(mid_data.floor())
            .unwrap()
            .executable(),);
    }
}

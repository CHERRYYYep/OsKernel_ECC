//! Implementation of [`PageTableEntry`] and [`PageTable`].
use super::{frame_alloc, FrameTracker, PTEFlags, PageTableEntry, PhysPageNum, VirtPageNum};
use crate::arch::paging;
use alloc::vec;
use alloc::vec::Vec;

/// page table structure
pub struct PageTable {
    pub(super) root_ppn: PhysPageNum,
    pub(super) frames: Vec<FrameTracker>,
}

/// Assume that it won't oom when creating/mapping unless using `try_*` variants.
impl PageTable {
    /// Fallibly create a new page table, returning `None` if physical memory is exhausted.
    pub fn try_new() -> Option<Self> {
        let frame = frame_alloc()?;
        Some(PageTable {
            root_ppn: frame.ppn,
            frames: vec![frame],
        })
    }
    /// Create a new page table
    pub fn new() -> Self {
        Self::try_new().expect("PageTable::new out of memory")
    }
    fn find_pte_create(&mut self, vpn: VirtPageNum) -> Option<&mut PageTableEntry> {
        let idxs = vpn.indexes();
        let mut ppn = self.root_ppn;
        for (i, idx) in idxs.iter().enumerate() {
            let pte = &mut ppn.get_pte_array()[*idx];
            if i == paging::PAGE_TABLE_LEVELS - 1 {
                return Some(pte);
            }
            if !pte.is_valid() {
                let frame = frame_alloc()?;
                *pte = PageTableEntry::new(frame.ppn, PTEFlags::V);
                self.frames.push(frame);
            }
            ppn = pte.ppn();
        }
        None
    }
    pub(super) fn find_pte(&self, vpn: VirtPageNum) -> Option<&mut PageTableEntry> {
        let idxs = vpn.indexes();
        let mut ppn = self.root_ppn;
        let mut result: Option<&mut PageTableEntry> = None;
        for (i, idx) in idxs.iter().enumerate() {
            let pte = &mut ppn.get_pte_array()[*idx];
            if i == paging::PAGE_TABLE_LEVELS - 1 {
                result = Some(pte);
                break;
            }
            if !pte.is_valid() {
                return None;
            }
            ppn = pte.ppn();
        }
        result
    }
    /// Fallibly map `vpn` to `ppn` with `flags`, returning `false` on OOM or if
    /// `vpn` is already mapped.
    pub fn try_map(&mut self, vpn: VirtPageNum, ppn: PhysPageNum, flags: PTEFlags) -> bool {
        let Some(pte) = self.find_pte_create(vpn) else {
            return false;
        };
        if pte.is_valid() {
            return false;
        }
        *pte = PageTableEntry::new(ppn, flags | PTEFlags::V);
        true
    }
    /// set the map between virtual page number and physical page number
    #[allow(unused)]
    pub fn map(&mut self, vpn: VirtPageNum, ppn: PhysPageNum, flags: PTEFlags) {
        let pte = self
            .find_pte_create(vpn)
            .expect("PageTable::map out of memory");
        assert!(!pte.is_valid(), "vpn {:?} is mapped before mapping", vpn);
        *pte = PageTableEntry::new(ppn, flags | PTEFlags::V);
    }
    /// remove the map between virtual page number and physical page number
    #[allow(unused)]
    pub fn unmap(&mut self, vpn: VirtPageNum) {
        if let Some(pte) = self.find_pte(vpn) {
            if pte.is_valid() {
                *pte = PageTableEntry::empty();
            }
        }
    }
    /// get the page table entry from the virtual page number
    pub fn translate(&self, vpn: VirtPageNum) -> Option<PageTableEntry> {
        self.find_pte(vpn)
            .and_then(|pte| if pte.is_valid() { Some(*pte) } else { None })
    }
    /// get the token from the page table
    pub fn token(&self) -> usize {
        paging::make_token(self.root_ppn.0)
    }

    /// Pre-allocate an intermediate L1 page table under top-level slot `l2_idx`
    /// in `KERNEL_SPACE` so every user page table that shares `L2[256..512]`
    /// automatically observes future dynamic mappings (such as `KernelStack`s)
    /// inserted into that slot.
    #[cfg(target_arch = "riscv64")]
    pub fn ensure_kernel_l2_slot(&mut self, l2_idx: usize) {
        let entry = &mut self.root_ppn.get_pte_array()[l2_idx];
        if !entry.is_valid() {
            let frame = frame_alloc().unwrap();
            *entry = PageTableEntry::new(frame.ppn, PTEFlags::V);
            self.frames.push(frame);
        }
    }

    /// Share the entire higher-half kernel top-level page table (`L2[256..512]`)
    /// from `kernel_pt` into this user page table.
    ///
    /// Only the 256 top-level 8-byte PTEs are copied; all underlying kernel
    /// intermediate/leaf page-table frames remain owned solely by `kernel_pt`
    /// (never pushed into `self.frames`), so dropping this user `PageTable`
    /// never frees any kernel page-table page.
    #[cfg(target_arch = "riscv64")]
    pub fn share_kernel_high_half(&mut self, kernel_pt: &PageTable) {
        let start = paging::KERNEL_HIGH_HALF_L2_START;
        let kernel_root = kernel_pt.root_ppn.get_pte_array();
        let user_root = self.root_ppn.get_pte_array();
        for idx in start..paging::PTE_COUNT {
            let kernel_pte = kernel_root[idx];
            if kernel_pte.is_valid() {
                assert!(
                    !user_root[idx].is_valid() || user_root[idx].bits == kernel_pte.bits,
                    "user L2 entry {} conflicts with shared higher-half kernel space",
                    idx
                );
                user_root[idx] = kernel_pte;
            }
        }
    }
}

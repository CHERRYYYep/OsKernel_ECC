//! User address-space construction and mutation helpers for [`MemorySet`].

use super::frame_alloc;
use super::PageTable;
use super::{MemorySet, VirtAddr, VirtPageNum};
use super::VPNRange;
use super::memory_set::{MapArea, MapPermission, MapType};
use crate::arch::paging;
use crate::config::PAGE_SIZE;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use super::{FrameTracker, PTEFlags};

impl MapArea {
    pub(super) fn new_with_shared(
        start_va: VirtAddr,
        end_va: VirtAddr,
        map_type: MapType,
        map_perm: MapPermission,
        shared: bool,
    ) -> Self {
        let mut area = Self::new(start_va, end_va, map_type, map_perm);
        area.shared = shared;
        area
    }

    pub(super) fn from_another(another: &Self) -> Self {
        Self {
            vpn_range: VPNRange::new(another.vpn_range.get_start(), another.vpn_range.get_end()),
            data_frames: BTreeMap::new(),
            map_type: another.map_type,
            map_perm: another.map_perm,
            shared: another.shared,
        }
    }

    pub(super) fn contains(&self, vpn: VirtPageNum) -> bool {
        self.vpn_range.get_start() <= vpn && vpn < self.vpn_range.get_end()
    }

    pub(super) fn unmap_one(&mut self, page_table: &mut PageTable, vpn: VirtPageNum) {
        if self.map_type == MapType::Framed {
            self.data_frames.remove(&vpn);
        }
        page_table.unmap(vpn);
    }

    pub(super) fn unmap(&mut self, page_table: &mut PageTable) {
        for vpn in self.vpn_range {
            self.unmap_one(page_table, vpn);
        }
    }

    pub(super) fn shrink_to(&mut self, page_table: &mut PageTable, new_end: VirtPageNum) {
        let start = self.vpn_range.get_start();
        let end = self.vpn_range.get_end();
        if new_end >= end {
            return;
        }
        let new_end = if new_end < start { start } else { new_end };
        for vpn in VPNRange::new(new_end, end) {
            self.unmap_one(page_table, vpn)
        }
        self.vpn_range = VPNRange::new(self.vpn_range.get_start(), new_end);
    }

    pub(super) fn append_to(&mut self, page_table: &mut PageTable, new_end: VirtPageNum) {
        for vpn in VPNRange::new(self.vpn_range.get_end(), new_end) {
            self.map_one(page_table, vpn)
        }
        self.vpn_range = VPNRange::new(self.vpn_range.get_start(), new_end);
    }
}

/// Metadata needed to build a Linux-compatible initial user stack.
#[derive(Clone, Copy)]
pub struct ElfInfo {
    /// Entry address where the kernel transfers control.
    pub entry: usize,
    /// Original application entry address reported through auxv `AT_ENTRY`.
    pub at_entry: usize,
    /// Virtual address of the ELF program header table.
    pub phdr: usize,
    /// Size of each program header entry.
    pub phent: usize,
    /// Number of program header entries.
    pub phnum: usize,
    /// Base address where the ELF interpreter is loaded, or 0 for static ELF.
    pub at_base: usize,
    /// Virtual address of PT_TLS initialization image.
    pub tls_vaddr: usize,
    /// File-backed bytes in PT_TLS.
    pub tls_filesz: usize,
    /// Total PT_TLS memory size, including zeroed tbss.
    pub tls_memsz: usize,
    /// PT_TLS alignment.
    pub tls_align: usize,
    /// Base of the kernel-created static TLS area.
    pub tls_base: usize,
    /// Initial program break, placed after the loaded ELF image.
    pub heap_bottom: usize,
}

impl MemorySet {
    /// Assume that no conflicts.
    pub fn insert_framed_area(
        &mut self,
        start_va: VirtAddr,
        end_va: VirtAddr,
        permission: MapPermission,
    ) {
        self.push(
            MapArea::new(start_va, end_va, MapType::Framed, permission),
            None,
        );
    }

    /// Insert an mmap area while tolerating pages already mapped by earlier
    /// dynamic-loader mappings.
    pub fn insert_mmap_area(
        &mut self,
        start_va: VirtAddr,
        end_va: VirtAddr,
        permission: MapPermission,
    ) {
        self.insert_mmap_area_with_shared(start_va, end_va, permission, false);
    }

    /// Insert an anonymous user area without allocating physical pages.
    pub fn insert_lazy_mmap_area(
        &mut self,
        start_va: VirtAddr,
        end_va: VirtAddr,
        permission: MapPermission,
    ) {
        self.areas
            .push(MapArea::new(start_va, end_va, MapType::Framed, permission));
    }

    /// Insert an mmap area and optionally keep its frames shared across fork.
    pub fn insert_mmap_area_with_shared(
        &mut self,
        start_va: VirtAddr,
        end_va: VirtAddr,
        permission: MapPermission,
        shared: bool,
    ) {
        let pte_flags = PTEFlags::from_bits(permission.bits()).unwrap();
        let mut run_start: Option<VirtPageNum> = None;
        let start_vpn = start_va.floor();
        let end_vpn = end_va.ceil();
        for vpn in VPNRange::new(start_vpn, end_vpn) {
            if self.translate(vpn).is_some() {
                if let Some(start) = run_start.take() {
                    self.push(
                        MapArea::new_with_shared(
                            start.into(),
                            vpn.into(),
                            MapType::Framed,
                            permission,
                            shared,
                        ),
                        None,
                    );
                }
                self.page_table.add_flags(vpn, pte_flags);
            } else if run_start.is_none() {
                run_start = Some(vpn);
            }
        }
        if let Some(start) = run_start {
            self.push(
                MapArea::new_with_shared(
                    start.into(),
                    end_vpn.into(),
                    MapType::Framed,
                    permission,
                    shared,
                ),
                None,
            );
        }
        paging::flush_tlb_all();
    }

    /// Add permissions to already mapped user pages in a virtual range.
    pub fn add_permissions(
        &mut self,
        start_va: VirtAddr,
        end_va: VirtAddr,
        permission: MapPermission,
    ) {
        if paging::overlaps_reserved_kernel_va(start_va.0, end_va.0) {
            return;
        }
        let pte_flags = PTEFlags::from_bits(permission.bits()).unwrap();
        let start_vpn = start_va.floor();
        let end_vpn = end_va.ceil();
        for vpn in VPNRange::new(start_vpn, end_vpn) {
            self.page_table.add_flags(vpn, pte_flags);
        }
        for area in self.areas.iter_mut() {
            let area_start = area.vpn_range.get_start();
            let area_end = area.vpn_range.get_end();
            if start_vpn < area_end && end_vpn > area_start {
                area.map_perm |= permission;
            }
        }
        paging::flush_tlb_all();
    }

    /// Allocate one page for an anonymous mmap area after a user page fault.
    pub fn handle_lazy_page_fault(
        &mut self,
        fault_va: VirtAddr,
        store: bool,
        instruction: bool,
    ) -> bool {
        let vpn = fault_va.floor();
        if self.page_table.translate(vpn).is_some() {
            return false;
        }
        let Some(area) = self.areas.iter_mut().find(|area| area.contains(vpn)) else {
            return false;
        };
        if area.map_type != MapType::Framed || area.shared {
            return false;
        }
        if instruction && !area.map_perm.contains(MapPermission::X) {
            return false;
        }
        if store && !area.map_perm.contains(MapPermission::W) {
            return false;
        }
        if !store
            && !instruction
            && !(area.map_perm.contains(MapPermission::R)
                || area.map_perm.contains(MapPermission::W))
        {
            return false;
        }
        if !area.map_one_checked(&mut self.page_table, vpn) {
            return false;
        }
        paging::flush_tlb_all();
        true
    }

    /// Insert a user mmap area backed by pre-existing shared physical frames.
    pub fn insert_shared_frames_area(
        &mut self,
        start_va: VirtAddr,
        end_va: VirtAddr,
        permission: MapPermission,
        frames: &[Arc<FrameTracker>],
    ) -> bool {
        let start_vpn = start_va.floor();
        let end_vpn = end_va.ceil();
        let page_count = end_vpn.0.saturating_sub(start_vpn.0);
        if page_count != frames.len() {
            return false;
        }
        for vpn in VPNRange::new(start_vpn, end_vpn) {
            if self.translate(vpn).is_some() {
                return false;
            }
        }
        let mut map_area =
            MapArea::new_with_shared(start_va, end_va, MapType::Framed, permission, true);
        let pte_flags = PTEFlags::from_bits(permission.bits()).unwrap();
        for (idx, vpn) in VPNRange::new(start_vpn, end_vpn).into_iter().enumerate() {
            let frame = Arc::clone(&frames[idx]);
            self.page_table.map(vpn, frame.ppn, pte_flags);
            map_area.data_frames.insert(vpn, frame);
        }
        self.areas.push(map_area);
        paging::flush_tlb_all();
        true
    }

    /// remove a area
    pub fn remove_area_with_start_vpn(&mut self, start_vpn: VirtPageNum) {
        if let Some((idx, area)) = self
            .areas
            .iter_mut()
            .enumerate()
            .find(|(_, area)| area.vpn_range.get_start() == start_vpn)
        {
            area.unmap(&mut self.page_table);
            self.areas.remove(idx);
            paging::flush_tlb_all();
        }
    }

    fn map_elf_loads(
        memory_set: &mut Self,
        elf: &xmas_elf::ElfFile,
        load_bias: usize,
    ) -> (usize, usize, usize, usize, usize, usize, usize, usize) {
        let elf_header = elf.header;
        let ph_count = elf_header.pt2.ph_count();
        let ph_offset = elf_header.pt2.ph_offset() as usize;
        let ph_entry_size = elf_header.pt2.ph_entry_size() as usize;
        let mut phdr = 0usize;
        let mut tls_vaddr = 0usize;
        let mut tls_filesz = 0usize;
        let mut tls_memsz = 0usize;
        let mut tls_align = 1usize;
        let mut max_end_vpn = VirtPageNum(0);
        for i in 0..ph_count {
            let ph = elf.program_header(i).unwrap();
            let ph_type = ph.get_type().unwrap();
            if ph_type == xmas_elf::program::Type::Tls {
                tls_vaddr = load_bias + ph.virtual_addr() as usize;
                tls_filesz = ph.file_size() as usize;
                tls_memsz = ph.mem_size() as usize;
                tls_align = ph.align() as usize;
            }
            if ph_type == xmas_elf::program::Type::Load {
                let file_start = ph.offset() as usize;
                let file_end = file_start + ph.file_size() as usize;
                if phdr == 0 && ph_offset >= file_start && ph_offset < file_end {
                    phdr = load_bias + ph.virtual_addr() as usize + (ph_offset - file_start);
                }
                let start_va: VirtAddr = (load_bias + ph.virtual_addr() as usize).into();
                let end_va: VirtAddr =
                    (load_bias + (ph.virtual_addr() + ph.mem_size()) as usize).into();
                let mut map_perm = MapPermission::U;
                let ph_flags = ph.flags();
                if ph_flags.is_read() {
                    map_perm |= MapPermission::R;
                }
                if ph_flags.is_write() {
                    map_perm |= MapPermission::W;
                }
                if ph_flags.is_execute() {
                    map_perm |= MapPermission::X;
                }
                let map_area = MapArea::new(start_va, end_va, MapType::Framed, map_perm);
                let end_vpn = map_area.vpn_range.get_end();
                if end_vpn > max_end_vpn {
                    max_end_vpn = end_vpn;
                }
                memory_set.push(map_area, None);
                let area = memory_set.areas.last_mut().unwrap();
                area.copy_data_with_offset(
                    &mut memory_set.page_table,
                    start_va.page_offset(),
                    &elf.input[ph.offset() as usize..(ph.offset() + ph.file_size()) as usize],
                );
                if ph_flags.is_execute() {
                    let mut exec_pages = alloc::vec::Vec::new();
                    for vpn in area.vpn_range {
                        if let Some(pte) = memory_set.page_table.translate(vpn) {
                            exec_pages.push(pte.ppn().get_bytes_array());
                        }
                    }
                    crate::arch::patch_user_exec_pages(&mut exec_pages);
                }
            }
        }
        (
            phdr,
            ph_entry_size,
            ph_count as usize,
            tls_vaddr,
            tls_filesz,
            tls_memsz,
            tls_align,
            usize::from(VirtAddr::from(max_end_vpn)),
        )
    }

    /// Include sections in elf and trampoline and TrapContext and user stack,
    /// also returns user_sp_base and entry point.
    pub fn from_elf(elf_data: &[u8]) -> (Self, usize, ElfInfo) {
        let mut memory_set = Self::new_bare();
        memory_set.map_trampoline();
        let elf = xmas_elf::ElfFile::new(elf_data).unwrap();
        let elf_header = elf.header;
        let magic = elf_header.pt1.magic;
        assert_eq!(magic, [0x7f, 0x45, 0x4c, 0x46], "invalid elf!");
        let (
            phdr,
            ph_entry_size,
            ph_count,
            tls_vaddr,
            tls_filesz,
            tls_memsz,
            tls_align,
            max_end_va,
        ) = Self::map_elf_loads(&mut memory_set, &elf, 0);
        Self::finish_elf_load(
            memory_set,
            elf.header.pt2.entry_point() as usize,
            elf.header.pt2.entry_point() as usize,
            phdr,
            ph_entry_size,
            ph_count,
            0,
            tls_vaddr,
            tls_filesz,
            tls_memsz,
            tls_align,
            max_end_va,
        )
    }

    /// Load an ELF together with its PT_INTERP dynamic loader.
    pub fn from_elf_with_interp(elf_data: &[u8], interp_data: &[u8]) -> (Self, usize, ElfInfo) {
        const INTERP_BASE: usize = 0x4000_0000;
        let mut memory_set = Self::new_bare();
        memory_set.map_trampoline();
        let elf = xmas_elf::ElfFile::new(elf_data).unwrap();
        let interp = xmas_elf::ElfFile::new(interp_data).unwrap();
        assert_eq!(
            elf.header.pt1.magic,
            [0x7f, 0x45, 0x4c, 0x46],
            "invalid elf!"
        );
        assert_eq!(
            interp.header.pt1.magic,
            [0x7f, 0x45, 0x4c, 0x46],
            "invalid interpreter elf!"
        );
        let (
            phdr,
            ph_entry_size,
            ph_count,
            tls_vaddr,
            tls_filesz,
            tls_memsz,
            tls_align,
            app_end_va,
        ) = Self::map_elf_loads(&mut memory_set, &elf, 0);
        let (_, _, _, _, _, _, _, interp_end_va) =
            Self::map_elf_loads(&mut memory_set, &interp, INTERP_BASE);
        Self::finish_elf_load(
            memory_set,
            INTERP_BASE + interp.header.pt2.entry_point() as usize,
            elf.header.pt2.entry_point() as usize,
            phdr,
            ph_entry_size,
            ph_count,
            INTERP_BASE,
            tls_vaddr,
            tls_filesz,
            tls_memsz,
            tls_align,
            app_end_va.max(interp_end_va),
        )
    }

    fn finish_elf_load(
        mut memory_set: Self,
        entry: usize,
        at_entry: usize,
        phdr: usize,
        ph_entry_size: usize,
        ph_count: usize,
        at_base: usize,
        tls_vaddr: usize,
        tls_filesz: usize,
        tls_memsz: usize,
        tls_align: usize,
        max_end_va: usize,
    ) -> (Self, usize, ElfInfo) {
        let heap_bottom: usize = max_end_va;
        let mut user_stack_base: usize = heap_bottom + 0x0100_0000;
        let mut tls_base = 0usize;
        if tls_memsz != 0 {
            tls_base = user_stack_base;
            let tls_len = (0x1000usize).max(0x800 + tls_memsz + 256);
            let tls_len = (tls_len + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
            memory_set.insert_framed_area(
                tls_base.into(),
                (tls_base + tls_len).into(),
                MapPermission::R | MapPermission::W | MapPermission::U,
            );
            user_stack_base = tls_base + tls_len + PAGE_SIZE;
        }
        memory_set.map_user_kernel_mappings();
        (
            memory_set,
            user_stack_base,
            ElfInfo {
                entry,
                at_entry,
                phdr,
                phent: ph_entry_size,
                phnum: ph_count,
                at_base,
                tls_vaddr,
                tls_filesz,
                tls_memsz,
                tls_align,
                tls_base,
                heap_bottom,
            },
        )
    }

    /// Create a new address space by copying user mappings from an existing process.
    pub fn from_existed_user(user_space: &Self) -> Self {
        let mut memory_set = Self::new_bare();
        memory_set.map_trampoline();
        memory_set.map_user_kernel_mappings();
        for area in user_space.areas.iter() {
            if area.shared {
                let mut new_area = MapArea::from_another(area);
                let flags = PTEFlags::from_bits(area.map_perm.bits()).unwrap();
                for vpn in area.vpn_range {
                    let frame = Arc::clone(area.data_frames.get(&vpn).unwrap());
                    memory_set.page_table.map(vpn, frame.ppn, flags);
                    new_area.data_frames.insert(vpn, frame);
                }
                memory_set.areas.push(new_area);
            } else if area.map_type == MapType::Framed {
                let mut new_area = MapArea::from_another(area);
                let flags = PTEFlags::from_bits(area.map_perm.bits()).unwrap();
                for vpn in area.vpn_range {
                    if let Some(src_pte) = user_space.translate(vpn) {
                        let Some(frame) = frame_alloc() else {
                            continue;
                        };
                        let frame = Arc::new(frame);
                        memory_set.page_table.map(vpn, frame.ppn, flags);
                        frame
                            .ppn
                            .get_bytes_array()
                            .copy_from_slice(src_pte.ppn().get_bytes_array());
                        new_area.data_frames.insert(vpn, frame);
                    }
                }
                memory_set.areas.push(new_area);
            } else {
                let new_area = MapArea::from_another(area);
                memory_set.push(new_area, None);
            }
        }
        memory_set
    }

    /// Change page table by writing satp CSR Register.
    pub fn activate(&self) {
        paging::activate_token(self.page_table.token());
    }

    /// Return whether any existing user area or reserved kernel VA window
    /// overlaps the virtual range.
    pub fn range_overlaps(&self, start_va: VirtAddr, end_va: VirtAddr) -> bool {
        if paging::overlaps_reserved_kernel_va(start_va.0, end_va.0) {
            return true;
        }
        let start_vpn = start_va.floor();
        let end_vpn = end_va.ceil();
        self.areas.iter().any(|area| {
            let area_start = area.vpn_range.get_start();
            let area_end = area.vpn_range.get_end();
            start_vpn < area_end && end_vpn > area_start
        })
    }

    /// Remove user mappings that overlap the virtual range.
    pub fn remove_overlapping_area(&mut self, start_va: VirtAddr, end_va: VirtAddr) {
        let start_vpn = start_va.floor();
        let end_vpn = end_va.ceil();
        let mut idx = 0usize;
        while idx < self.areas.len() {
            let area_start = self.areas[idx].vpn_range.get_start();
            let area_end = self.areas[idx].vpn_range.get_end();
            if start_vpn >= area_end || end_vpn <= area_start {
                idx += 1;
                continue;
            }
            let old_area = self.areas.remove(idx);
            for vpn in VPNRange::new(start_vpn.max(area_start), end_vpn.min(area_end)) {
                if self.page_table.translate(vpn).is_some() {
                    self.page_table.unmap(vpn);
                }
            }
            if area_start < start_vpn {
                let mut left = MapArea::from_another(&old_area);
                left.vpn_range = VPNRange::new(area_start, start_vpn);
                left.data_frames = old_area
                    .data_frames
                    .iter()
                    .filter_map(|(vpn, frame)| {
                        if *vpn < start_vpn {
                            Some((*vpn, Arc::clone(frame)))
                        } else {
                            None
                        }
                    })
                    .collect();
                self.areas.insert(idx, left);
                idx += 1;
            }
            if end_vpn < area_end {
                let mut right = MapArea::from_another(&old_area);
                right.vpn_range = VPNRange::new(end_vpn, area_end);
                right.data_frames = old_area
                    .data_frames
                    .iter()
                    .filter_map(|(vpn, frame)| {
                        if *vpn >= end_vpn {
                            Some((*vpn, Arc::clone(frame)))
                        } else {
                            None
                        }
                    })
                    .collect();
                self.areas.insert(idx, right);
                idx += 1;
            }
        }
        paging::flush_tlb_all();
    }

    ///Remove all `MapArea`
    pub fn recycle_data_pages(&mut self) {
        self.areas.clear();
    }

    /// shrink the area to new_end
    #[allow(unused)]
    pub fn shrink_to(&mut self, start: VirtAddr, new_end: VirtAddr) -> bool {
        if let Some(area) = self
            .areas
            .iter_mut()
            .find(|area| area.vpn_range.get_start() == start.floor())
        {
            area.shrink_to(&mut self.page_table, new_end.ceil());
            paging::flush_tlb_all();
            true
        } else {
            false
        }
    }

    /// append the area to new_end
    #[allow(unused)]
    pub fn append_to(&mut self, start: VirtAddr, new_end: VirtAddr) -> bool {
        if let Some(area) = self
            .areas
            .iter_mut()
            .find(|area| area.vpn_range.get_start() == start.floor())
        {
            area.append_to(&mut self.page_table, new_end.ceil());
            true
        } else {
            false
        }
    }

    /// Extend a framed area without allocating pages immediately.
    #[allow(unused)]
    pub fn append_lazy_to(&mut self, start: VirtAddr, new_end: VirtAddr) -> bool {
        if let Some(area) = self
            .areas
            .iter_mut()
            .find(|area| area.vpn_range.get_start() == start.floor())
        {
            let end = new_end.ceil();
            if end > area.vpn_range.get_end() {
                area.vpn_range = VPNRange::new(area.vpn_range.get_start(), end);
            }
            true
        } else {
            false
        }
    }

    /// Extend the user program break lazily over `[old_brk, new_brk)` without
    /// disturbing earlier mappings (such as musl `PROT_NONE` guard pages at
    /// `heap_bottom`).
    pub fn extend_brk_lazy(
        &mut self,
        heap_bottom: VirtAddr,
        old_brk: VirtAddr,
        new_brk: VirtAddr,
    ) -> bool {
        let old_end = old_brk.ceil();
        let new_end = new_brk.ceil();
        if new_end <= old_end {
            return true;
        }
        if self.range_overlaps(old_end.into(), new_end.into()) {
            return false;
        }
        let heap_perm = MapPermission::R | MapPermission::W | MapPermission::U;
        let bottom_vpn = heap_bottom.floor();
        if let Some(area) = self.areas.iter_mut().find(|area| {
            area.map_type == MapType::Framed
                && !area.shared
                && area.map_perm == heap_perm
                && area.vpn_range.get_start() >= bottom_vpn
                && area.vpn_range.get_end() == old_end
        }) {
            area.vpn_range = VPNRange::new(area.vpn_range.get_start(), new_end);
        } else {
            self.insert_lazy_mmap_area(old_end.into(), new_end.into(), heap_perm);
        }
        true
    }
}

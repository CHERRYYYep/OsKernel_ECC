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
#[derive(Clone, Copy, Debug)]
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
    /// Fallibly insert and map a framed user area, returning `false` on OOM or
    /// mapping conflict without leaving partial mappings behind.
    pub fn try_insert_framed_area(
        &mut self,
        start_va: VirtAddr,
        end_va: VirtAddr,
        permission: MapPermission,
    ) -> bool {
        let mut map_area = MapArea::new(start_va, end_va, MapType::Framed, permission);
        for vpn in map_area.vpn_range {
            if !map_area.map_one_checked(&mut self.page_table, vpn) {
                let mapped_vpns: alloc::vec::Vec<VirtPageNum> =
                    map_area.data_frames.keys().copied().collect();
                for mapped_vpn in mapped_vpns {
                    map_area.unmap_one(&mut self.page_table, mapped_vpn);
                }
                return false;
            }
        }
        self.areas.push(map_area);
        true
    }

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
        let pte_flags = PTEFlags::from_bits(u16::from(permission.bits())).unwrap();
        let mut run_start: Option<VirtPageNum> = None;
        let start_vpn = start_va.floor();
        let end_vpn = end_va.ceil();
        for vpn in VPNRange::new(start_vpn, end_vpn) {
            if let Some(pte) = self.translate(vpn) {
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
                if permission.contains(MapPermission::W) && pte.is_cow() {
                    let _ = self.handle_cow_page_fault(vpn.into());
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
        let pte_flags = PTEFlags::from_bits(u16::from(permission.bits())).unwrap();
        let start_vpn = start_va.floor();
        let end_vpn = end_va.ceil();
        for area in self.areas.iter_mut() {
            let area_start = area.vpn_range.get_start();
            let area_end = area.vpn_range.get_end();
            if start_vpn < area_end && end_vpn > area_start {
                area.map_perm |= permission;
            }
        }
        for vpn in VPNRange::new(start_vpn, end_vpn) {
            if permission.contains(MapPermission::W)
                && self
                    .page_table
                    .translate(vpn)
                    .map_or(false, |pte| pte.is_cow())
            {
                let _ = self.handle_cow_page_fault(vpn.into());
            }
            self.page_table.add_flags(vpn, pte_flags);
        }
        paging::flush_tlb_all();
    }

    /// Resolve a Copy-on-Write store fault on `fault_va`.
    ///
    /// - Fast path (`Arc::strong_count == 1`): restore `W` and clear `COW` in-place
    ///   without allocating or copying a physical frame.
    /// - Slow path (`Arc::strong_count > 1`): allocate a fresh frame, copy 4 KiB,
    ///   remap the PTE writable without `COW`, and release the shared `Arc`.
    pub fn handle_cow_page_fault(&mut self, fault_va: VirtAddr) -> bool {
        let vpn = fault_va.floor();
        let Some(pte) = self.page_table.translate(vpn) else {
            return false;
        };
        let flags = pte.flags();
        if !flags.contains(PTEFlags::U) || !flags.contains(PTEFlags::COW) {
            return false;
        }
        let Some(area) = self
            .areas
            .iter_mut()
            .find(|area| area.contains(vpn) && area.data_frames.contains_key(&vpn))
        else {
            return false;
        };
        if area.map_type != MapType::Framed
            || area.shared
            || !area.map_perm.contains(MapPermission::W)
        {
            return false;
        }
        let Some(old_frame) = area.data_frames.get(&vpn) else {
            return false;
        };
        let new_flags = (flags & !PTEFlags::COW) | PTEFlags::W;
        if Arc::strong_count(old_frame) == 1 {
            let ppn = old_frame.ppn;
            if !self.page_table.remap_in_place(vpn, ppn, new_flags) {
                return false;
            }
            paging::flush_tlb_all();
            return true;
        }
        let Some(new_frame) = frame_alloc() else {
            return false;
        };
        new_frame
            .ppn
            .get_bytes_array()
            .copy_from_slice(old_frame.ppn.get_bytes_array());
        let new_ppn = new_frame.ppn;
        if !self.page_table.remap_in_place(vpn, new_ppn, new_flags) {
            return false;
        }
        area.data_frames.insert(vpn, Arc::new(new_frame));
        if new_flags.contains(PTEFlags::X) {
            crate::arch::sync_exec_code();
        }
        paging::flush_tlb_all();
        true
    }

    /// Handle a user-mode page fault (Copy-on-Write store or lazy anonymous mmap).
    pub fn handle_user_page_fault(
        &mut self,
        fault_va: VirtAddr,
        store: bool,
        instruction: bool,
    ) -> bool {
        if store && self.handle_cow_page_fault(fault_va) {
            return true;
        }
        self.handle_lazy_page_fault(fault_va, store, instruction)
    }

    /// Ensure every page in `[start, start + len)` is mapped and writable by
    /// user space, materializing lazy anonymous pages and breaking Copy-on-Write
    /// pages before kernel syscalls write through the kernel direct map.
    pub fn ensure_user_range_writable(&mut self, start: usize, len: usize) -> bool {
        if len == 0 {
            return true;
        }
        if start == 0 {
            return false;
        }
        let Some(end_inclusive) = start.checked_add(len - 1) else {
            return false;
        };
        let Some(end_exclusive) = end_inclusive.checked_add(1) else {
            return false;
        };
        if paging::overlaps_reserved_kernel_va(start, end_exclusive) {
            return false;
        }
        let start_vpn = VirtAddr::from(start).floor();
        let end_vpn = VirtAddr::from(end_exclusive).ceil();
        for vpn in VPNRange::new(start_vpn, end_vpn) {
            let va = VirtAddr::from(vpn);
            match self.page_table.translate(vpn) {
                Some(pte) if pte.flags().contains(PTEFlags::U) && pte.writable() => {}
                Some(pte) if pte.flags().contains(PTEFlags::U) && pte.is_cow() => {
                    if !self.handle_cow_page_fault(va) {
                        return false;
                    }
                }
                None => {
                    if !self.handle_lazy_page_fault(va, true, false) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        true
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
        let pte_flags = PTEFlags::from_bits(u16::from(permission.bits())).unwrap();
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

    fn map_validated_elf_image(
        memory_set: &mut Self,
        image_plan: &crate::task::elf_loader::ElfImagePlan,
        image_bytes: &[u8],
    ) -> Result<(), crate::task::elf_loader::ElfLoadError> {
        use crate::task::elf_loader::ElfLoadError;
        use super::StepByOne;

        for seg in &image_plan.segments {
            let start_va = VirtAddr::from(seg.start_va);
            let end_va = VirtAddr::from(seg.end_va);
            let start_vpn = start_va.floor();
            let end_vpn = end_va.ceil();
            let pte_flags = PTEFlags::from_bits(u16::from(seg.perm.bits()))
                .ok_or(ElfLoadError::InvalidFormat)?;

            let mut run_start: Option<VirtPageNum> = None;
            for vpn in VPNRange::new(start_vpn, end_vpn) {
                if memory_set.page_table.translate(vpn).is_some() {
                    if let Some(run) = run_start.take() {
                        if !memory_set.try_insert_framed_area(run.into(), vpn.into(), seg.perm) {
                            return Err(ElfLoadError::OutOfMemory);
                        }
                    }
                    // Adjacent PT_LOAD segments (e.g. --nmagic) may legitimately share a
                    // 4 KiB boundary page: widen both PTE and owning MapArea permissions.
                    memory_set.page_table.add_flags(vpn, pte_flags);
                    for area in memory_set.areas.iter_mut() {
                        if area.contains(vpn) {
                            area.map_perm |= seg.perm;
                        }
                    }
                } else if run_start.is_none() {
                    run_start = Some(vpn);
                }
            }
            if let Some(run) = run_start {
                if !memory_set.try_insert_framed_area(run.into(), end_vpn.into(), seg.perm) {
                    return Err(ElfLoadError::OutOfMemory);
                }
            }

            let src = image_bytes
                .get(seg.file_start..seg.file_end)
                .ok_or(ElfLoadError::InvalidFormat)?;
            if !src.is_empty() {
                let mut copied = 0usize;
                let mut current_vpn = start_vpn;
                let mut page_offset = start_va.page_offset();
                while copied < src.len() {
                    let copy_len = (PAGE_SIZE - page_offset).min(src.len() - copied);
                    let pte = memory_set
                        .page_table
                        .translate(current_vpn)
                        .ok_or(ElfLoadError::InvalidFormat)?;
                    let dst = &mut pte.ppn().get_bytes_array()[page_offset..page_offset + copy_len];
                    dst.copy_from_slice(&src[copied..copied + copy_len]);
                    copied += copy_len;
                    current_vpn.step();
                    page_offset = 0;
                }
            }

            if seg.executable {
                let mut exec_pages = alloc::vec::Vec::new();
                for vpn in VPNRange::new(start_vpn, end_vpn) {
                    if let Some(pte) = memory_set.page_table.translate(vpn) {
                        exec_pages.push(pte.ppn().get_bytes_array());
                    }
                }
                crate::arch::patch_user_exec_pages(&mut exec_pages);
            }
        }
        Ok(())
    }

    /// Build a fresh user address space from a pre-validated [`LoadedElf`].
    ///
    /// Performs zero panicking `.unwrap()` calls on ELF content or page
    /// allocation, merges permissions on boundary-shared `PT_LOAD` pages, and
    /// returns `Err(ElfLoadError::OutOfMemory)` if physical frames run out.
    pub fn try_from_loaded_elf(
        loaded: &crate::task::elf_loader::LoadedElf,
    ) -> Result<(Self, usize, ElfInfo), crate::task::elf_loader::ElfLoadError> {
        use crate::task::elf_loader::{ElfInterp, ElfLoadError};

        let mut memory_set = Self::try_new_bare().ok_or(ElfLoadError::OutOfMemory)?;
        if !memory_set.try_map_trampoline() {
            return Err(ElfLoadError::OutOfMemory);
        }

        Self::map_validated_elf_image(
            &mut memory_set,
            &loaded.plan.app,
            loaded.image.as_slice(),
        )?;

        if let (Some(interp_plan), ElfInterp::Loaded(interp_image)) =
            (&loaded.plan.interp, &loaded.interp)
        {
            Self::map_validated_elf_image(
                &mut memory_set,
                interp_plan,
                interp_image.as_slice(),
            )?;
        }

        if let Some((tls_base, tls_end)) = loaded.plan.tls_region {
            if !memory_set.try_insert_framed_area(
                tls_base.into(),
                tls_end.into(),
                MapPermission::R | MapPermission::W | MapPermission::U,
            ) {
                return Err(ElfLoadError::OutOfMemory);
            }
        }

        memory_set.map_user_kernel_mappings();
        Ok((memory_set, loaded.plan.user_stack_base, loaded.plan.info))
    }

    /// Create a new address space by sharing user mappings from an existing
    /// process using Copy-on-Write for private writable user pages.
    ///
    /// - Kernel-private per-task frames (without `MapPermission::U`, e.g.
    ///   `TrapContext`) are eagerly copied so child mutations cannot affect the
    ///   parent.
    /// - `MAP_SHARED` areas (`area.shared == true`) keep shared writable frames.
    /// - Read-only user pages (`.text`, `.rodata`) share `Arc<FrameTracker>`
    ///   directly with zero copies.
    /// - Private writable user pages downgrade both parent and child PTEs to
    ///   `W = 0, COW = 1` and flush the parent's TLB before returning.
    pub fn from_existed_user(user_space: &mut Self) -> Self {
        let mut memory_set = Self::new_bare();
        memory_set.map_trampoline();
        memory_set.map_user_kernel_mappings();
        let mut parent_tlb_dirty = false;
        for area in user_space.areas.iter() {
            if area.shared {
                let mut new_area = MapArea::from_another(area);
                let flags = PTEFlags::from_bits(u16::from(area.map_perm.bits())).unwrap();
                for vpn in area.vpn_range {
                    if let Some(frame) = area.data_frames.get(&vpn) {
                        let frame = Arc::clone(frame);
                        memory_set.page_table.map(vpn, frame.ppn, flags);
                        new_area.data_frames.insert(vpn, frame);
                    }
                }
                memory_set.areas.push(new_area);
            } else if area.map_type == MapType::Framed {
                let mut new_area = MapArea::from_another(area);
                if !area.map_perm.contains(MapPermission::U) {
                    let flags = PTEFlags::from_bits(u16::from(area.map_perm.bits())).unwrap();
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
                } else {
                    for vpn in area.vpn_range {
                        let Some(src_pte) = user_space.translate(vpn) else {
                            continue;
                        };
                        let Some(src_frame) = area.data_frames.get(&vpn) else {
                            continue;
                        };
                        let src_flags = src_pte.flags();
                        let needs_cow = area.map_perm.contains(MapPermission::W)
                            && (src_flags.contains(PTEFlags::W)
                                || src_flags.contains(PTEFlags::COW));
                        let shared_flags = if needs_cow {
                            (src_flags & !PTEFlags::W) | PTEFlags::COW
                        } else {
                            src_flags & !PTEFlags::COW
                        };
                        if needs_cow && src_flags.contains(PTEFlags::W) {
                            user_space
                                .page_table
                                .remap_in_place(vpn, src_frame.ppn, shared_flags);
                            parent_tlb_dirty = true;
                        }
                        let frame = Arc::clone(src_frame);
                        memory_set.page_table.map(vpn, frame.ppn, shared_flags);
                        new_area.data_frames.insert(vpn, frame);
                    }
                }
                memory_set.areas.push(new_area);
            } else {
                let new_area = MapArea::from_another(area);
                memory_set.push(new_area, None);
            }
        }
        if parent_tlb_dirty {
            // Higher-half kernels do not switch page tables on fork return;
            // flush parent TLB immediately so stale writable entries cannot
            // bypass Copy-on-Write protection.
            paging::flush_tlb_all();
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

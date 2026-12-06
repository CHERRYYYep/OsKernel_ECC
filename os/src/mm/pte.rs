//! Pure page-table entry value helpers.

use super::PhysPageNum;
use crate::arch::paging;
use bitflags::*;

bitflags! {
    /// Generic page table entry flags used by the memory manager.
    pub struct PTEFlags: u16 {
        /// Entry is valid.
        const V = 1 << 0;
        /// Mapping is readable.
        const R = 1 << 1;
        /// Mapping is writable.
        const W = 1 << 2;
        /// Mapping is executable.
        const X = 1 << 3;
        /// Mapping is user accessible.
        const U = 1 << 4;
        /// Mapping is global.
        const G = 1 << 5;
        /// Mapping has been accessed.
        const A = 1 << 6;
        /// Mapping is dirty.
        const D = 1 << 7;
        /// Software-managed Copy-on-Write marker (cleared when write access is materialized).
        const COW = 1 << 8;
    }
}

#[derive(Copy, Clone)]
#[repr(C)]
/// Page table entry structure.
pub struct PageTableEntry {
    /// Raw bits of page table entry.
    pub bits: usize,
}

impl PageTableEntry {
    /// Create a new page table entry.
    pub fn new(ppn: PhysPageNum, flags: PTEFlags) -> Self {
        PageTableEntry {
            bits: paging::pte_bits(ppn.0, flags.bits as usize),
        }
    }

    /// Create an empty page table entry.
    pub fn empty() -> Self {
        PageTableEntry { bits: 0 }
    }

    /// Get the physical page number from the page table entry.
    pub fn ppn(&self) -> PhysPageNum {
        paging::pte_ppn(self.bits).into()
    }

    /// Get the generic flags from the page table entry.
    pub fn flags(&self) -> PTEFlags {
        PTEFlags::from_bits(paging::pte_flags(self.bits)).unwrap()
    }

    /// Is the page pointed by this page table entry valid?
    pub fn is_valid(&self) -> bool {
        (self.flags() & PTEFlags::V) != PTEFlags::empty()
    }

    /// Is the page pointed by this page table entry readable?
    pub fn readable(&self) -> bool {
        (self.flags() & PTEFlags::R) != PTEFlags::empty()
    }

    /// Is the page pointed by this page table entry writable?
    pub fn writable(&self) -> bool {
        (self.flags() & PTEFlags::W) != PTEFlags::empty()
    }

    /// Is the page pointed by this page table entry executable?
    pub fn executable(&self) -> bool {
        (self.flags() & PTEFlags::X) != PTEFlags::empty()
    }

    /// Is the page marked for Copy-on-Write?
    pub fn is_cow(&self) -> bool {
        (self.flags() & PTEFlags::COW) != PTEFlags::empty()
    }
}

//! User address-space helpers built on top of [`PageTable`].

use super::{
    PTEFlags, PageTable, PageTableEntry, PhysAddr, PhysPageNum, StepByOne, VirtAddr, VirtPageNum,
};
use crate::arch::paging;
use alloc::string::String;
use alloc::vec::Vec;

impl PageTable {
    /// Temporarily used to get arguments from user space.
    pub fn from_token(satp: usize) -> Self {
        Self {
            root_ppn: PhysPageNum::from(paging::token_ppn(satp)),
            frames: Vec::new(),
        }
    }

    /// Update an existing valid PTE in-place with a new physical page number
    /// and flags.
    pub fn remap_in_place(&mut self, vpn: VirtPageNum, ppn: PhysPageNum, flags: PTEFlags) -> bool {
        if let Some(pte) = self.find_pte(vpn) {
            if pte.is_valid() {
                *pte = PageTableEntry::new(ppn, flags | PTEFlags::V);
                return true;
            }
        }
        false
    }

    /// Add permissions to an existing user mapping.
    ///
    /// Kernel-only PTEs (without `PTEFlags::U`) are never modified, which
    /// protects shared kernel subtrees against user `mprotect` requests.
    pub fn add_flags(&mut self, vpn: VirtPageNum, flags: PTEFlags) {
        if let Some(pte) = self.find_pte(vpn) {
            if pte.is_valid() && pte.flags().contains(PTEFlags::U) {
                *pte = PageTableEntry::new(pte.ppn(), pte.flags() | flags | PTEFlags::V);
            }
        }
    }

    /// get the physical address from the virtual address
    pub fn translate_va(&self, va: VirtAddr) -> Option<PhysAddr> {
        self.translate(va.clone().floor()).map(|pte| {
            let aligned_pa: PhysAddr = pte.ppn().into();
            let offset = va.page_offset();
            let aligned_pa_usize: usize = aligned_pa.into();
            (aligned_pa_usize + offset).into()
        })
    }
}

/// Ensure every user page in `[ptr, ptr + len)` for `token` is mapped and
/// writable, resolving Copy-on-Write or lazy anonymous pages if needed.
///
/// Fast path: when every page is already mapped with `U | W`, this performs a
/// pure page-table walk without borrowing `current_process()`.
pub fn ensure_current_user_range_writable(token: usize, ptr: usize, len: usize) -> bool {
    if len == 0 {
        return true;
    }
    if ptr == 0 {
        return false;
    }
    let Some(end_inclusive) = ptr.checked_add(len - 1) else {
        return false;
    };
    let page_table = PageTable::from_token(token);
    let mut needs_fault = false;
    let mut addr = ptr;
    loop {
        let vpn = VirtAddr::from(addr).floor();
        match page_table.translate(vpn) {
            Some(pte) if pte.flags().contains(PTEFlags::U) && pte.writable() => {}
            Some(pte) if pte.flags().contains(PTEFlags::U) && pte.is_cow() => {
                needs_fault = true;
                break;
            }
            None => {
                needs_fault = true;
                break;
            }
            _ => return false,
        }
        if addr / crate::config::PAGE_SIZE == end_inclusive / crate::config::PAGE_SIZE {
            break;
        }
        addr = (addr / crate::config::PAGE_SIZE + 1) * crate::config::PAGE_SIZE;
    }
    if !needs_fault {
        return true;
    }
    let Some(task) = crate::task::current_task() else {
        return false;
    };
    let Some(process) = task.process.upgrade() else {
        return false;
    };
    let mut inner = process.inner_exclusive_access();
    if inner.memory_set.token() != token {
        return false;
    }
    inner.memory_set.ensure_user_range_writable(ptr, len)
}

/// Create mutable `Vec<u8>` slice in kernel space from ptr in other address space. NOTICE: the content pointed to by the pointer `ptr` can cross physical pages.
pub fn translated_byte_buffer(token: usize, ptr: *const u8, len: usize) -> Vec<&'static mut [u8]> {
    let page_table = PageTable::from_token(token);
    let mut start = ptr as usize;
    let end = start + len;
    let mut v = Vec::new();
    while start < end {
        let start_va = VirtAddr::from(start);
        let mut vpn = start_va.floor();
        let Some(pte) = page_table.translate(vpn) else {
            break;
        };
        let ppn = pte.ppn();
        vpn.step();
        let mut end_va: VirtAddr = vpn.into();
        end_va = end_va.min(VirtAddr::from(end));
        if end_va.page_offset() == 0 {
            v.push(&mut ppn.get_bytes_array()[start_va.page_offset()..]);
        } else {
            v.push(&mut ppn.get_bytes_array()[start_va.page_offset()..end_va.page_offset()]);
        }
        start = end_va.into();
    }
    v
}

/// Translate a user buffer intended for kernel writes (`copy_to_user`),
/// breaking Copy-on-Write or materializing lazy anonymous pages first.
pub fn translated_writable_byte_buffer(
    token: usize,
    ptr: *mut u8,
    len: usize,
) -> Vec<&'static mut [u8]> {
    let _ = ensure_current_user_range_writable(token, ptr as usize, len);
    translated_byte_buffer(token, ptr as *const u8, len)
}

/// Create String in kernel address space from u8 Array(end with 0) in other address space
pub fn translated_str(token: usize, ptr: *const u8) -> String {
    let page_table = PageTable::from_token(token);
    let mut string = String::new();
    let mut va = ptr as usize;
    for _ in 0..4096 {
        let Some(pa) = page_table.translate_va(VirtAddr::from(va)) else {
            break;
        };
        let ch: u8 = *(pa.get_mut());
        if ch == 0 {
            break;
        }
        string.push(ch as char);
        va += 1;
    }
    string
}

/// translate a pointer `ptr` in other address space to a immutable u8 slice in kernel address space. NOTICE: the content pointed to by the pointer `ptr` cannot cross physical pages, otherwise translated_byte_buffer should be used.
pub fn translated_ref<T>(token: usize, ptr: *const T) -> &'static T {
    let page_table = PageTable::from_token(token);
    page_table
        .translate_va(VirtAddr::from(ptr as usize))
        .unwrap()
        .get_ref()
}

/// translate a pointer `ptr` in other address space to a mutable reference in kernel space, breaking COW if needed. NOTICE: the content pointed to by the pointer `ptr` cannot cross physical pages, otherwise translated_writable_byte_buffer should be used.
pub fn translated_refmut<T>(token: usize, ptr: *mut T) -> &'static mut T {
    let va = ptr as usize;
    let _ = ensure_current_user_range_writable(token, va, core::mem::size_of::<T>());
    let page_table = PageTable::from_token(token);
    page_table
        .translate_va(VirtAddr::from(va))
        .unwrap()
        .get_mut()
}

/// An abstraction over a buffer passed from user space to kernel space
pub struct UserBuffer {
    /// A list of buffers
    pub buffers: Vec<&'static mut [u8]>,
}

impl UserBuffer {
    /// Constuct UserBuffer
    pub fn new(buffers: Vec<&'static mut [u8]>) -> Self {
        Self { buffers }
    }

    /// Get the length of the buffer
    pub fn len(&self) -> usize {
        let mut total: usize = 0;
        for b in self.buffers.iter() {
            total += b.len();
        }
        total
    }
}

impl IntoIterator for UserBuffer {
    type Item = *mut u8;
    type IntoIter = UserBufferIterator;

    fn into_iter(self) -> Self::IntoIter {
        UserBufferIterator {
            buffers: self.buffers,
            current_buffer: 0,
            current_idx: 0,
        }
    }
}

/// An iterator over a UserBuffer
pub struct UserBufferIterator {
    buffers: Vec<&'static mut [u8]>,
    current_buffer: usize,
    current_idx: usize,
}

impl Iterator for UserBufferIterator {
    type Item = *mut u8;

    fn next(&mut self) -> Option<Self::Item> {
        if self.current_buffer >= self.buffers.len() {
            None
        } else {
            let r = &mut self.buffers[self.current_buffer][self.current_idx] as *mut _;
            if self.current_idx + 1 == self.buffers[self.current_buffer].len() {
                self.current_idx = 0;
                self.current_buffer += 1;
            } else {
                self.current_idx += 1;
            }
            Some(r)
        }
    }
}

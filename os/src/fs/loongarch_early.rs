//! LoongArch64 early read-only file support backed by the PCI ext4 reader.

use super::File;
use crate::arch::pci;
use crate::mm::UserBuffer;
use crate::sync::UPSafeCell;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// A read-only regular file loaded from the LoongArch64 test image.
pub struct EarlyReadonlyFile {
    path: String,
    data: Vec<u8>,
    offset: UPSafeCell<usize>,
}

impl EarlyReadonlyFile {
    fn new(path: String, data: Vec<u8>) -> Self {
        Self {
            path,
            data,
            // SAFETY: the kernel runs this early LoongArch file object behind
            // existing single-core task scheduling; all offset access goes
            // through `exclusive_access`.
            offset: unsafe { UPSafeCell::new(0) },
        }
    }
}

impl File for EarlyReadonlyFile {
    fn readable(&self) -> bool {
        true
    }

    fn writable(&self) -> bool {
        false
    }

    fn read(&self, user_buf: UserBuffer) -> usize {
        let mut offset = self.offset.exclusive_access();
        let available = self.data.len().saturating_sub(*offset);
        let read_len = available.min(user_buf.len());
        for (index, byte_ref) in user_buf.into_iter().take(read_len).enumerate() {
            unsafe {
                // SAFETY: `byte_ref` is produced by `UserBuffer` from a
                // translated user buffer and is valid for one-byte writes.
                *byte_ref = self.data[*offset + index];
            }
        }
        *offset += read_len;
        read_len
    }

    fn write(&self, _user_buf: UserBuffer) -> usize {
        0
    }

    fn path(&self) -> Option<String> {
        Some(self.path.clone())
    }

    fn size(&self) -> usize {
        self.data.len()
    }

    fn snapshot(&self) -> Vec<u8> {
        self.data.clone()
    }

    fn seek(&self, offset: isize, whence: usize) -> Option<usize> {
        let base = match whence {
            0 => 0isize,
            1 => *self.offset.exclusive_access() as isize,
            2 => self.data.len() as isize,
            _ => return None,
        };
        let next = base.checked_add(offset)?;
        if next < 0 {
            return None;
        }
        let next = next as usize;
        *self.offset.exclusive_access() = next;
        Some(next)
    }
}

/// Open a read-only file from the LoongArch64 test image.
pub fn open_readonly(path: &str) -> Option<EarlyReadonlyFile> {
    let data = pci::read_file(path)?;
    Some(EarlyReadonlyFile::new(path.to_string(), data))
}

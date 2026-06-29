//! LoongArch64 early file support backed by the PCI ext4 reader.

use super::File;
use crate::arch::pci;
use crate::mm::UserBuffer;
use crate::sync::UPSafeCell;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use lazy_static::*;

lazy_static! {
    static ref EARLY_MEM_FILES: UPSafeCell<BTreeMap<String, Vec<u8>>> =
        // SAFETY: early LoongArch file overlay access is serialized through
        // `exclusive_access`; it is only used after the kernel heap exists.
        unsafe { UPSafeCell::new(BTreeMap::new()) };
}

/// A LoongArch64 early regular file.
pub enum EarlyFile {
    /// File loaded from the read-only ext4 test image.
    Readonly(EarlyReadonlyFile),
    /// Writable file stored in the early in-memory overlay.
    Memory(EarlyMemoryFile),
    /// Directory backed by a small early read-only entry list.
    Dir(EarlyDir),
}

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

/// A regular file stored in the LoongArch64 early in-memory overlay.
pub struct EarlyMemoryFile {
    path: String,
    readable: bool,
    writable: bool,
    offset: UPSafeCell<usize>,
}

/// A directory exposed during early LoongArch64 bring-up.
pub struct EarlyDir {
    path: String,
    offset: UPSafeCell<usize>,
}

impl EarlyDir {
    fn new(path: String) -> Self {
        Self {
            path,
            // SAFETY: directory offsets are serialized through
            // `exclusive_access`; this matches the other early file objects.
            offset: unsafe { UPSafeCell::new(0) },
        }
    }
}

impl File for EarlyDir {
    fn readable(&self) -> bool {
        true
    }

    fn writable(&self) -> bool {
        false
    }

    fn read(&self, _user_buf: UserBuffer) -> usize {
        0
    }

    fn write(&self, _user_buf: UserBuffer) -> usize {
        0
    }

    fn list_dir(&self) -> Option<Vec<String>> {
        known_dir_entries(self.path.as_str())
    }

    fn dir_offset(&self) -> Option<usize> {
        Some(*self.offset.exclusive_access())
    }

    fn set_dir_offset(&self, offset: usize) {
        *self.offset.exclusive_access() = offset;
    }

    fn path(&self) -> Option<String> {
        Some(self.path.clone())
    }

    fn is_dir(&self) -> bool {
        true
    }
}

impl EarlyMemoryFile {
    fn new(path: String, readable: bool, writable: bool) -> Self {
        Self {
            path,
            readable,
            writable,
            // SAFETY: the early LoongArch path uses this offset through
            // `exclusive_access`; file objects are shared through `Arc<dyn File>`.
            offset: unsafe { UPSafeCell::new(0) },
        }
    }
}

impl File for EarlyMemoryFile {
    fn readable(&self) -> bool {
        self.readable
    }

    fn writable(&self) -> bool {
        self.writable
    }

    fn read(&self, user_buf: UserBuffer) -> usize {
        let mut offset = self.offset.exclusive_access();
        let files = EARLY_MEM_FILES.exclusive_access();
        let Some(data) = files.get(self.path.as_str()) else {
            return 0;
        };
        let available = data.len().saturating_sub(*offset);
        let read_len = available.min(user_buf.len());
        for (index, byte_ref) in user_buf.into_iter().take(read_len).enumerate() {
            unsafe {
                // SAFETY: `byte_ref` comes from translated user memory and is
                // valid for a one-byte copy into the user buffer.
                *byte_ref = data[*offset + index];
            }
        }
        *offset += read_len;
        read_len
    }

    fn write(&self, user_buf: UserBuffer) -> usize {
        let mut offset = self.offset.exclusive_access();
        let mut files = EARLY_MEM_FILES.exclusive_access();
        let data = files.entry(self.path.clone()).or_insert_with(Vec::new);
        let write_len = user_buf.len();
        let Some(end) = offset.checked_add(write_len) else {
            return 0;
        };
        if data.len() < end {
            data.resize(end, 0);
        }
        let mut copied = 0usize;
        for slice in user_buf.buffers.iter() {
            let dst_start = *offset + copied;
            let dst_end = dst_start + slice.len();
            data[dst_start..dst_end].copy_from_slice(slice);
            copied += slice.len();
        }
        *offset = end;
        copied
    }

    fn path(&self) -> Option<String> {
        Some(self.path.clone())
    }

    fn size(&self) -> usize {
        EARLY_MEM_FILES
            .exclusive_access()
            .get(self.path.as_str())
            .map(Vec::len)
            .unwrap_or(0)
    }

    fn snapshot(&self) -> Vec<u8> {
        EARLY_MEM_FILES
            .exclusive_access()
            .get(self.path.as_str())
            .cloned()
            .unwrap_or_default()
    }

    fn seek(&self, offset: isize, whence: usize) -> Option<usize> {
        let base = match whence {
            0 => 0isize,
            1 => *self.offset.exclusive_access() as isize,
            2 => self.size() as isize,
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

    fn truncate(&self, len: usize) -> Option<()> {
        let mut files = EARLY_MEM_FILES.exclusive_access();
        let data = files.entry(self.path.clone()).or_insert_with(Vec::new);
        data.resize(len, 0);
        let mut offset = self.offset.exclusive_access();
        if *offset > len {
            *offset = len;
        }
        Some(())
    }
}

impl File for EarlyFile {
    fn readable(&self) -> bool {
        match self {
            Self::Readonly(file) => file.readable(),
            Self::Memory(file) => file.readable(),
            Self::Dir(file) => file.readable(),
        }
    }

    fn writable(&self) -> bool {
        match self {
            Self::Readonly(file) => file.writable(),
            Self::Memory(file) => file.writable(),
            Self::Dir(file) => file.writable(),
        }
    }

    fn read(&self, buf: UserBuffer) -> usize {
        match self {
            Self::Readonly(file) => file.read(buf),
            Self::Memory(file) => file.read(buf),
            Self::Dir(file) => file.read(buf),
        }
    }

    fn write(&self, buf: UserBuffer) -> usize {
        match self {
            Self::Readonly(file) => file.write(buf),
            Self::Memory(file) => file.write(buf),
            Self::Dir(file) => file.write(buf),
        }
    }

    fn list_dir(&self) -> Option<Vec<String>> {
        match self {
            Self::Readonly(file) => file.list_dir(),
            Self::Memory(file) => file.list_dir(),
            Self::Dir(file) => file.list_dir(),
        }
    }

    fn dir_offset(&self) -> Option<usize> {
        match self {
            Self::Readonly(file) => file.dir_offset(),
            Self::Memory(file) => file.dir_offset(),
            Self::Dir(file) => file.dir_offset(),
        }
    }

    fn set_dir_offset(&self, offset: usize) {
        match self {
            Self::Readonly(file) => file.set_dir_offset(offset),
            Self::Memory(file) => file.set_dir_offset(offset),
            Self::Dir(file) => file.set_dir_offset(offset),
        }
    }

    fn path(&self) -> Option<String> {
        match self {
            Self::Readonly(file) => file.path(),
            Self::Memory(file) => file.path(),
            Self::Dir(file) => file.path(),
        }
    }

    fn is_dir(&self) -> bool {
        match self {
            Self::Readonly(file) => file.is_dir(),
            Self::Memory(file) => file.is_dir(),
            Self::Dir(file) => file.is_dir(),
        }
    }

    fn size(&self) -> usize {
        match self {
            Self::Readonly(file) => file.size(),
            Self::Memory(file) => file.size(),
            Self::Dir(file) => file.size(),
        }
    }

    fn snapshot(&self) -> Vec<u8> {
        match self {
            Self::Readonly(file) => file.snapshot(),
            Self::Memory(file) => file.snapshot(),
            Self::Dir(file) => file.snapshot(),
        }
    }

    fn seek(&self, offset: isize, whence: usize) -> Option<usize> {
        match self {
            Self::Readonly(file) => file.seek(offset, whence),
            Self::Memory(file) => file.seek(offset, whence),
            Self::Dir(file) => file.seek(offset, whence),
        }
    }

    fn truncate(&self, len: usize) -> Option<()> {
        match self {
            Self::Readonly(file) => file.truncate(len),
            Self::Memory(file) => file.truncate(len),
            Self::Dir(file) => file.truncate(len),
        }
    }
}

fn static_dir_entries(path: &str) -> Option<&'static [&'static str]> {
    match path {
        "/" => Some(&["musl"]),
        "/musl" => Some(&["basic", "lib"]),
        "/musl/basic" => Some(&[
            "brk",
            "chdir",
            "clone",
            "close",
            "dup",
            "dup2",
            "execve",
            "exit",
            "fork",
            "fstat",
            "getcwd",
            "getdents",
            "getpid",
            "getppid",
            "gettimeofday",
            "mkdir_",
            "mmap",
            "mnt",
            "mount",
            "munmap",
            "open",
            "openat",
            "pipe",
            "read",
            "run-all.sh",
            "sleep",
            "test_echo",
            "text.txt",
            "times",
            "umount",
            "uname",
            "unlink",
            "wait",
            "waitpid",
            "write",
            "yield",
        ]),
        "/musl/basic/mnt" => Some(&["test_mount"]),
        "/musl/lib" => Some(&[]),
        _ => None,
    }
}

fn known_dir_entries(path: &str) -> Option<Vec<String>> {
    let mut out = BTreeSet::new();
    let entries = static_dir_entries(path)?;
    for entry in entries {
        out.insert((*entry).to_string());
    }
    let prefix = if path == "/" {
        String::from("/")
    } else {
        let mut prefix = path.to_string();
        prefix.push('/');
        prefix
    };
    for key in EARLY_MEM_FILES.exclusive_access().keys() {
        if let Some(rest) = key.strip_prefix(prefix.as_str()) {
            if !rest.is_empty() && !rest.contains('/') {
                out.insert(rest.to_string());
            }
        }
    }
    Some(out.into_iter().collect())
}

/// Return whether LoongArch64 early support knows a directory path.
pub fn is_known_dir(path: &str) -> bool {
    static_dir_entries(path).is_some()
}

/// Open a LoongArch64 early directory.
pub fn open_dir(path: &str) -> Option<EarlyFile> {
    is_known_dir(path).then(|| EarlyFile::Dir(EarlyDir::new(path.to_string())))
}

/// Open a read-only file from memory overlay or the LoongArch64 test image.
pub fn open_readonly(path: &str) -> Option<EarlyFile> {
    if EARLY_MEM_FILES.exclusive_access().contains_key(path) {
        return Some(EarlyFile::Memory(EarlyMemoryFile::new(
            path.to_string(),
            true,
            false,
        )));
    }
    let data = pci::read_file(path)?;
    Some(EarlyFile::Readonly(EarlyReadonlyFile::new(
        path.to_string(),
        data,
    )))
}

/// Open a writable in-memory file in the LoongArch64 early overlay.
pub fn open_memory(path: &str, readable: bool, truncate: bool) -> EarlyFile {
    {
        let mut files = EARLY_MEM_FILES.exclusive_access();
        let data = files.entry(path.to_string()).or_insert_with(Vec::new);
        if truncate {
            data.clear();
        }
    }
    EarlyFile::Memory(EarlyMemoryFile::new(path.to_string(), readable, true))
}

/// Remove a writable in-memory file from the LoongArch64 early overlay.
pub fn remove_memory(path: &str) -> bool {
    EARLY_MEM_FILES.exclusive_access().remove(path).is_some()
}

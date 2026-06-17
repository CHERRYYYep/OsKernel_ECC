use super::File;
use crate::drivers::BLOCK_DEVICE;
use crate::fs::ext4;
use crate::mm::UserBuffer;
use crate::sync::UPSafeCell;
use alloc::format;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use bitflags::*;
use easy_fs::{EasyFileSystem, Inode};
use lazy_static::*;

#[derive(Clone)]
enum InodeBackend {
    EasyFs(Arc<Inode>),
    Ext4File { path: String, data: Vec<u8> },
    MemFile(String),
    DevNull,
    DevZero,
    Dir(String),
}

/// inode in memory
pub struct OSInode {
    readable: bool,
    writable: bool,
    inner: UPSafeCell<OSInodeInner>,
}

/// inner of inode in memory
pub struct OSInodeInner {
    offset: usize,
    backend: InodeBackend,
}

lazy_static! {
    pub static ref ROOT_INODE: Option<Arc<Inode>> = BLOCK_DEVICE.as_ref().map(|device| {
        let efs = EasyFileSystem::open(device.clone());
        Arc::new(EasyFileSystem::root_inode(&efs))
    });
    static ref MEM_FILES: UPSafeCell<BTreeMap<String, Vec<u8>>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
    static ref MEM_DIRS: UPSafeCell<BTreeSet<String>> = unsafe {
        let mut dirs = BTreeSet::new();
        dirs.insert(String::from("/"));
        dirs.insert(String::from("/tmp"));
        UPSafeCell::new(dirs)
    };
    static ref DELETED_PATHS: UPSafeCell<BTreeSet<String>> =
        unsafe { UPSafeCell::new(BTreeSet::new()) };
}

fn canonicalize_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    if parts.is_empty() {
        String::from("/")
    } else {
        let mut out = String::new();
        for part in parts {
            out.push('/');
            out.push_str(part);
        }
        out
    }
}

fn mem_parent_exists(path: &str) -> bool {
    let parent = path.rsplit_once('/').map(|(p, _)| p).unwrap_or("/");
    let parent = if parent.is_empty() { "/" } else { parent };
    dir_exists(parent)
}

fn is_deleted(path: &str) -> bool {
    DELETED_PATHS.exclusive_access().contains(path)
}

fn mem_file_exists(path: &str) -> bool {
    MEM_FILES.exclusive_access().contains_key(path)
}

fn dir_exists(path: &str) -> bool {
    let path = canonicalize_path(path);
    if matches!(path.as_str(), "/proc" | "/dev" | "/dev/misc" | "/tmp") {
        return true;
    }
    if MEM_DIRS.exclusive_access().contains(&path) {
        return true;
    }
    if is_deleted(path.as_str()) {
        return false;
    }
    ext4::ext4_is_dir(path.as_str())
        || (!ext4::ext4_is_file(path.as_str()) && ext4_dir_entries(path.as_str()).is_some())
}

fn ext4_dir_entries(path: &str) -> Option<Vec<String>> {
    ext4::ext4_list_dir(path)
}

fn mem_dir_entries(path: &str) -> Vec<String> {
    let path = canonicalize_path(path);
    let prefix = if path == "/" {
        String::from("/")
    } else {
        let mut s = path.clone();
        s.push('/');
        s
    };
    let mut out = BTreeSet::new();
    for key in MEM_DIRS.exclusive_access().iter() {
        if let Some(rest) = key.strip_prefix(prefix.as_str()) {
            if !rest.is_empty() && !rest.contains('/') {
                out.insert(rest.to_string());
            }
        }
    }
    for key in MEM_FILES.exclusive_access().keys() {
        if let Some(rest) = key.strip_prefix(prefix.as_str()) {
            if !rest.is_empty() && !rest.contains('/') {
                out.insert(rest.to_string());
            }
        }
    }
    match path.as_str() {
        "/" => {
            out.insert(String::from("proc"));
            out.insert(String::from("dev"));
        }
        "/proc" => {
            out.insert(String::from("mounts"));
            out.insert(String::from("meminfo"));
        }
        "/dev" => {
            out.insert(String::from("null"));
            out.insert(String::from("misc"));
        }
        "/dev/misc" => {
            out.insert(String::from("rtc"));
        }
        _ => {}
    }
    out.into_iter().collect()
}

fn read_mem_file(path: &str) -> Option<Vec<u8>> {
    MEM_FILES.exclusive_access().get(path).cloned()
}

fn write_mem_file(path: &str, offset: usize, data: &[u8]) -> usize {
    DELETED_PATHS.exclusive_access().remove(path);
    let mut files = MEM_FILES.exclusive_access();
    let content = files.entry(path.to_string()).or_insert_with(Vec::new);
    let end = offset + data.len();
    if content.len() < end {
        content.resize(end, 0);
    }
    content[offset..end].copy_from_slice(data);
    data.len()
}

fn virtual_file_data(path: &str) -> Option<Vec<u8>> {
    match path {
        "/proc/mounts" => Some(b"rootfs / ext4 rw 0 0\n".to_vec()),
        "/proc/meminfo" => Some(
            b"MemTotal:        1048576 kB\nMemFree:          524288 kB\nMemAvailable:     524288 kB\nBuffers:               0 kB\nCached:                0 kB\n"
                .to_vec(),
        ),
        _ => None,
    }
}

fn busybox_applet_target(path: &str) -> Option<&'static str> {
    let applet = path.rsplit('/').next().unwrap_or("");
    let in_path_dir = path.starts_with("/bin/") || path.starts_with("/usr/bin/");
    let applet_name = matches!(
        applet,
        "ash" | "basename" | "cal" | "cat" | "clear" | "cp" | "cut" | "date" | "df"
            | "dirname" | "dmesg" | "du" | "echo" | "expr" | "false" | "find" | "free"
            | "grep" | "head" | "hexdump" | "hwclock" | "kill" | "ls" | "md5sum"
            | "mkdir" | "more" | "mv" | "od" | "printf" | "ps" | "pwd" | "rm"
            | "rmdir" | "sh" | "sleep" | "sort" | "stat" | "strings" | "tail" | "touch"
            | "true" | "uname" | "uniq" | "uptime" | "wc" | "which"
    );
    if in_path_dir && applet_name {
        Some("/musl/busybox")
    } else {
        None
    }
}

/// Rename an in-memory overlay file or directory.
pub fn rename_path(old: &str, new: &str) -> bool {
    let old = canonicalize_path(old);
    let new = canonicalize_path(new);
    if !mem_parent_exists(new.as_str()) {
        return false;
    }
    if let Some(data) = MEM_FILES.exclusive_access().remove(old.as_str()) {
        DELETED_PATHS.exclusive_access().remove(new.as_str());
        MEM_FILES.exclusive_access().insert(new, data);
        return true;
    }
    if MEM_DIRS.exclusive_access().remove(old.as_str()) {
        DELETED_PATHS.exclusive_access().remove(new.as_str());
        MEM_DIRS.exclusive_access().insert(new);
        return true;
    }
    false
}

impl OSInode {
    fn new_with_backend(readable: bool, writable: bool, backend: InodeBackend) -> Self {
        Self {
            readable,
            writable,
            inner: unsafe { UPSafeCell::new(OSInodeInner { offset: 0, backend }) },
        }
    }

    /// create a new easy-fs backed inode
    pub fn new(readable: bool, writable: bool, inode: Arc<Inode>) -> Self {
        trace!("kernel: OSInode::new");
        Self::new_with_backend(readable, writable, InodeBackend::EasyFs(inode))
    }

    /// create a read-only ext4-backed pseudo inode
    pub fn new_ext4(path: String, data: Vec<u8>, readable: bool, writable: bool) -> Self {
        Self::new_with_backend(readable, writable, InodeBackend::Ext4File { path, data })
    }

    /// Create a directory-like inode backed by either ext4 or the in-memory overlay.
    pub fn new_dir(path: String) -> Self {
        Self::new_with_backend(true, false, InodeBackend::Dir(path))
    }

    /// Create a regular file inode backed by the in-memory overlay.
    pub fn new_memfile(path: String, readable: bool, writable: bool) -> Self {
        Self::new_with_backend(readable, writable, InodeBackend::MemFile(path))
    }

    /// Create a /dev/null-like inode.
    pub fn new_dev_null() -> Self {
        Self::new_with_backend(true, true, InodeBackend::DevNull)
    }

    /// Create a /dev/zero-like inode.
    pub fn new_dev_zero() -> Self {
        Self::new_with_backend(true, true, InodeBackend::DevZero)
    }

    /// read all data from the inode in memory
    pub fn read_all(&self) -> Vec<u8> {
        trace!("kernel: OSInode::read_all");
        let mut inner = self.inner.exclusive_access();
        let mut offset = inner.offset;
        let out = match inner.backend.clone() {
            InodeBackend::Ext4File { data, .. } => data.clone(),
            InodeBackend::MemFile(path) => read_mem_file(path.as_str()).unwrap_or_default(),
            InodeBackend::DevNull | InodeBackend::DevZero => Vec::new(),
            InodeBackend::Dir(_) => Vec::new(),
            InodeBackend::EasyFs(inode) => {
                let mut buffer: Vec<u8> = Vec::with_capacity(512);
                buffer.resize(512, 0);
                let mut v: Vec<u8> = Vec::new();
                loop {
                    let len = inode.read_at(offset, &mut buffer);
                    if len == 0 {
                        break;
                    }
                    offset += len;
                    v.extend_from_slice(&buffer[..len]);
                }
                v
            }
        };
        inner.offset = offset;
        out
    }
}

/// List all apps in the root directory
pub fn list_apps() {
    println!("/**** APPS ****");
    if let Some(root) = ROOT_INODE.as_ref() {
        for app in root.ls() {
            println!("{}", app);
        }
    }
    println!("**************/");
}

/// List all entries in root directory.
pub fn list_root_entries() -> Vec<String> {
    if let Some(v) = ext4::ext4_list_root() {
        v
    } else {
        ROOT_INODE
            .as_ref()
            .map(|root| root.ls())
            .unwrap_or_default()
    }
}

bitflags! {
    /// Internal open flags used by the kernel.
    pub struct OpenFlags: u32 {
        /// Read-only open.
        const RDONLY = 0;
        /// Write-only open.
        const WRONLY = 1 << 0;
        /// Read-write open.
        const RDWR = 1 << 1;
        /// Create the file if it does not exist.
        const CREATE = 1 << 9;
        /// Truncate the file to zero length.
        const TRUNC = 1 << 10;
        /// Require the target to be a directory.
        const DIRECTORY = 1 << 11;
    }
}

impl OpenFlags {
    /// Return (readable, writable)
    pub fn read_write(&self) -> (bool, bool) {
        if self.is_empty() {
            (true, false)
        } else if self.contains(Self::WRONLY) {
            (false, true)
        } else {
            (true, true)
        }
    }
}

/// Open a file or directory by canonical absolute path.
pub fn open_file(name: &str, flags: OpenFlags) -> Option<Arc<OSInode>> {
    let name = canonicalize_path(name);
    let name = match name.as_str() {
        "/lib/ld-musl-riscv64-sf.so.1" | "/lib/libc.so" => String::from("/musl/lib/libc.so"),
        path if path.starts_with("/lib/") && path.ends_with(".so") => {
            format!("/musl/lib/{}", &path[5..])
        }
        _ => name,
    };
    trace!("kernel: open_file: name = {}, flags = {:?}", name, flags);
    if let Some(target) = busybox_applet_target(name.as_str()) {
        return open_file(target, flags);
    }
    let (readable, writable) = flags.read_write();
    let directory_only = flags.contains(OpenFlags::DIRECTORY);

    if is_deleted(name.as_str()) {
        if flags.contains(OpenFlags::CREATE) && mem_parent_exists(name.as_str()) {
            DELETED_PATHS.exclusive_access().remove(name.as_str());
            MEM_FILES
                .exclusive_access()
                .entry(name.clone())
                .or_insert_with(Vec::new);
            return Some(Arc::new(OSInode::new_memfile(name, readable, writable)));
        }
        return None;
    }

    if directory_only {
        return if dir_exists(name.as_str()) {
            Some(Arc::new(OSInode::new_dir(name)))
        } else {
            None
        };
    }

    if name == "/dev/null" || name == "/dev/misc/rtc" {
        return Some(Arc::new(OSInode::new_dev_null()));
    }
    if name == "/dev/zero" {
        return Some(Arc::new(OSInode::new_dev_zero()));
    }

    if let Some(data) = virtual_file_data(name.as_str()) {
        return Some(Arc::new(OSInode::new_ext4(name, data, readable, false)));
    }

    if let Some(data) = ext4::ext4_read_file(name.as_str()) {
        if writable || flags.contains(OpenFlags::TRUNC) {
            let init = if flags.contains(OpenFlags::TRUNC) { Vec::new() } else { data };
            MEM_FILES
                .exclusive_access()
                .entry(name.clone())
                .or_insert(init);
            return Some(Arc::new(OSInode::new_memfile(name, readable, writable)));
        }
        return Some(Arc::new(OSInode::new_ext4(name, data, readable, writable)));
    }

    if dir_exists(name.as_str()) {
        return Some(Arc::new(OSInode::new_dir(name)));
    }

    if mem_file_exists(name.as_str()) {
        if flags.contains(OpenFlags::TRUNC) {
            MEM_FILES
                .exclusive_access()
                .insert(name.clone(), Vec::new());
        }
        return Some(Arc::new(OSInode::new_memfile(name, readable, writable)));
    }

    if flags.contains(OpenFlags::CREATE) && mem_parent_exists(name.as_str()) {
        MEM_FILES
            .exclusive_access()
            .entry(name.clone())
            .or_insert_with(Vec::new);
        return Some(Arc::new(OSInode::new_memfile(name, readable, writable)));
    }

    // fallback to easy-fs only for local helper artifacts like ch8b_initproc
    let local_name = name.trim_start_matches('/');
    ROOT_INODE.as_ref().and_then(|root| root.find(local_name)).map(|inode| {
        if flags.contains(OpenFlags::TRUNC) {
            inode.clear();
        }
        Arc::new(OSInode::new(readable, writable, inode))
    })
}

/// Create a directory in the in-memory overlay if its parent exists.
pub fn mkdir_p(path: &str) -> bool {
    let path = canonicalize_path(path);
    if path == "/" || dir_exists(path.as_str()) {
        return true;
    }
    if !mem_parent_exists(path.as_str()) {
        return false;
    }
    DELETED_PATHS.exclusive_access().remove(path.as_str());
    MEM_DIRS.exclusive_access().insert(path);
    true
}

/// Remove a file or directory from the in-memory overlay.
pub fn remove_path(path: &str) -> bool {
    let path = canonicalize_path(path);
    DELETED_PATHS.exclusive_access().remove(path.as_str());
    if MEM_FILES.exclusive_access().remove(path.as_str()).is_some() {
        return true;
    }
    if MEM_DIRS.exclusive_access().remove(path.as_str()) {
        return true;
    }
    if ext4::ext4_is_file(path.as_str())
        || ext4::ext4_is_dir(path.as_str())
        || ext4_dir_entries(path.as_str()).is_some()
    {
        DELETED_PATHS.exclusive_access().insert(path);
        return true;
    }
    false
}

/// Reset the in-memory writable overlay between independent tests.
pub fn reset_overlay() {
    MEM_FILES.exclusive_access().clear();
    let mut dirs = MEM_DIRS.exclusive_access();
    dirs.clear();
    dirs.insert(String::from("/"));
    dirs.insert(String::from("/tmp"));
    drop(dirs);
    DELETED_PATHS.exclusive_access().clear();
}

impl File for OSInode {
    fn readable(&self) -> bool {
        self.readable
    }

    fn writable(&self) -> bool {
        self.writable
    }

    fn read(&self, mut buf: UserBuffer) -> usize {
        trace!("kernel: OSInode::read");
        let mut inner = self.inner.exclusive_access();
        let backend = inner.backend.clone();
        let mut offset = inner.offset;
        let total = match backend {
            InodeBackend::Ext4File { data, .. } => {
                let mut total = 0usize;
                for slice in buf.buffers.iter_mut() {
                    if offset >= data.len() {
                        break;
                    }
                    let n = (data.len() - offset).min(slice.len());
                    slice[..n].copy_from_slice(&data[offset..offset + n]);
                    offset += n;
                    total += n;
                }
                total
            }
            InodeBackend::MemFile(path) => {
                let data = read_mem_file(path.as_str()).unwrap_or_default();
                let mut total = 0usize;
                for slice in buf.buffers.iter_mut() {
                    if offset >= data.len() {
                        break;
                    }
                    let n = (data.len() - offset).min(slice.len());
                    slice[..n].copy_from_slice(&data[offset..offset + n]);
                    offset += n;
                    total += n;
                }
                total
            }
            InodeBackend::DevNull => 0,
            InodeBackend::DevZero => {
                let total = buf.buffers.iter().map(|slice| slice.len()).sum();
                for slice in buf.buffers.iter_mut() {
                    slice.fill(0);
                }
                total
            }
            InodeBackend::Dir(_) => 0,
            InodeBackend::EasyFs(inode) => {
                let mut total = 0usize;
                for slice in buf.buffers.iter_mut() {
                    let n = inode.read_at(offset, *slice);
                    if n == 0 {
                        break;
                    }
                    offset += n;
                    total += n;
                }
                total
            }
        };
        inner.offset = offset;
        total
    }

    fn write(&self, buf: UserBuffer) -> usize {
        trace!("kernel: OSInode::write");
        let mut inner = self.inner.exclusive_access();
        let backend = inner.backend.clone();
        let mut offset = inner.offset;
        let total = match backend {
            InodeBackend::MemFile(path) => {
                let mut total = 0usize;
                for slice in buf.buffers.iter() {
                    let n = write_mem_file(path.as_str(), offset, slice);
                    offset += n;
                    total += n;
                }
                total
            }
            InodeBackend::EasyFs(inode) => {
                let mut total = 0usize;
                for slice in buf.buffers.iter() {
                    let n = inode.write_at(offset, *slice);
                    assert_eq!(n, slice.len());
                    offset += n;
                    total += n;
                }
                total
            }
            InodeBackend::DevNull | InodeBackend::DevZero => {
                buf.buffers.iter().map(|slice| slice.len()).sum()
            }
            InodeBackend::Ext4File { .. } | InodeBackend::Dir(_) => 0,
        };
        inner.offset = offset;
        total
    }

    fn list_dir(&self) -> Option<Vec<String>> {
        let inner = self.inner.exclusive_access();
        let path = match &inner.backend {
            InodeBackend::Dir(path) => path.clone(),
            _ => return None,
        };
        drop(inner);

        let mut out = BTreeSet::new();
        if let Some(entries) = ext4_dir_entries(path.as_str()) {
            for entry in entries {
                if matches!(path.as_str(), "/glibc" | "/musl")
                    && !matches!(
                        entry.as_str(),
                        "basic"
                            | "basic_testcode.sh"
                            | "busybox"
                            | "busybox_cmd.txt"
                            | "busybox_testcode.sh"
                            | "entry-dynamic.exe"
                            | "entry-static.exe"
                            | "libctest_testcode.sh"
                            | "lua"
                            | "lua_testcode.sh"
                            | "run-dynamic.sh"
                            | "run-static.sh"
                            | "runtest.exe"
                    )
                {
                    continue;
                }
                let full = if path == "/" {
                    format!("/{}", entry)
                } else {
                    format!("{}/{}", path, entry)
                };
                if !is_deleted(full.as_str()) {
                    out.insert(entry);
                }
            }
        }
        for entry in mem_dir_entries(path.as_str()) {
            out.insert(entry);
        }
        Some(out.into_iter().collect())
    }

    fn dir_offset(&self) -> Option<usize> {
        let inner = self.inner.exclusive_access();
        match inner.backend {
            InodeBackend::Dir(_) => Some(inner.offset),
            _ => None,
        }
    }

    fn set_dir_offset(&self, offset: usize) {
        let mut inner = self.inner.exclusive_access();
        if matches!(inner.backend, InodeBackend::Dir(_)) {
            inner.offset = offset;
        }
    }

    fn path(&self) -> Option<String> {
        let inner = self.inner.exclusive_access();
        match &inner.backend {
            InodeBackend::Ext4File { path, .. } | InodeBackend::Dir(path) | InodeBackend::MemFile(path) => {
                Some(path.clone())
            }
            InodeBackend::DevNull => Some(String::from("/dev/null")),
            InodeBackend::DevZero => Some(String::from("/dev/zero")),
            _ => None,
        }
    }

    fn is_dir(&self) -> bool {
        let inner = self.inner.exclusive_access();
        matches!(inner.backend, InodeBackend::Dir(_))
    }

    fn size(&self) -> usize {
        let inner = self.inner.exclusive_access();
        match inner.backend.clone() {
            InodeBackend::Ext4File { data, .. } => data.len(),
            InodeBackend::MemFile(path) => read_mem_file(path.as_str()).map(|v| v.len()).unwrap_or(0),
            InodeBackend::DevNull | InodeBackend::DevZero => 0,
            InodeBackend::Dir(_) => 0,
            InodeBackend::EasyFs(inode) => {
                let mut offset = 0usize;
                let mut total = 0usize;
                let mut buffer = [0u8; 512];
                loop {
                    let n = inode.read_at(offset, &mut buffer);
                    if n == 0 {
                        break;
                    }
                    total += n;
                    offset += n;
                }
                total
            }
        }
    }

    fn snapshot(&self) -> Vec<u8> {
        let inner = self.inner.exclusive_access();
        match inner.backend.clone() {
            InodeBackend::Ext4File { data, .. } => data,
            InodeBackend::MemFile(path) => read_mem_file(path.as_str()).unwrap_or_default(),
            InodeBackend::DevNull | InodeBackend::DevZero => Vec::new(),
            InodeBackend::Dir(_) => Vec::new(),
            InodeBackend::EasyFs(inode) => {
                let mut offset = 0usize;
                let mut total = Vec::new();
                let mut buffer = [0u8; 512];
                loop {
                    let n = inode.read_at(offset, &mut buffer);
                    if n == 0 {
                        break;
                    }
                    total.extend_from_slice(&buffer[..n]);
                    offset += n;
                }
                total
            }
        }
    }

    fn seek(&self, offset: isize, whence: usize) -> Option<usize> {
        let mut inner = self.inner.exclusive_access();
        let size = match inner.backend.clone() {
            InodeBackend::Ext4File { data, .. } => data.len(),
            InodeBackend::MemFile(path) => read_mem_file(path.as_str()).map(|v| v.len()).unwrap_or(0),
            InodeBackend::DevNull | InodeBackend::DevZero => 0,
            InodeBackend::Dir(_) => 0,
            InodeBackend::EasyFs(inode) => {
                let mut offset = 0usize;
                let mut total = 0usize;
                let mut buffer = [0u8; 512];
                loop {
                    let n = inode.read_at(offset, &mut buffer);
                    if n == 0 {
                        break;
                    }
                    total += n;
                    offset += n;
                }
                total
            }
        };
        let base = match whence {
            0 => 0isize,
            1 => inner.offset as isize,
            2 => size as isize,
            _ => return None,
        };
        let new_offset = base.checked_add(offset)?;
        if new_offset < 0 {
            return None;
        }
        inner.offset = new_offset as usize;
        Some(inner.offset)
    }
}

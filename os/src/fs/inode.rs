use super::{File, POLLIN, POLLOUT};
use crate::arch::platform::console_putchar;
use crate::config::PAGE_SIZE;
use crate::drivers::{gpu_device, GpuDevice, BLOCK_DEVICE};
use crate::fs::ext4;
use crate::mm::UserBuffer;
use crate::sync::UPSafeCell;
use crate::task::{current_task, pid2process};
use crate::timer::get_time_us;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use bitflags::*;
use easy_fs::{EasyFileSystem, Inode};
use lazy_static::*;

/// Minimal metadata tracked for writable overlay files.
#[derive(Clone, Copy)]
pub struct FileMetadata {
    /// File permission bits.
    pub mode: u32,
    /// Owner user id.
    pub uid: u32,
    /// Owner group id.
    pub gid: u32,
    /// Number of hard links in the in-memory overlay.
    pub nlink: u32,
}

#[derive(Clone)]
struct MemFileData {
    len: usize,
    chunks: BTreeMap<usize, Vec<u8>>,
}

impl MemFileData {
    fn new() -> Self {
        Self {
            len: 0,
            chunks: BTreeMap::new(),
        }
    }
}

#[derive(Clone)]
enum InodeBackend {
    EasyFs(Arc<Inode>),
    Ext4File { path: String, data: Arc<Vec<u8>> },
    TimensOffsets,
    MemFile(String),
    DevNull,
    DevZero,
    Console(String),
    Framebuffer(Arc<dyn GpuDevice>),
    LoopControl,
    LoopDevice(usize),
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
    static ref MEM_FILES: UPSafeCell<BTreeMap<String, MemFileData>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
    static ref MEM_DIRS: UPSafeCell<BTreeSet<String>> = unsafe {
        let mut dirs = BTreeSet::new();
        dirs.insert(String::from("/"));
        dirs.insert(String::from("/tmp"));
        UPSafeCell::new(dirs)
    };
    static ref DELETED_PATHS: UPSafeCell<BTreeSet<String>> =
        unsafe { UPSafeCell::new(BTreeSet::new()) };
    static ref FILE_META: UPSafeCell<BTreeMap<String, FileMetadata>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
    static ref LINK_GROUPS: UPSafeCell<BTreeMap<String, String>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
    static ref SYMLINKS: UPSafeCell<BTreeMap<String, String>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
}

fn default_file_metadata(mode: u32) -> FileMetadata {
    FileMetadata {
        mode: mode & 0o177777,
        uid: 0,
        gid: 0,
        nlink: 1,
    }
}

fn link_group_for(path: &str) -> String {
    LINK_GROUPS
        .exclusive_access()
        .get(path)
        .cloned()
        .unwrap_or_else(|| path.to_string())
}

fn refresh_link_counts(group: &str) {
    let count = LINK_GROUPS
        .exclusive_access()
        .values()
        .filter(|entry_group| entry_group.as_str() == group)
        .count()
        .max(1) as u32;
    let paths: Vec<String> = LINK_GROUPS
        .exclusive_access()
        .iter()
        .filter_map(|(path, entry_group)| {
            if entry_group.as_str() == group {
                Some(path.clone())
            } else {
                None
            }
        })
        .collect();
    let mut meta = FILE_META.exclusive_access();
    for path in paths {
        meta.entry(path)
            .or_insert_with(|| default_file_metadata(0o644))
            .nlink = count;
    }
}

fn ensure_file_metadata(path: &str, mode: u32) {
    let path = canonicalize_path(path);
    LINK_GROUPS
        .exclusive_access()
        .entry(path.clone())
        .or_insert_with(|| path.clone());
    FILE_META
        .exclusive_access()
        .entry(path.clone())
        .or_insert_with(|| default_file_metadata(mode));
    let group = link_group_for(path.as_str());
    refresh_link_counts(group.as_str());
}

/// Return tracked metadata for a path if the overlay knows about it.
pub fn file_metadata(path: &str) -> Option<FileMetadata> {
    let path = canonicalize_path(path);
    FILE_META.exclusive_access().get(path.as_str()).copied()
}

/// Ensure metadata exists for a path created through `openat`.
pub fn create_metadata(path: &str, mode: u32) {
    ensure_file_metadata(path, mode);
}

/// Change file mode bits for a tracked overlay path.
pub fn chmod_path(path: &str, mode: u32) -> bool {
    let path = canonicalize_path(path);
    if !mem_file_exists(path.as_str()) && !dir_exists(path.as_str()) {
        return false;
    }
    let group = link_group_for(path.as_str());
    let paths: Vec<String> = LINK_GROUPS
        .exclusive_access()
        .iter()
        .filter_map(|(entry_path, entry_group)| {
            if entry_group.as_str() == group.as_str() {
                Some(entry_path.clone())
            } else {
                None
            }
        })
        .collect();
    let mut meta = FILE_META.exclusive_access();
    if paths.is_empty() {
        let entry = meta
            .entry(path)
            .or_insert_with(|| default_file_metadata(mode));
        entry.mode = (entry.mode & 0o170000) | (mode & 0o7777);
    } else {
        for entry_path in paths {
            let entry = meta
                .entry(entry_path)
                .or_insert_with(|| default_file_metadata(mode));
            entry.mode = (entry.mode & 0o170000) | (mode & 0o7777);
        }
    }
    true
}

/// Change ownership metadata for a tracked overlay path.
pub fn chown_path(path: &str, uid: u32, gid: u32) -> bool {
    let path = canonicalize_path(path);
    if !mem_file_exists(path.as_str()) && !dir_exists(path.as_str()) {
        return false;
    }
    let group = link_group_for(path.as_str());
    let paths: Vec<String> = LINK_GROUPS
        .exclusive_access()
        .iter()
        .filter_map(|(entry_path, entry_group)| {
            if entry_group.as_str() == group.as_str() {
                Some(entry_path.clone())
            } else {
                None
            }
        })
        .collect();
    let mut meta = FILE_META.exclusive_access();
    if paths.is_empty() {
        let entry = meta
            .entry(path)
            .or_insert_with(|| default_file_metadata(0o644));
        if uid != u32::MAX {
            entry.uid = uid;
        }
        if gid != u32::MAX {
            entry.gid = gid;
        }
    } else {
        for entry_path in paths {
            let entry = meta
                .entry(entry_path)
                .or_insert_with(|| default_file_metadata(0o644));
            if uid != u32::MAX {
                entry.uid = uid;
            }
            if gid != u32::MAX {
                entry.gid = gid;
            }
        }
    }
    true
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

fn join_symlink_target(link_path: &str, target: &str) -> String {
    if target.starts_with('/') {
        return canonicalize_path(target);
    }
    let parent = link_path.rsplit_once('/').map(|(p, _)| p).unwrap_or("/");
    let parent = if parent.is_empty() { "/" } else { parent };
    canonicalize_path(format!("{}/{}", parent, target).as_str())
}

fn proc_magic_symlink_target(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/proc/")?;
    let (who, leaf) = rest.split_once('/')?;
    if !matches!(leaf, "exe" | "cwd") {
        return None;
    }
    let process = if who == "self" {
        current_task()?.process.upgrade()?
    } else {
        let pid = who.parse::<usize>().ok()?;
        crate::task::pid2process(pid)?
    };
    let inner = process.inner_exclusive_access();
    match leaf {
        "exe" if !inner.exe_path.is_empty() => Some(inner.exe_path.clone()),
        "cwd" => Some(inner.cwd.clone()),
        _ => None,
    }
}

fn path_is_symlink(path: &str) -> bool {
    let path = canonicalize_path(path);
    proc_magic_symlink_target(path.as_str()).is_some()
        || SYMLINKS.exclusive_access().contains_key(path.as_str())
}

/// Return the raw symbolic link target stored for an overlay or `/proc` magic symlink.
pub fn readlink_path(path: &str) -> Option<String> {
    let path = canonicalize_path(path);
    if let Some(target) = proc_magic_symlink_target(path.as_str()) {
        return Some(target);
    }
    SYMLINKS.exclusive_access().get(path.as_str()).cloned()
}

/// Resolve an overlay or `/proc` symbolic link chain.
pub fn resolve_symlink_path(path: &str) -> Option<String> {
    let mut current = canonicalize_path(path);
    for _ in 0..40 {
        let Some(target) = readlink_path(current.as_str()) else {
            return Some(current);
        };
        current = join_symlink_target(current.as_str(), target.as_str());
    }
    None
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
    let Some(path) = resolve_symlink_path(path) else {
        return false;
    };
    MEM_FILES.exclusive_access().contains_key(path.as_str())
}

fn mem_dir_exists(path: &str) -> bool {
    let Some(path) = resolve_symlink_path(path) else {
        return false;
    };
    MEM_DIRS.exclusive_access().contains(&path)
}

fn dir_exists(path: &str) -> bool {
    let path = resolve_symlink_path(path).unwrap_or_else(|| canonicalize_path(path));
    if matches!(
        path.as_str(),
        "/proc"
            | "/proc/self"
            | "/proc/1"
            | "/proc/sys"
            | "/proc/sys/kernel"
            | "/boot"
            | "/dev"
            | "/dev/misc"
            | "/etc"
            | "/tmp"
    ) {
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

/// Return a Linux `getdents64` directory entry type for a canonical path.
pub fn dirent_type(path: &str) -> u8 {
    let path = canonicalize_path(path);
    if is_deleted(path.as_str()) {
        return 8;
    }
    if mem_dir_exists(path.as_str()) {
        4
    } else if mem_file_exists(path.as_str()) {
        8
    } else if dir_exists(path.as_str()) {
        4
    } else {
        8
    }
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
            out.insert(String::from("boot"));
            out.insert(String::from("dev"));
            out.insert(String::from("etc"));
        }
        "/proc" => {
            out.insert(String::from("mounts"));
            out.insert(String::from("meminfo"));
            out.insert(String::from("self"));
            out.insert(String::from("1"));
            out.insert(String::from("sys"));
        }
        "/proc/self" => {
            out.insert(String::from("cwd"));
            out.insert(String::from("exe"));
            out.insert(String::from("status"));
            out.insert(String::from("stat"));
        }
        "/proc/1" => {
            out.insert(String::from("stat"));
        }
        "/proc/sys" => {
            out.insert(String::from("kernel"));
        }
        "/proc/sys/kernel" => {
            out.insert(String::from("pid_max"));
        }
        "/boot" => {
            out.insert(String::from("config-5.10.0"));
        }
        "/dev" => {
            out.insert(String::from("null"));
            out.insert(String::from("loop-control"));
            out.insert(String::from("loop0"));
            out.insert(String::from("misc"));
            out.insert(String::from("zero"));
        }
        "/dev/misc" => {
            out.insert(String::from("rtc"));
        }
        "/etc" => {
            out.insert(String::from("passwd"));
            out.insert(String::from("group"));
        }
        _ => {}
    }
    out.into_iter().collect()
}

fn read_mem_file(path: &str) -> Option<Vec<u8>> {
    let files = MEM_FILES.exclusive_access();
    let file = files.get(path)?;
    let mut out = vec![0u8; file.len];
    for (chunk_idx, chunk) in file.chunks.iter() {
        let start = chunk_idx * PAGE_SIZE;
        if start >= out.len() {
            continue;
        }
        let n = (out.len() - start).min(chunk.len());
        out[start..start + n].copy_from_slice(&chunk[..n]);
    }
    Some(out)
}

fn read_mem_file_at(path: &str, offset: usize, dst: &mut [u8]) -> usize {
    let files = MEM_FILES.exclusive_access();
    let Some(file) = files.get(path) else {
        return 0;
    };
    if offset >= file.len {
        return 0;
    }
    let mut total = 0usize;
    let want = dst.len().min(file.len - offset);
    while total < want {
        let pos = offset + total;
        let chunk_idx = pos / PAGE_SIZE;
        let chunk_off = pos % PAGE_SIZE;
        let n = (want - total).min(PAGE_SIZE - chunk_off);
        if let Some(chunk) = file.chunks.get(&chunk_idx) {
            dst[total..total + n].copy_from_slice(&chunk[chunk_off..chunk_off + n]);
        } else {
            dst[total..total + n].fill(0);
        }
        total += n;
    }
    total
}

fn write_mem_file(path: &str, offset: usize, data: &[u8]) -> usize {
    DELETED_PATHS.exclusive_access().remove(path);
    let mut files = MEM_FILES.exclusive_access();
    let file = files
        .entry(path.to_string())
        .or_insert_with(MemFileData::new);
    let Some(end) = offset.checked_add(data.len()) else {
        return 0;
    };
    if file.len < end {
        file.len = end;
    }
    let mut written = 0usize;
    while written < data.len() {
        let pos = offset + written;
        let chunk_idx = pos / PAGE_SIZE;
        let chunk_off = pos % PAGE_SIZE;
        let n = (data.len() - written).min(PAGE_SIZE - chunk_off);
        let src = &data[written..written + n];
        if src.iter().all(|byte| *byte == 0) {
            if let Some(chunk) = file.chunks.get_mut(&chunk_idx) {
                chunk[chunk_off..chunk_off + n].fill(0);
                if chunk.iter().all(|byte| *byte == 0) {
                    file.chunks.remove(&chunk_idx);
                }
            }
        } else {
            let chunk = file
                .chunks
                .entry(chunk_idx)
                .or_insert_with(|| vec![0u8; PAGE_SIZE]);
            chunk[chunk_off..chunk_off + n].copy_from_slice(src);
        }
        written += n;
    }
    data.len()
}

fn resize_mem_file(path: &str, len: usize) {
    DELETED_PATHS.exclusive_access().remove(path);
    let mut files = MEM_FILES.exclusive_access();
    let file = files
        .entry(path.to_string())
        .or_insert_with(MemFileData::new);
    file.len = len;
    let keep_chunks = (len + PAGE_SIZE - 1) / PAGE_SIZE;
    file.chunks.retain(|idx, _| *idx < keep_chunks);
    if len % PAGE_SIZE != 0 {
        if let Some(chunk) = file.chunks.get_mut(&(len / PAGE_SIZE)) {
            chunk[len % PAGE_SIZE..].fill(0);
        }
    }
}

fn mem_file_len(path: &str) -> Option<usize> {
    MEM_FILES.exclusive_access().get(path).map(|file| file.len)
}

fn proc_status_data() -> Option<Vec<u8>> {
    let task = current_task()?;
    let process = task.process.upgrade()?;
    let pid = process.getpid();
    let ppid = process
        .inner_exclusive_access()
        .parent
        .as_ref()
        .and_then(|parent| parent.upgrade())
        .map(|parent| parent.getpid())
        .unwrap_or(1);
    let inner = process.inner_exclusive_access();
    Some(
        format!(
            "Name:\tltp\nState:\tR (running)\nTgid:\t{}\nPid:\t{}\nPPid:\t{}\nUid:\t{}\t{}\t{}\t{}\nGid:\t{}\t{}\t{}\t{}\nThreads:\t1\n",
            pid,
            pid,
            ppid,
            inner.uid,
            inner.euid,
            inner.suid,
            inner.euid,
            inner.gid,
            inner.egid,
            inner.sgid,
            inner.egid,
        )
        .into_bytes(),
    )
}

fn proc_stat_data(pid: usize) -> Option<Vec<u8>> {
    let (ppid, pgid) = if pid == 1 {
        (0usize, 1usize)
    } else if let Some(process) = pid2process(pid) {
        let inner = process.inner_exclusive_access();
        let ppid = inner
            .parent
            .as_ref()
            .and_then(|parent| parent.upgrade())
            .map(|parent| parent.getpid())
            .unwrap_or(1);
        (ppid, inner.pgid)
    } else {
        return None;
    };
    let utime_ticks = (get_time_us() / 10_000).max(1);
    Some(
        format!(
            "{} (ltp) S {} {} {} 0 -1 4194304 0 0 0 0 {} 0 0 0 20 0 1 0 0 0 0\n",
            pid, ppid, pgid, pgid, utime_ticks
        )
        .into_bytes(),
    )
}

fn virtual_file_data(path: &str) -> Option<Vec<u8>> {
    match path {
        "/proc/self/status" => proc_status_data(),
        "/proc/self/stat" => current_task()
            .and_then(|task| task.process.upgrade())
            .and_then(|process| proc_stat_data(process.getpid())),
        "/proc/1/stat" => proc_stat_data(1),
        "/proc/mounts" => Some(b"rootfs / ext4 rw 0 0\n".to_vec()),
        "/proc/cpuinfo" => Some(
            b"processor\t: 0\nhart\t\t: 0\nisa\t\t: rv64imafdcsuh\nuarch\t\t: QEMU Virtual CPU\n"
                .to_vec(),
        ),
        "/proc/sys/kernel/pid_max" => Some(b"32768\n".to_vec()),
        "/proc/self/ns/time_for_children" => Some(b"time:[4026531834]\n".to_vec()),
        "/proc/self/timens_offsets" => current_task()
            .and_then(|task| task.process.upgrade())
            .map(|process| {
                let inner = process.inner_exclusive_access();
                format!(
                    "monotonic {} 0\nboottime {} 0\n",
                    inner.time_namespace_for_children.monotonic_offset_sec,
                    inner.time_namespace_for_children.boottime_offset_sec,
                )
                .into_bytes()
            }),
        "/proc/meminfo" => Some(
            b"MemTotal:        1048576 kB\nMemFree:          524288 kB\nMemAvailable:     524288 kB\nBuffers:               0 kB\nCached:                0 kB\n"
                .to_vec(),
        ),
        "/boot/config-5.10.0" => Some(b"CONFIG_TIME_NS=y\n".to_vec()),
        "/etc/passwd" => Some(b"root:x:0:0:root:/root:/bin/sh\nnobody:x:65534:65534:nobody:/nonexistent:/sbin/nologin\n".to_vec()),
        "/etc/group" => Some(b"root:x:0:\nnogroup:x:65534:\n".to_vec()),
        _ => None,
    }
}

fn parse_timens_clock(token: &str) -> Option<usize> {
    match token {
        "1" | "monotonic" => Some(1),
        "7" | "boottime" => Some(7),
        _ => None,
    }
}

fn parse_signed_decimal(token: &str) -> Option<isize> {
    if token.is_empty() {
        return None;
    }
    let bytes = token.as_bytes();
    let mut idx = 0usize;
    let mut sign = 1isize;
    if bytes[0] == b'-' {
        sign = -1;
        idx = 1;
    } else if bytes[0] == b'+' {
        idx = 1;
    }
    if idx >= bytes.len() {
        return None;
    }
    let mut value = 0isize;
    while idx < bytes.len() {
        let byte = bytes[idx];
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value
            .checked_mul(10)?
            .checked_add((byte - b'0') as isize)?;
        idx += 1;
    }
    value.checked_mul(sign)
}

fn apply_timens_offsets(data: &[u8]) -> bool {
    let Ok(text) = core::str::from_utf8(data) else {
        return false;
    };
    let mut changed = false;
    let Some(task) = current_task() else {
        return false;
    };
    let Some(process) = task.process.upgrade() else {
        return false;
    };
    let mut inner = process.inner_exclusive_access();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(clock) = parts.next().and_then(parse_timens_clock) else {
            return false;
        };
        let Some(sec) = parts.next().and_then(parse_signed_decimal) else {
            return false;
        };
        if parts.next().and_then(parse_signed_decimal).is_none() {
            return false;
        }
        match clock {
            1 => inner.time_namespace_for_children.monotonic_offset_sec = sec,
            7 => inner.time_namespace_for_children.boottime_offset_sec = sec,
            _ => return false,
        }
        changed = true;
    }
    changed
}

fn busybox_applet_name(path: &str) -> bool {
    let applet = path.rsplit('/').next().unwrap_or("");
    matches!(
        applet,
        "ash"
            | "awk"
            | "basename"
            | "cal"
            | "cat"
            | "chmod"
            | "clear"
            | "cp"
            | "cut"
            | "date"
            | "df"
            | "diff"
            | "dirname"
            | "dmesg"
            | "du"
            | "echo"
            | "expr"
            | "false"
            | "find"
            | "free"
            | "grep"
            | "head"
            | "hexdump"
            | "hwclock"
            | "kill"
            | "less"
            | "ls"
            | "md5sum"
            | "mkdir"
            | "more"
            | "mv"
            | "od"
            | "printf"
            | "ps"
            | "pwd"
            | "rm"
            | "rmdir"
            | "sed"
            | "sh"
            | "sleep"
            | "sort"
            | "stat"
            | "strings"
            | "tail"
            | "touch"
            | "true"
            | "uname"
            | "uniq"
            | "uptime"
            | "vi"
            | "wc"
            | "which"
    )
}

/// Return whether a path is a synthetic BusyBox applet entry under the active
/// [`crate::config::RootfsCompatConfig`].
pub fn is_busybox_applet_path(path: &str) -> bool {
    if !crate::config::RootfsCompatConfig::current().synthetic_busybox_applets {
        return false;
    }
    let path = canonicalize_path(path);
    let parent = path
        .rsplit_once('/')
        .map(|(dir, _)| if dir.is_empty() { "/" } else { dir })
        .unwrap_or("/");
    let in_path_dir = matches!(parent, "/bin" | "/usr/bin" | "/glibc" | "/musl");
    in_path_dir && busybox_applet_name(path.as_str())
}

fn busybox_applet_target(path: &str) -> Option<String> {
    if !is_busybox_applet_path(path) {
        return None;
    }
    let path = canonicalize_path(path);
    if path.starts_with("/glibc/") {
        Some(String::from("/glibc/busybox"))
    } else if path.starts_with("/musl/") {
        Some(String::from("/musl/busybox"))
    } else if current_abi_lib_root() == "/glibc/lib" {
        Some(String::from("/glibc/busybox"))
    } else {
        Some(String::from("/musl/busybox"))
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
        MEM_FILES.exclusive_access().insert(new.clone(), data);
        let old_group = LINK_GROUPS.exclusive_access().remove(old.as_str());
        if let Some(group) = old_group {
            LINK_GROUPS
                .exclusive_access()
                .insert(new.clone(), group.clone());
            if let Some(meta) = FILE_META.exclusive_access().remove(old.as_str()) {
                FILE_META.exclusive_access().insert(new.clone(), meta);
            }
            refresh_link_counts(group.as_str());
        }
        return true;
    }
    if MEM_DIRS.exclusive_access().remove(old.as_str()) {
        DELETED_PATHS.exclusive_access().remove(new.as_str());
        MEM_DIRS.exclusive_access().insert(new);
        return true;
    }
    false
}

/// Create a writable overlay copy of an existing regular file.
pub fn link_path(old: &str, new: &str) -> bool {
    let old = canonicalize_path(old);
    let new = canonicalize_path(new);
    if !mem_parent_exists(new.as_str()) || dir_exists(new.as_str()) {
        return false;
    }
    let data = if let Some(data) = read_mem_file(old.as_str()) {
        data
    } else if let Some(data) = ext4::ext4_read_file(old.as_str()) {
        data
    } else {
        return false;
    };
    DELETED_PATHS.exclusive_access().remove(new.as_str());
    resize_mem_file(new.as_str(), 0);
    write_mem_file(new.as_str(), 0, data.as_slice());
    let group = link_group_for(old.as_str());
    LINK_GROUPS
        .exclusive_access()
        .entry(old.clone())
        .or_insert_with(|| group.clone());
    LINK_GROUPS
        .exclusive_access()
        .insert(new.clone(), group.clone());
    let old_meta = FILE_META
        .exclusive_access()
        .get(old.as_str())
        .copied()
        .unwrap_or_else(|| default_file_metadata(0o644));
    FILE_META.exclusive_access().insert(new, old_meta);
    refresh_link_counts(group.as_str());
    true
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
        Self::new_ext4_arc(path, Arc::new(data), readable, writable)
    }

    /// create a read-only ext4-backed pseudo inode sharing cached bytes
    pub fn new_ext4_arc(path: String, data: Arc<Vec<u8>>, readable: bool, writable: bool) -> Self {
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

    /// Create a /proc/self/timens_offsets-like inode.
    pub fn new_timens_offsets(readable: bool, writable: bool) -> Self {
        Self::new_with_backend(readable, writable, InodeBackend::TimensOffsets)
    }

    /// Create a /dev/null-like inode.
    pub fn new_dev_null() -> Self {
        Self::new_with_backend(true, true, InodeBackend::DevNull)
    }

    /// Create a /dev/zero-like inode.
    pub fn new_dev_zero() -> Self {
        Self::new_with_backend(true, true, InodeBackend::DevZero)
    }

    /// Create a console-backed character device inode.
    pub fn new_console(path: String) -> Self {
        Self::new_with_backend(true, true, InodeBackend::Console(path))
    }

    /// Create a `/dev/fb0` linear framebuffer character device inode.
    pub fn new_framebuffer(gpu: Arc<dyn GpuDevice>, readable: bool, writable: bool) -> Self {
        Self::new_with_backend(readable, writable, InodeBackend::Framebuffer(gpu))
    }

    /// Create a /dev/loop-control-like inode.
    pub fn new_loop_control() -> Self {
        Self::new_with_backend(true, true, InodeBackend::LoopControl)
    }

    /// Create a /dev/loopN-like inode.
    pub fn new_loop_device(index: usize) -> Self {
        Self::new_with_backend(true, true, InodeBackend::LoopDevice(index))
    }

    /// read all data from the inode into a shared buffer without cloning ext4 data
    pub fn read_all_arc(&self) -> Arc<Vec<u8>> {
        let inner = self.inner.exclusive_access();
        if let InodeBackend::Ext4File { data, .. } = &inner.backend {
            return Arc::clone(data);
        }
        drop(inner);
        Arc::new(self.read_all())
    }

    /// read all data from the inode in memory
    pub fn read_all(&self) -> Vec<u8> {
        trace!("kernel: OSInode::read_all");
        let mut inner = self.inner.exclusive_access();
        let mut offset = inner.offset;
        let out = match inner.backend.clone() {
            InodeBackend::Ext4File { data, .. } => (*data).clone(),
            InodeBackend::TimensOffsets => virtual_file_data("/proc/self/timens_offsets")
                .unwrap_or_default(),
            InodeBackend::MemFile(path) => read_mem_file(path.as_str()).unwrap_or_default(),
            InodeBackend::DevNull
            | InodeBackend::DevZero
            | InodeBackend::Console(_)
            | InodeBackend::Framebuffer(_)
            | InodeBackend::LoopControl
            | InodeBackend::LoopDevice(_) => Vec::new(),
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

fn current_abi_lib_root() -> &'static str {
    let Some(task) = current_task() else {
        return "/musl/lib";
    };
    let Some(process) = task.process.upgrade() else {
        return "/musl/lib";
    };
    let inner = process.inner_exclusive_access();
    if inner.exe_path.starts_with("/glibc/") || inner.cwd.starts_with("/glibc") {
        "/glibc/lib"
    } else {
        "/musl/lib"
    }
}

fn resolve_abi_lib_path(path: &str) -> String {
    if !crate::config::RootfsCompatConfig::current().root_lib_aliases {
        return path.to_string();
    }
    match path {
        "/lib/ld-linux-riscv64-lp64d.so.1" => {
            String::from("/glibc/lib/ld-linux-riscv64-lp64d.so.1")
        }
        "/lib/ld-musl-riscv64-sf.so.1" | "/lib/ld-musl-riscv64.so.1" => {
            String::from("/musl/lib/libc.so")
        }
        "/lib64/ld-linux-loongarch-lp64d.so.1" | "/lib/ld-linux-loongarch-lp64d.so.1" => {
            if current_abi_lib_root() == "/glibc/lib" {
                String::from("/glibc/lib/ld-linux-loongarch-lp64d.so.1")
            } else {
                String::from("/musl/lib/libc.so")
            }
        }
        path if path.starts_with("/lib64/ld-musl-loongarch")
            || path.starts_with("/lib/ld-musl-loongarch") =>
        {
            String::from("/musl/lib/libc.so")
        }
        path if path.starts_with("/lib64/") => {
            let name = &path[7..];
            format!("{}/{}", current_abi_lib_root(), name)
        }
        path if path.starts_with("/lib/") => {
            let name = &path[5..];
            format!("{}/{}", current_abi_lib_root(), name)
        }
        _ => path.to_string(),
    }
}

/// Open a file or directory by canonical absolute path.
pub fn open_file(name: &str, flags: OpenFlags) -> Option<Arc<OSInode>> {
    let name = canonicalize_path(name);
    let name = resolve_symlink_path(name.as_str())?;
    let name = resolve_abi_lib_path(name.as_str());
    trace!("kernel: open_file: name = {}, flags = {:?}", name, flags);
    if let Some(target) = busybox_applet_target(name.as_str()) {
        return open_file(target.as_str(), flags);
    }
    let (readable, writable) = flags.read_write();
    let directory_only = flags.contains(OpenFlags::DIRECTORY);

    if is_deleted(name.as_str()) {
        if flags.contains(OpenFlags::CREATE) && mem_parent_exists(name.as_str()) {
            DELETED_PATHS.exclusive_access().remove(name.as_str());
            MEM_FILES
                .exclusive_access()
                .entry(name.clone())
                .or_insert_with(MemFileData::new);
            ensure_file_metadata(name.as_str(), 0o644);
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

    if matches!(name.as_str(), "/dev/tty" | "/dev/console" | "/dev/ttyS0") {
        return Some(Arc::new(OSInode::new_console(name)));
    }
    if name == "/dev/fb0" {
        return gpu_device().map(|gpu| Arc::new(OSInode::new_framebuffer(gpu, readable, writable)));
    }
    if matches!(name.as_str(), "/dev/null" | "/dev/misc/rtc") {
        return Some(Arc::new(OSInode::new_dev_null()));
    }
    if name == "/dev/zero" {
        return Some(Arc::new(OSInode::new_dev_zero()));
    }
    if name == "/dev/loop-control" {
        return Some(Arc::new(OSInode::new_loop_control()));
    }
    if name == "/dev/loop0" {
        return Some(Arc::new(OSInode::new_loop_device(0)));
    }

    if let Some(data) = virtual_file_data(name.as_str()) {
        if name == "/proc/self/timens_offsets" {
            return Some(Arc::new(OSInode::new_timens_offsets(readable, writable)));
        }
        return Some(Arc::new(OSInode::new_ext4(name, data, readable, false)));
    }

    if mem_file_exists(name.as_str()) {
        if flags.contains(OpenFlags::TRUNC) {
            resize_mem_file(name.as_str(), 0);
        }
        ensure_file_metadata(name.as_str(), 0o644);
        return Some(Arc::new(OSInode::new_memfile(name, readable, writable)));
    }

    if mem_dir_exists(name.as_str()) {
        return Some(Arc::new(OSInode::new_dir(name)));
    }

    if let Some(data) = ext4::ext4_read_file_arc(name.as_str()) {
        if writable || flags.contains(OpenFlags::TRUNC) {
            MEM_FILES
                .exclusive_access()
                .entry(name.clone())
                .or_insert_with(MemFileData::new);
            if !flags.contains(OpenFlags::TRUNC) && !data.is_empty() {
                write_mem_file(name.as_str(), 0, data.as_slice());
            }
            ensure_file_metadata(name.as_str(), 0o644);
            return Some(Arc::new(OSInode::new_memfile(name, readable, writable)));
        }
        return Some(Arc::new(OSInode::new_ext4_arc(name, data, readable, writable)));
    }

    if dir_exists(name.as_str()) {
        return Some(Arc::new(OSInode::new_dir(name)));
    }

    if flags.contains(OpenFlags::CREATE) && mem_parent_exists(name.as_str()) {
        MEM_FILES
            .exclusive_access()
            .entry(name.clone())
            .or_insert_with(MemFileData::new);
        ensure_file_metadata(name.as_str(), 0o644);
        return Some(Arc::new(OSInode::new_memfile(name, readable, writable)));
    }

    // fallback to easy-fs only for local helper artifacts like ch8b_initproc
    let local_name = name.trim_start_matches('/');
    ROOT_INODE
        .as_ref()
        .and_then(|root| root.find(local_name))
        .map(|inode| {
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

/// Create a symbolic link in the in-memory overlay if its parent exists.
pub fn symlink_path(target: &str, link: &str) -> bool {
    let link = canonicalize_path(link);
    if !mem_parent_exists(link.as_str())
        || dir_exists(link.as_str())
        || mem_file_exists(link.as_str())
        || path_is_symlink(link.as_str())
    {
        return false;
    }
    DELETED_PATHS.exclusive_access().remove(link.as_str());
    SYMLINKS.exclusive_access().insert(link, target.to_string());
    true
}

/// Remove a file or directory from the in-memory overlay.
pub fn remove_path(path: &str) -> bool {
    let path = canonicalize_path(path);
    DELETED_PATHS.exclusive_access().remove(path.as_str());
    if MEM_FILES.exclusive_access().remove(path.as_str()).is_some() {
        let group = LINK_GROUPS.exclusive_access().remove(path.as_str());
        FILE_META.exclusive_access().remove(path.as_str());
        if let Some(group) = group {
            refresh_link_counts(group.as_str());
        }
        return true;
    }
    if SYMLINKS.exclusive_access().remove(path.as_str()).is_some() {
        FILE_META.exclusive_access().remove(path.as_str());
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
    FILE_META.exclusive_access().clear();
    LINK_GROUPS.exclusive_access().clear();
    SYMLINKS.exclusive_access().clear();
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
            InodeBackend::TimensOffsets => {
                let data = virtual_file_data("/proc/self/timens_offsets").unwrap_or_default();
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
                let mut total = 0usize;
                for slice in buf.buffers.iter_mut() {
                    let n = read_mem_file_at(path.as_str(), offset, slice);
                    if n == 0 {
                        break;
                    }
                    offset += n;
                    total += n;
                }
                total
            }
            InodeBackend::DevNull | InodeBackend::LoopControl | InodeBackend::LoopDevice(_) => 0,
            InodeBackend::DevZero => {
                let total = buf.buffers.iter().map(|slice| slice.len()).sum();
                for slice in buf.buffers.iter_mut() {
                    slice.fill(0);
                }
                total
            }
            InodeBackend::Console(_) => super::stdio::tty_read_user(buf),
            InodeBackend::Framebuffer(gpu) => {
                let mut total = 0usize;
                for slice in buf.buffers.iter_mut() {
                    let n = gpu.read_at(offset, slice);
                    if n == 0 {
                        break;
                    }
                    offset += n;
                    total += n;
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
                ensure_file_metadata(path.as_str(), 0o644);
                let mut total = 0usize;
                for slice in buf.buffers.iter() {
                    let n = write_mem_file(path.as_str(), offset, slice);
                    offset += n;
                    total += n;
                }
                total
            }
            InodeBackend::TimensOffsets => {
                let total = buf.buffers.iter().map(|slice| slice.len()).sum();
                let mut data = Vec::with_capacity(total);
                for slice in buf.buffers.iter() {
                    data.extend_from_slice(slice);
                }
                if apply_timens_offsets(data.as_slice()) {
                    total
                } else {
                    0
                }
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
            InodeBackend::DevNull
            | InodeBackend::DevZero
            | InodeBackend::LoopControl
            | InodeBackend::LoopDevice(_) => buf.buffers.iter().map(|slice| slice.len()).sum(),
            InodeBackend::Console(_) => {
                let total = buf.buffers.iter().map(|slice| slice.len()).sum();
                for slice in buf.buffers.iter() {
                    for byte in slice.iter() {
                        console_putchar(*byte as usize);
                    }
                }
                total
            }
            InodeBackend::Framebuffer(gpu) => {
                let mut total = 0usize;
                for slice in buf.buffers.iter() {
                    let n = gpu.write_at(offset, slice);
                    if n == 0 {
                        break;
                    }
                    offset += n;
                    total += n;
                }
                if total > 0 {
                    let _ = gpu.flush();
                }
                total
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
        if path == "/dev" {
            for dev in ["console", "null", "tty", "ttyS0", "zero"] {
                out.insert(String::from(dev));
            }
            if gpu_device().is_some() {
                out.insert(String::from("fb0"));
            }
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
            InodeBackend::Ext4File { path, .. }
            | InodeBackend::Dir(path)
            | InodeBackend::MemFile(path) => Some(path.clone()),
            InodeBackend::TimensOffsets => Some(String::from("/proc/self/timens_offsets")),
            InodeBackend::DevNull => Some(String::from("/dev/null")),
            InodeBackend::DevZero => Some(String::from("/dev/zero")),
            InodeBackend::Console(path) => Some(path.clone()),
            InodeBackend::Framebuffer(_) => Some(String::from("/dev/fb0")),
            InodeBackend::LoopControl => Some(String::from("/dev/loop-control")),
            InodeBackend::LoopDevice(index) => Some(format!("/dev/loop{}", index)),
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
            InodeBackend::TimensOffsets => virtual_file_data("/proc/self/timens_offsets")
                .map(|data| data.len())
                .unwrap_or(0),
            InodeBackend::MemFile(path) => mem_file_len(path.as_str()).unwrap_or(0),
            InodeBackend::DevNull
            | InodeBackend::DevZero
            | InodeBackend::Console(_)
            | InodeBackend::LoopControl
            | InodeBackend::LoopDevice(_) => 0,
            InodeBackend::Framebuffer(gpu) => gpu.framebuffer_len(),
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
            InodeBackend::Ext4File { data, .. } => (*data).clone(),
            InodeBackend::TimensOffsets => virtual_file_data("/proc/self/timens_offsets")
                .unwrap_or_default(),
            InodeBackend::MemFile(path) => read_mem_file(path.as_str()).unwrap_or_default(),
            InodeBackend::DevNull
            | InodeBackend::DevZero
            | InodeBackend::Console(_)
            | InodeBackend::Framebuffer(_)
            | InodeBackend::LoopControl
            | InodeBackend::LoopDevice(_) => Vec::new(),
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

    fn snapshot_arc(&self) -> Arc<Vec<u8>> {
        let inner = self.inner.exclusive_access();
        if let InodeBackend::Ext4File { data, .. } = &inner.backend {
            return Arc::clone(data);
        }
        drop(inner);
        Arc::new(self.snapshot())
    }

    fn seek(&self, offset: isize, whence: usize) -> Option<usize> {
        let mut inner = self.inner.exclusive_access();
        let size = match inner.backend.clone() {
            InodeBackend::Ext4File { data, .. } => data.len(),
            InodeBackend::TimensOffsets => virtual_file_data("/proc/self/timens_offsets")
                .map(|data| data.len())
                .unwrap_or(0),
            InodeBackend::MemFile(path) => {
                read_mem_file(path.as_str()).map(|v| v.len()).unwrap_or(0)
            }
            InodeBackend::DevNull
            | InodeBackend::DevZero
            | InodeBackend::Console(_)
            | InodeBackend::LoopControl
            | InodeBackend::LoopDevice(_) => 0,
            InodeBackend::Framebuffer(gpu) => gpu.framebuffer_len(),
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

    fn truncate(&self, len: usize) -> Option<()> {
        let mut inner = self.inner.exclusive_access();
        match inner.backend.clone() {
            InodeBackend::MemFile(path) => {
                resize_mem_file(path.as_str(), len);
            }
            InodeBackend::EasyFs(inode) => {
                if len == 0 {
                    inode.clear();
                } else {
                    let mut data = Vec::new();
                    let mut offset = 0usize;
                    let mut buffer = [0u8; 512];
                    while data.len() < len {
                        let want = (len - data.len()).min(buffer.len());
                        let n = inode.read_at(offset, &mut buffer[..want]);
                        if n == 0 {
                            break;
                        }
                        data.extend_from_slice(&buffer[..n]);
                        offset += n;
                    }
                    data.resize(len, 0);
                    inode.clear();
                    if !data.is_empty() {
                        inode.write_at(0, data.as_slice());
                    }
                }
            }
            InodeBackend::DevNull
            | InodeBackend::DevZero
            | InodeBackend::Console(_)
            | InodeBackend::Framebuffer(_)
            | InodeBackend::LoopControl
            | InodeBackend::LoopDevice(_) => {}
            InodeBackend::TimensOffsets | InodeBackend::Ext4File { .. } | InodeBackend::Dir(_) => {
                return None;
            }
        }
        if inner.offset > len {
            inner.offset = len;
        }
        Some(())
    }

    fn poll_events(&self) -> i16 {
        let is_console = matches!(self.inner.exclusive_access().backend, InodeBackend::Console(_));
        if is_console {
            let mut revents = POLLOUT;
            if super::stdio::tty_poll_readable() {
                revents |= POLLIN;
            }
            revents
        } else {
            let mut revents = 0i16;
            if self.readable() {
                revents |= POLLIN;
            }
            if self.writable() {
                revents |= POLLOUT;
            }
            revents
        }
    }

    fn mmap_frames(
        &self,
        offset: usize,
        page_count: usize,
    ) -> Option<Vec<Arc<crate::mm::FrameTracker>>> {
        let inner = self.inner.exclusive_access();
        let InodeBackend::Framebuffer(gpu) = &inner.backend else {
            return None;
        };
        if page_count == 0 || (offset & (crate::config::PAGE_SIZE - 1)) != 0 {
            return None;
        }
        let start_page = offset / crate::config::PAGE_SIZE;
        let end_page = start_page.checked_add(page_count)?;
        let frames = gpu.framebuffer_frames();
        if end_page > frames.len() {
            return None;
        }
        Some(frames[start_page..end_page].to_vec())
    }

    fn sync(&self) -> isize {
        let inner = self.inner.exclusive_access();
        if let InodeBackend::Framebuffer(gpu) = &inner.backend {
            let gpu = Arc::clone(gpu);
            drop(inner);
            return match gpu.flush() {
                Ok(()) => 0,
                Err(err) => err,
            };
        }
        0
    }
}

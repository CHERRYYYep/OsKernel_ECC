use crate::fs::{
    ext4, list_root_entries, make_pipe, mkdir_p, open_file, remove_path, rename_path, File,
    OpenFlags, StatMode,
};
use crate::mm::{translated_byte_buffer, translated_ref, translated_refmut, translated_str, UserBuffer};
use crate::sync::UPSafeCell;
use crate::task::{current_process, current_task, current_user_token};
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use lazy_static::*;

const AT_FDCWD: isize = -100;
const AT_EMPTY_PATH: u32 = 0x1000;
const AT_REMOVEDIR: u32 = 0x200;
const LINUX_O_WRONLY: u32 = 0x001;
const LINUX_O_RDWR: u32 = 0x002;
const LINUX_O_CREAT: u32 = 0x040;
const LINUX_O_TRUNC: u32 = 0x200;
const LINUX_O_APPEND: u32 = 0x400;
const LINUX_O_DIRECTORY: u32 = 0x10000;
const F_DUPFD: usize = 0;
const F_GETFD: usize = 1;
const F_SETFD: usize = 2;
const F_GETFL: usize = 3;
const F_SETFL: usize = 4;
const F_DUPFD_CLOEXEC: usize = 1030;

#[repr(C)]
struct IoVec {
    base: usize,
    len: usize,
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[repr(C)]
struct StatxTimestamp {
    sec: i64,
    nsec: u32,
    __reserved: i32,
}

#[repr(C)]
struct Statx {
    stx_mask: u32,
    stx_blksize: u32,
    stx_attributes: u64,
    stx_nlink: u32,
    stx_uid: u32,
    stx_gid: u32,
    stx_mode: u16,
    __spare0: u16,
    stx_ino: u64,
    stx_size: u64,
    stx_blocks: u64,
    stx_attributes_mask: u64,
    stx_atime: StatxTimestamp,
    stx_btime: StatxTimestamp,
    stx_ctime: StatxTimestamp,
    stx_mtime: StatxTimestamp,
    stx_rdev_major: u32,
    stx_rdev_minor: u32,
    stx_dev_major: u32,
    stx_dev_minor: u32,
    stx_mnt_id: u64,
    __spare2: u64,
    __spare3: [u64; 12],
}

struct MountEntry {
    _source: String,
    _fstype: String,
    _flags: usize,
}

lazy_static! {
    static ref MOUNT_TABLE: UPSafeCell<BTreeMap<String, MountEntry>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
}

fn normalize_path(path: &str) -> String {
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

fn join_path(base: &str, path: &str) -> String {
    if path.starts_with('/') {
        return normalize_path(path);
    }
    if base == "/" {
        normalize_path(&format!("/{}", path))
    } else {
        normalize_path(&format!("{}/{}", base, path))
    }
}

fn resolve_path(dirfd: usize, path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    if path.starts_with('/') {
        return Some(normalize_path(path));
    }
    let process = current_process();
    let inner = process.inner_exclusive_access();
    let base = if dirfd as isize == AT_FDCWD {
        inner.cwd.clone()
    } else {
        if dirfd >= inner.fd_table.len() {
            return None;
        }
        let file = inner.fd_table[dirfd].as_ref()?;
        if !file.is_dir() {
            return None;
        }
        file.path()?
    };
    Some(join_path(base.as_str(), path))
}

fn decode_open_flags(flags: u32) -> OpenFlags {
    let mut out = OpenFlags::empty();
    if (flags & LINUX_O_RDWR) != 0 {
        out |= OpenFlags::RDWR;
    } else if (flags & LINUX_O_WRONLY) != 0 {
        out |= OpenFlags::WRONLY;
    }
    if (flags & LINUX_O_CREAT) != 0 {
        out |= OpenFlags::CREATE;
    }
    if (flags & LINUX_O_TRUNC) != 0 {
        out |= OpenFlags::TRUNC;
    }
    if (flags & LINUX_O_DIRECTORY) != 0 {
        out |= OpenFlags::DIRECTORY;
    }
    out
}

fn inode_number(path: Option<&String>, fallback: u64) -> u64 {
    path.map(|path| {
        let hash = path
            .as_bytes()
            .iter()
            .fold(1u64, |acc, byte| acc.wrapping_mul(131).wrapping_add(*byte as u64));
        (hash & 0x7fff_ffff).max(1)
    })
    .unwrap_or(fallback)
}

fn make_kstat(file: &Arc<dyn File + Send + Sync>, fallback_ino: u64) -> Kstat {
    let path = file.path();
    let ext4_meta = path
        .as_ref()
        .and_then(|path| ext4::ext4_metadata(path.as_str()));
    let ino = inode_number(path.as_ref(), fallback_ino);
    let is_dir = ext4_meta.map(|meta| meta.is_dir).unwrap_or_else(|| file.is_dir());
    let size = ext4_meta
        .map(|meta| meta.len as i64)
        .unwrap_or_else(|| file.size() as i64);
    Kstat {
        st_dev: 1,
        st_ino: ino,
        st_mode: if is_dir {
            StatMode::DIR.bits() | 0o755
        } else {
            StatMode::FILE.bits() | 0o644
        },
        st_nlink: 1,
        st_uid: 0,
        st_gid: 0,
        st_rdev: 0,
        __pad: 0,
        st_size: size,
        st_blksize: 4096,
        __pad2: 0,
        st_blocks: ((size.max(0) as u64).div_ceil(512)) as i64,
        st_atime_sec: 0,
        st_atime_nsec: 0,
        st_mtime_sec: 0,
        st_mtime_nsec: 0,
        st_ctime_sec: 0,
        st_ctime_nsec: 0,
        __unused: [0; 2],
    }
}

fn write_kstat(token: usize, st_ptr: *mut u8, kstat: Kstat) {
    *translated_refmut(token, st_ptr as *mut Kstat) = kstat;
}
/// write syscall
pub fn sys_write(fd: usize, buf: *const u8, len: usize) -> isize {
    trace!(
        "kernel:pid[{}] sys_write",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    let token = current_user_token();
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if let Some(file) = &inner.fd_table[fd] {
        if !file.writable() {
            return -1;
        }
        let file = file.clone();
        // release current task TCB manually to avoid multi-borrow
        drop(inner);
        file.write(UserBuffer::new(translated_byte_buffer(token, buf, len))) as isize
    } else {
        -1
    }
}

/// writev syscall
pub fn sys_writev(fd: usize, iov: *const usize, iovcnt: usize) -> isize {
    if iov.is_null() || iovcnt > 1024 {
        return -1;
    }
    let token = current_user_token();
    let mut written = 0isize;
    for i in 0..iovcnt {
        let entry = translated_ref(token, unsafe { iov.add(i * 2) } as *const IoVec);
        if entry.len == 0 {
            continue;
        }
        let ret = sys_write(fd, entry.base as *const u8, entry.len);
        if ret < 0 {
            return if written > 0 { written } else { ret };
        }
        written += ret;
        if ret < entry.len as isize {
            break;
        }
    }
    written
}

/// readv syscall
pub fn sys_readv(fd: usize, iov: *const usize, iovcnt: usize) -> isize {
    if iov.is_null() || iovcnt > 1024 {
        return -1;
    }
    let token = current_user_token();
    let mut read_len = 0isize;
    for i in 0..iovcnt {
        let entry = translated_ref(token, unsafe { iov.add(i * 2) } as *const IoVec);
        if entry.len == 0 {
            continue;
        }
        let ret = sys_read(fd, entry.base as *const u8, entry.len);
        if ret < 0 {
            return if read_len > 0 { read_len } else { ret };
        }
        read_len += ret;
        if ret == 0 || ret < entry.len as isize {
            break;
        }
    }
    read_len
}

/// sendfile syscall.
pub fn sys_sendfile(out_fd: usize, in_fd: usize, offset: usize, count: usize) -> isize {
    if count == 0 {
        return 0;
    }
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if out_fd >= inner.fd_table.len() || in_fd >= inner.fd_table.len() {
        return -1;
    }
    let Some(out_file) = inner.fd_table[out_fd].as_ref().cloned() else {
        return -1;
    };
    let Some(in_file) = inner.fd_table[in_fd].as_ref().cloned() else {
        return -1;
    };
    if !out_file.writable() || !in_file.readable() {
        return -1;
    }
    drop(inner);

    let token = current_user_token();
    let saved_pos = if offset != 0 {
        let old = in_file.seek(0, 1);
        let new_pos = *translated_ref(token, offset as *const usize);
        if in_file.seek(new_pos as isize, 0).is_none() {
            return -1;
        }
        old
    } else {
        None
    };

    let mut total = 0usize;
    let mut kbuf = [0u8; 512];
    while total < count {
        let want = (count - total).min(kbuf.len());
        let read_slice = unsafe {
            core::slice::from_raw_parts_mut(kbuf.as_mut_ptr(), want)
        };
        let nread = in_file.read(UserBuffer::new(alloc::vec![read_slice]));
        if nread == 0 {
            break;
        }
        let write_slice = unsafe {
            core::slice::from_raw_parts_mut(kbuf.as_mut_ptr(), nread)
        };
        let nwritten = out_file.write(UserBuffer::new(alloc::vec![write_slice]));
        if nwritten == usize::MAX {
            break;
        }
        total += nwritten;
        if nwritten < nread {
            break;
        }
    }

    if offset != 0 {
        let cur = in_file.seek(0, 1).unwrap_or(0);
        *translated_refmut(token, offset as *mut usize) = cur;
        if let Some(old) = saved_pos {
            let _ = in_file.seek(old as isize, 0);
        }
    }
    total as isize
}
/// read syscall
pub fn sys_read(fd: usize, buf: *const u8, len: usize) -> isize {
    trace!(
        "kernel:pid[{}] sys_read",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    if len == 0 {
        return 0;
    }
    if buf.is_null() {
        return -1;
    }
    let token = current_user_token();
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if let Some(file) = &inner.fd_table[fd] {
        let file = file.clone();
        if !file.readable() {
            return -1;
        }
        // release current task TCB manually to avoid multi-borrow
        drop(inner);
        trace!("kernel: sys_read .. file.read");
        file.read(UserBuffer::new(translated_byte_buffer(token, buf, len))) as isize
    } else {
        -1
    }
}

/// pread64 syscall: read from a fixed file offset without changing fd offset.
pub fn sys_pread64(fd: usize, buf: *const u8, len: usize, offset: usize) -> isize {
    if len == 0 {
        return 0;
    }
    if buf.is_null() {
        return -1;
    }
    let token = current_user_token();
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    let Some(file) = inner.fd_table[fd].as_ref().cloned() else {
        return -1;
    };
    if !file.readable() {
        return -1;
    }
    drop(inner);
    let saved = file.seek(0, 1);
    if file.seek(offset as isize, 0).is_none() {
        return -1;
    }
    let nread = file.read(UserBuffer::new(translated_byte_buffer(token, buf, len)));
    if let Some(saved) = saved {
        let _ = file.seek(saved as isize, 0);
    }
    nread as isize
}

/// pwrite64 syscall: write at a fixed file offset without changing fd offset.
pub fn sys_pwrite64(fd: usize, buf: *const u8, len: usize, offset: usize) -> isize {
    if len == 0 {
        return 0;
    }
    if buf.is_null() {
        return -1;
    }
    let token = current_user_token();
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    let Some(file) = inner.fd_table[fd].as_ref().cloned() else {
        return -1;
    };
    if !file.writable() {
        return -1;
    }
    drop(inner);
    let saved = file.seek(0, 1);
    if file.seek(offset as isize, 0).is_none() {
        return -1;
    }
    let nwritten = file.write(UserBuffer::new(translated_byte_buffer(token, buf, len)));
    if let Some(saved) = saved {
        let _ = file.seek(saved as isize, 0);
    }
    if nwritten == usize::MAX {
        -1
    } else {
        nwritten as isize
    }
}

pub fn sys_lseek(fd: usize, offset: isize, whence: usize) -> isize {
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    let Some(file) = &inner.fd_table[fd] else {
        return -1;
    };
    let file = Arc::clone(file);
    drop(inner);
    file.seek(offset, whence).map(|pos| pos as isize).unwrap_or(-1)
}
/// open sys
pub fn sys_openat(_dirfd: usize, path: *const u8, flags: u32, _mode: u32) -> isize {
    trace!(
        "kernel:pid[{}] sys_open",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    let process = current_process();
    let token = current_user_token();
    let path = translated_str(token, path);
    let Some(path) = resolve_path(_dirfd, path.as_str()) else {
        return -1;
    };
    if let Some(inode) = open_file(path.as_str(), decode_open_flags(flags)) {
        if (flags & LINUX_O_APPEND) != 0 {
            let _ = inode.seek(0, 2);
        }
        let mut inner = process.inner_exclusive_access();
        let fd = inner.alloc_fd();
        inner.fd_table[fd] = Some(inode);
        fd as isize
    } else {
        -1
    }
}

/// readlinkat syscall.
pub fn sys_readlinkat(_dirfd: usize, path: *const u8, buf: *mut u8, bufsiz: usize) -> isize {
    if path.is_null() || buf.is_null() || bufsiz == 0 {
        return -1;
    }
    let token = current_user_token();
    let path = translated_str(token, path);
    let target = if path == "/proc/self/exe" {
        let process = current_process();
        let inner = process.inner_exclusive_access();
        if inner.exe_path.is_empty() {
            return -1;
        }
        inner.exe_path.clone()
    } else {
        return -1;
    };
    let bytes = target.as_bytes();
    let n = bytes.len().min(bufsiz);
    let user_buf = translated_byte_buffer(token, buf, n);
    let mut pos = 0usize;
    for slice in user_buf {
        if pos >= n {
            break;
        }
        let copy_len = (n - pos).min(slice.len());
        unsafe {
            core::ptr::copy_nonoverlapping(
                bytes[pos..pos + copy_len].as_ptr(),
                slice.as_ptr() as *mut u8,
                copy_len,
            );
        }
        pos += copy_len;
    }
    n as isize
}

/// ppoll syscall.
pub fn sys_ppoll(fds: *mut u8, nfds: usize, _timeout: usize, _sigmask: usize, _sigsetsize: usize) -> isize {
    if nfds == 0 {
        return 0;
    }
    if fds.is_null() {
        return -1;
    }
    let token = current_user_token();
    let mut ready = 0isize;
    for idx in 0..nfds {
        let pollfd = translated_refmut(
            token,
            unsafe { fds.add(idx * core::mem::size_of::<PollFd>()) } as *mut PollFd,
        );
        if pollfd.fd < 0 {
            pollfd.revents = 0;
            continue;
        }
        pollfd.revents = pollfd.events;
        ready += 1;
    }
    ready
}
/// close syscall
pub fn sys_close(fd: usize) -> isize {
    trace!(
        "kernel:pid[{}] sys_close",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if inner.fd_table[fd].is_none() {
        return -1;
    }
    inner.fd_table[fd].take();
    0
}
/// pipe syscall
pub fn sys_pipe(pipe: *mut u32) -> isize {
    trace!(
        "kernel:pid[{}] sys_pipe",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    if pipe.is_null() {
        return -1;
    }
    let process = current_process();
    let token = current_user_token();
    let mut inner = process.inner_exclusive_access();
    let (pipe_read, pipe_write) = make_pipe();
    let read_fd = inner.alloc_fd();
    inner.fd_table[read_fd] = Some(pipe_read);
    let write_fd = inner.alloc_fd();
    inner.fd_table[write_fd] = Some(pipe_write);
    *translated_refmut(token, pipe) = read_fd as u32;
    *translated_refmut(token, unsafe { pipe.add(1) }) = write_fd as u32;
    0
}
/// dup syscall
pub fn sys_dup(fd: usize) -> isize {
    trace!(
        "kernel:pid[{}] sys_dup",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if inner.fd_table[fd].is_none() {
        return -1;
    }
    let new_fd = inner.alloc_fd();
    inner.fd_table[new_fd] = Some(Arc::clone(inner.fd_table[fd].as_ref().unwrap()));
    new_fd as isize
}

pub fn sys_dup3(old: usize, new: usize) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if old >= inner.fd_table.len() || inner.fd_table[old].is_none() {
        return -1;
    }
    if old == new {
        return new as isize;
    }
    while inner.fd_table.len() <= new {
        inner.fd_table.push(None);
    }
    inner.fd_table[new] = Some(Arc::clone(inner.fd_table[old].as_ref().unwrap()));
    new as isize
}

/// fcntl syscall
pub fn sys_fcntl(fd: usize, cmd: usize, arg: usize) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() || inner.fd_table[fd].is_none() {
        return -1;
    }
    match cmd {
        F_DUPFD | F_DUPFD_CLOEXEC => {
            let file = Arc::clone(inner.fd_table[fd].as_ref().unwrap());
            let mut new_fd = arg;
            while new_fd < inner.fd_table.len() && inner.fd_table[new_fd].is_some() {
                new_fd += 1;
            }
            while inner.fd_table.len() <= new_fd {
                inner.fd_table.push(None);
            }
            inner.fd_table[new_fd] = Some(file);
            new_fd as isize
        }
        F_GETFD | F_SETFD | F_GETFL | F_SETFL => 0,
        _ => -1,
    }
}

pub fn sys_ioctl(fd: usize, request: usize, arg: usize) -> isize {
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() || inner.fd_table[fd].is_none() {
        return -1;
    }
    drop(inner);
    let write_len = match request {
        0x5413 => 8,        // TIOCGWINSZ
        0x8024_7009 => 36,  // RTC_RD_TIME
        _ => 0,
    };
    if arg != 0 && write_len != 0 {
        let token = current_user_token();
        let user_buf = translated_byte_buffer(token, arg as *mut u8, write_len);
        for slice in user_buf {
            unsafe { core::ptr::write_bytes(slice.as_ptr() as *mut u8, 0, slice.len()) };
        }
    }
    0
}

pub fn sys_getcwd(buf: *mut u8, len: usize) -> isize {
    if len == 0 {
        return -1;
    }
    let cwd = {
        let process = current_process();
        let cwd = process.inner_exclusive_access().cwd.clone();
        cwd
    };
    let bytes = cwd.as_bytes();
    if bytes.len() + 1 > len {
        return -1;
    }
    let token = current_user_token();
    let user_buf = translated_byte_buffer(token, buf, len);
    let mut written = 0usize;
    for b in bytes.iter().copied().chain(core::iter::once(0)) {
        let mut off = written;
        for slice in user_buf.iter() {
            if off < slice.len() {
                unsafe { (slice.as_ptr() as *mut u8).add(off).write(b) };
                break;
            }
            off -= slice.len();
        }
        written += 1;
    }
    buf as isize
}

pub fn sys_chdir(path: *const u8) -> isize {
    let token = current_user_token();
    let path = translated_str(token, path);
    let Some(path) = resolve_path(AT_FDCWD as usize, path.as_str()) else {
        return -1;
    };
    let Some(inode) = open_file(path.as_str(), OpenFlags::DIRECTORY) else {
        return -1;
    };
    if !inode.is_dir() {
        return -1;
    }
    current_process().inner_exclusive_access().cwd = path;
    0
}

pub fn sys_faccessat(dirfd: usize, path: *const u8, _mode: usize, _flags: usize) -> isize {
    if path.is_null() {
        return -1;
    }
    let token = current_user_token();
    let path = translated_str(token, path);
    let Some(path) = resolve_path(dirfd, path.as_str()) else {
        return -2;
    };
    if open_file(path.as_str(), OpenFlags::RDONLY).is_some() {
        0
    } else {
        -2
    }
}

pub fn sys_mkdirat(_dirfd: usize, _path: *const u8, _mode: u32) -> isize {
    let token = current_user_token();
    let path = translated_str(token, _path);
    let Some(path) = resolve_path(_dirfd, path.as_str()) else {
        return -1;
    };
    if mkdir_p(path.as_str()) { 0 } else { -1 }
}

/// list root directory entries into user buffer as '\n' separated text
pub fn sys_list_root(buf: *mut u8, len: usize) -> isize {
    let token = current_user_token();
    let mut user_buf = translated_byte_buffer(token, buf, len);
    let mut written = 0usize;
    for name in list_root_entries().iter() {
        for &b in name.as_bytes().iter().chain(core::iter::once(&b'\n')) {
            if written >= len {
                return written as isize;
            }
            let mut offset = written;
            for slice in user_buf.iter_mut() {
                if offset < slice.len() {
                    slice[offset] = b;
                    break;
                }
                offset -= slice.len();
            }
            written += 1;
        }
    }
    written as isize
}

const LINUX_DIRENT64_HDR_LEN: usize = 8 + 8 + 2 + 1;

#[repr(C)]
struct Kstat {
    st_dev: u64,
    st_ino: u64,
    st_mode: u32,
    st_nlink: u32,
    st_uid: u32,
    st_gid: u32,
    st_rdev: u64,
    __pad: u64,
    st_size: i64,
    st_blksize: i32,
    __pad2: i32,
    st_blocks: i64,
    st_atime_sec: i64,
    st_atime_nsec: i64,
    st_mtime_sec: i64,
    st_mtime_nsec: i64,
    st_ctime_sec: i64,
    st_ctime_nsec: i64,
    __unused: [u32; 2],
}

pub fn sys_getdents64(fd: usize, buf: *mut u8, len: usize) -> isize {
    if buf.is_null() || len == 0 {
        return -1;
    }
    let token = current_user_token();
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    let Some(file) = &inner.fd_table[fd] else {
        return -1;
    };
    let file = Arc::clone(file);
    drop(inner);
    let Some(mut entries) = file.list_dir() else {
        return -1;
    };
    if entries.is_empty() {
        entries.push(String::from("."));
    }
    let start_idx = file.dir_offset().unwrap_or(0);
    if start_idx >= entries.len() {
        return 0;
    }
    let mut kbuf = alloc::vec::Vec::new();
    let mut consumed = 0usize;
    for (idx, name) in entries.iter().enumerate().skip(start_idx) {
        let name_bytes = name.as_bytes();
        let reclen = LINUX_DIRENT64_HDR_LEN + name_bytes.len() + 1;
        let padded_reclen = (reclen + 7) & !7;
        if kbuf.len() + padded_reclen > len {
            break;
        }
        let entry_start = kbuf.len();
        let full = if let Some(base) = file.path() {
            if base == "/" {
                format!("/{}", name)
            } else {
                format!("{}/{}", base, name)
            }
        } else {
            name.clone()
        };
        let d_type = if let Some(entry) = open_file(full.as_str(), OpenFlags::DIRECTORY) {
            if entry.is_dir() { 4 } else { 8 }
        } else {
            8
        };
        kbuf.extend_from_slice(&((idx + 1) as u64).to_le_bytes());
        kbuf.extend_from_slice(&((entry_start + padded_reclen) as i64).to_le_bytes());
        kbuf.extend_from_slice(&(padded_reclen as u16).to_le_bytes());
        kbuf.push(d_type);
        kbuf.extend_from_slice(name_bytes);
        kbuf.push(0);
        if padded_reclen > reclen {
            kbuf.resize(kbuf.len() + (padded_reclen - reclen), 0);
        }
        consumed += 1;
    }
    file.set_dir_offset(start_idx + consumed);
    let user_buf = translated_byte_buffer(token, buf, kbuf.len());
    let copied: usize = user_buf.iter().map(|s| s.len()).sum();
    if copied < kbuf.len() {
        return -1;
    }
    let mut pos = 0usize;
    for slice in user_buf.iter() {
        if pos >= kbuf.len() {
            break;
        }
        let n = (kbuf.len() - pos).min(slice.len());
        unsafe {
            core::ptr::copy_nonoverlapping(
                kbuf[pos..pos + n].as_ptr(),
                slice.as_ptr() as *mut u8,
                n,
            );
        }
        pos += n;
    }
    kbuf.len() as isize
}

/// YOUR JOB: Implement fstat.
pub fn sys_fstat(fd: usize, st_ptr: *mut u8) -> isize {
    if st_ptr.is_null() {
        return -1;
    }
    let token = current_user_token();
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() || inner.fd_table[fd].is_none() {
        return -1;
    }
    let file = Arc::clone(inner.fd_table[fd].as_ref().unwrap());
    drop(inner);

    write_kstat(token, st_ptr, make_kstat(&file, fd as u64 + 1));
    0
}

pub fn sys_newfstatat(dirfd: usize, path: *const u8, st_ptr: *mut u8, flags: u32) -> isize {
    if st_ptr.is_null() {
        return -1;
    }
    let token = current_user_token();
    let raw_path = if path.is_null() {
        String::new()
    } else {
        translated_str(token, path)
    };
    let file = if raw_path.is_empty() && (flags & AT_EMPTY_PATH) != 0 {
        let process = current_process();
        let inner = process.inner_exclusive_access();
        if dirfd >= inner.fd_table.len() {
            return -1;
        }
        let Some(file) = &inner.fd_table[dirfd] else {
            return -2;
        };
        Arc::clone(file)
    } else {
        let Some(path) = resolve_path(dirfd, raw_path.as_str()) else {
            return -2;
        };
        let Some(file) = open_file(path.as_str(), OpenFlags::RDONLY) else {
            return -2;
        };
        file
    };
    write_kstat(token, st_ptr, make_kstat(&file, 1));
    0
}

pub fn sys_statx(dirfd: usize, path: *const u8, flags: u32, _mask: u32, statx_ptr: *mut u8) -> isize {
    if statx_ptr.is_null() {
        return -1;
    }
    let token = current_user_token();
    let raw_path = if path.is_null() {
        String::new()
    } else {
        translated_str(token, path)
    };
    let file = if raw_path.is_empty() && (flags & AT_EMPTY_PATH) != 0 {
        let process = current_process();
        let inner = process.inner_exclusive_access();
        if dirfd >= inner.fd_table.len() {
            return -1;
        }
        let Some(file) = &inner.fd_table[dirfd] else {
            return -2;
        };
        Arc::clone(file)
    } else {
        let Some(path) = resolve_path(dirfd, raw_path.as_str()) else {
            return -2;
        };
        let Some(file) = open_file(path.as_str(), OpenFlags::RDONLY) else {
            return -2;
        };
        file
    };
    let kstat = make_kstat(&file, 1);
    let statx = Statx {
        stx_mask: 0x17ff,
        stx_blksize: kstat.st_blksize as u32,
        stx_attributes: 0,
        stx_nlink: kstat.st_nlink,
        stx_uid: kstat.st_uid,
        stx_gid: kstat.st_gid,
        stx_mode: (kstat.st_mode & 0xffff) as u16,
        __spare0: 0,
        stx_ino: kstat.st_ino,
        stx_size: kstat.st_size.max(0) as u64,
        stx_blocks: kstat.st_blocks.max(0) as u64,
        stx_attributes_mask: 0,
        stx_atime: StatxTimestamp { sec: 0, nsec: 0, __reserved: 0 },
        stx_btime: StatxTimestamp { sec: 0, nsec: 0, __reserved: 0 },
        stx_ctime: StatxTimestamp { sec: 0, nsec: 0, __reserved: 0 },
        stx_mtime: StatxTimestamp { sec: 0, nsec: 0, __reserved: 0 },
        stx_rdev_major: 0,
        stx_rdev_minor: 0,
        stx_dev_major: 0,
        stx_dev_minor: 1,
        stx_mnt_id: 1,
        __spare2: 0,
        __spare3: [0; 12],
    };
    *translated_refmut(token, statx_ptr as *mut Statx) = statx;
    0
}

pub fn sys_utimensat(_dirfd: usize, path: *const u8, _times: usize, flags: u32) -> isize {
    let token = current_user_token();
    let raw_path = if path.is_null() {
        String::new()
    } else {
        translated_str(token, path)
    };
    if raw_path.is_empty() && (flags & AT_EMPTY_PATH) != 0 {
        return 0;
    }
    let Some(path) = resolve_path(_dirfd, raw_path.as_str()) else {
        return -1;
    };
    if open_file(path.as_str(), OpenFlags::RDONLY).is_none() {
        let _ = open_file(path.as_str(), OpenFlags::CREATE | OpenFlags::RDWR);
    }
    0
}

/// YOUR JOB: Implement linkat.
pub fn sys_linkat(_old_name: *const u8, _new_name: *const u8) -> isize {
    trace!(
        "kernel:pid[{}] sys_linkat NOT IMPLEMENTED",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    -1
}

/// YOUR JOB: Implement unlinkat.
pub fn sys_unlinkat(dirfd: usize, name: *const u8, flags: u32) -> isize {
    let token = current_user_token();
    let path = translated_str(token, name);
    let Some(path) = resolve_path(dirfd, path.as_str()) else {
        return -1;
    };
    if (flags & AT_REMOVEDIR) != 0 {
        let Some(inode) = open_file(path.as_str(), OpenFlags::DIRECTORY) else {
            return -1;
        };
        if !inode.is_dir() {
            return -1;
        }
    }
    if remove_path(path.as_str()) { 0 } else { -1 }
}

pub fn sys_renameat(olddirfd: usize, oldpath: *const u8, newdirfd: usize, newpath: *const u8) -> isize {
    let token = current_user_token();
    let old = translated_str(token, oldpath);
    let new = translated_str(token, newpath);
    let Some(old) = resolve_path(olddirfd, old.as_str()) else {
        return -1;
    };
    let Some(new) = resolve_path(newdirfd, new.as_str()) else {
        return -1;
    };
    if rename_path(old.as_str(), new.as_str()) { 0 } else { -1 }
}

pub fn sys_mount(
    special: *const u8,
    dir: *const u8,
    fstype: *const u8,
    flags: usize,
    _data: *const u8,
) -> isize {
    if dir.is_null() {
        return -1;
    }
    let token = current_user_token();
    let raw_dir = translated_str(token, dir);
    let Some(target) = resolve_path(AT_FDCWD as usize, raw_dir.as_str()) else {
        return -1;
    };
    let Some(inode) = open_file(target.as_str(), OpenFlags::DIRECTORY) else {
        return -1;
    };
    if !inode.is_dir() {
        return -1;
    }
    let source = if special.is_null() {
        String::new()
    } else {
        translated_str(token, special)
    };
    let fstype = if fstype.is_null() {
        String::new()
    } else {
        translated_str(token, fstype)
    };
    let mut table = MOUNT_TABLE.exclusive_access();
    if table.contains_key(target.as_str()) {
        return -1;
    }
    table.insert(
        target,
        MountEntry {
            _source: source,
            _fstype: fstype,
            _flags: flags,
        },
    );
    0
}

pub fn sys_umount2(special: *const u8, _flags: usize) -> isize {
    if special.is_null() {
        return -1;
    }
    let token = current_user_token();
    let raw_target = translated_str(token, special);
    let Some(target) = resolve_path(AT_FDCWD as usize, raw_target.as_str()) else {
        return -1;
    };
    let mut table = MOUNT_TABLE.exclusive_access();
    if table.remove(target.as_str()).is_some() {
        0
    } else {
        -1
    }
}

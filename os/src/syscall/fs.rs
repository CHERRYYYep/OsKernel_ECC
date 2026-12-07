use crate::drivers::gpu_device;
use crate::fs::{
    chmod_path, chown_path, create_metadata, dirent_type, fb_fix_screeninfo, fb_var_screeninfo,
    file_metadata, is_busybox_applet_path, link_path, make_pipe, mkdir_p, open_file, readlink_path,
    remove_path, rename_path, resolve_symlink_path, symlink_path, tty_get_termios, tty_get_winsize,
    tty_set_termios, tty_set_winsize, FbFixScreenInfo, FbVarScreenInfo, File, KernelTermios,
    OpenFlags, StatMode, Winsize, FBIOGET_FSCREENINFO, FBIOGET_VSCREENINFO, FBIOPAN_DISPLAY,
    FBIOPUT_VSCREENINFO, POLLERR, POLLHUP, POLLIN, POLLNVAL, POLLOUT,
};
use crate::fs::ext4;
use crate::mm::{
    ensure_current_user_range_writable, translated_byte_buffer, translated_ref, translated_refmut,
    translated_str, translated_writable_byte_buffer, PageTable, UserBuffer, VirtAddr,
};
use crate::sync::UPSafeCell;
use crate::task::{
    current_process, current_task, current_user_token, suspend_current_and_run_next, MAX_FD,
};
use crate::timer::get_time_us;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use lazy_static::*;

const AT_FDCWD: isize = -100;
const AT_EACCESS: usize = 0x200;
const AT_EMPTY_PATH: u32 = 0x1000;
const AT_REMOVEDIR: u32 = 0x200;
const MS_RDONLY: usize = 1;
const MS_REMOUNT: usize = 32;
const F_OK: usize = 0;
const X_OK: usize = 1;
const W_OK: usize = 2;
const R_OK: usize = 4;
const S_IFMT: u32 = 0o170000;
const S_IFIFO: u32 = 0o010000;
const S_IFREG: u32 = 0o100000;
const S_IFBLK: u32 = 0o060000;
const LINUX_O_WRONLY: u32 = 0x001;
const LINUX_O_RDWR: u32 = 0x002;
const LINUX_O_CREAT: u32 = 0x040;
const LINUX_O_TRUNC: u32 = 0x200;
const LINUX_O_APPEND: u32 = 0x400;
const LINUX_O_NONBLOCK: u32 = 0x800;
const LINUX_O_DIRECTORY: u32 = 0x10000;
const LINUX_O_NOATIME: u32 = 0x40000;
const LINUX_O_CLOEXEC: u32 = 0x80000;
const LINUX_O_TMPFILE: u32 = 0x400000;
const F_DUPFD: usize = 0;
const F_GETFD: usize = 1;
const F_SETFD: usize = 2;
const F_GETFL: usize = 3;
const F_SETFL: usize = 4;
const F_GETLK: usize = 5;
const F_SETLK: usize = 6;
const F_SETLKW: usize = 7;
const F_DUPFD_CLOEXEC: usize = 1030;
const SEEK_SET: i16 = 0;
const SEEK_CUR: i16 = 1;
const SEEK_END: i16 = 2;
const EINTR: isize = -4;
const EBADF: isize = -9;
const EAGAIN: isize = -11;
const EACCES: isize = -13;
const EEXIST: isize = -17;
const EFAULT: isize = -14;
const ENXIO: isize = -6;
const ENOTDIR: isize = -20;
const EINVAL: isize = -22;
const ENOTTY: isize = -25;
const ENOENT: isize = -2;
const EROFS: isize = -30;
const ELOOP: isize = -40;
const ENAMETOOLONG: isize = -36;
const ERANGE: isize = -34;
const ENODEV: isize = -19;
const EMFILE: isize = -24;
const EINPROGRESS: isize = -115;
const AF_INET: usize = 2;
const SOCK_STREAM: usize = 1;
const SOCK_DGRAM: usize = 2;
const SOCK_NONBLOCK: usize = 0x800;
const SOCK_CLOEXEC: usize = 0x80000;
const F_RDLCK: i16 = 0;
const F_WRLCK: i16 = 1;
const F_UNLCK: i16 = 2;
const TCGETS: usize = 0x5401;
// Linux/RISC-V TCGETS uses the kernel asm-generic termios layout, not glibc's
// public struct termios. The kernel ABI has NCCS=19 and is 36 bytes.
const KERNEL_TERMIOS_SIZE: usize = 36;
const TCSETS: usize = 0x5402;
const TCSETSW: usize = 0x5403;
const TCSETSF: usize = 0x5404;
const TIOCSCTTY: usize = 0x540E;
const TIOCGPGRP: usize = 0x540F;
const TIOCSPGRP: usize = 0x5410;
const TIOCGWINSZ: usize = 0x5413;
const TIOCSWINSZ: usize = 0x5414;
const RTC_RD_TIME: usize = 0x8024_7009;
const LOOP_SET_FD: usize = 0x4C00;
const LOOP_CLR_FD: usize = 0x4C01;
const LOOP_SET_STATUS: usize = 0x4C02;
const LOOP_GET_STATUS: usize = 0x4C03;
const LOOP_CTL_GET_FREE: usize = 0x4C82;
const BLKGETSIZE64: usize = 0x8008_1272;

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

#[derive(Clone, Copy)]
#[repr(C)]
struct Flock {
    l_type: i16,
    l_whence: i16,
    l_start: i64,
    l_len: i64,
    l_pid: i32,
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

#[repr(C)]
struct StatFs {
    f_type: usize,
    f_bsize: usize,
    f_blocks: usize,
    f_bfree: usize,
    f_bavail: usize,
    f_files: usize,
    f_ffree: usize,
    f_fsid: [i32; 2],
    f_namelen: usize,
    f_frsize: usize,
    f_flags: usize,
    f_spare: [usize; 4],
}

struct SocketFile {
    id: usize,
}

struct SocketState {
    kind: usize,
    port: u16,
    recvq: Vec<Vec<u8>>,
    listening: bool,
    pending: Vec<usize>,
}

#[derive(Clone, Copy)]
struct LoopDeviceState {
    attached: bool,
    size: usize,
}

#[derive(Clone, Copy)]
struct FileLockEntry {
    owner: i32,
    l_type: i16,
    start: i64,
    len: i64,
}

struct MountEntry {
    source: String,
    fstype: String,
    flags: usize,
}

lazy_static! {
    static ref MOUNT_TABLE: UPSafeCell<BTreeMap<String, MountEntry>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
    static ref TMPFILE_COUNTER: UPSafeCell<usize> = unsafe { UPSafeCell::new(0) };
    static ref FILE_TIMES: UPSafeCell<BTreeMap<String, FileTimes>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
    static ref FILE_LOCKS: UPSafeCell<BTreeMap<String, Vec<FileLockEntry>>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
    static ref LOOP_DEVICES: UPSafeCell<BTreeMap<usize, LoopDeviceState>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
    static ref SOCKETS: UPSafeCell<BTreeMap<usize, SocketState>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
    static ref NEXT_SOCKET_ID: UPSafeCell<usize> = unsafe { UPSafeCell::new(1) };
    static ref NEXT_SOCKET_PORT: UPSafeCell<u16> = unsafe { UPSafeCell::new(40000) };
}

#[derive(Clone, Copy, Default)]
struct FileTimes {
    atime_sec: i64,
    atime_nsec: i64,
    mtime_sec: i64,
    mtime_nsec: i64,
}

#[repr(C)]
struct FsTimeSpec {
    sec: i64,
    nsec: i64,
}

impl File for SocketFile {
    fn readable(&self) -> bool {
        true
    }

    fn writable(&self) -> bool {
        true
    }

    fn read(&self, mut buf: UserBuffer) -> usize {
        let mut sockets = SOCKETS.exclusive_access();
        let Some(state) = sockets.get_mut(&self.id) else {
            return 0;
        };
        let Some(data) = state.recvq.pop() else {
            return 0;
        };
        let mut copied = 0usize;
        for slice in buf.buffers.iter_mut() {
            if copied >= data.len() {
                break;
            }
            let n = (data.len() - copied).min(slice.len());
            slice[..n].copy_from_slice(&data[copied..copied + n]);
            copied += n;
        }
        copied
    }

    fn write(&self, buf: UserBuffer) -> usize {
        buf.buffers.iter().map(|slice| slice.len()).sum()
    }

    fn path(&self) -> Option<String> {
        Some(format!("socket:{}", self.id))
    }
}

fn allocate_socket(kind: usize) -> Arc<dyn File + Send + Sync> {
    let mut next = NEXT_SOCKET_ID.exclusive_access();
    let id = *next;
    *next += 1;
    SOCKETS.exclusive_access().insert(
        id,
        SocketState {
            kind,
            port: 0,
            recvq: Vec::new(),
            listening: false,
            pending: Vec::new(),
        },
    );
    Arc::new(SocketFile { id })
}

fn socket_id(file: &Arc<dyn File + Send + Sync>) -> Option<usize> {
    file.path().and_then(|path| {
        path.strip_prefix("socket:")
            .and_then(|id| id.parse::<usize>().ok())
    })
}

fn next_socket_port() -> u16 {
    let mut port = NEXT_SOCKET_PORT.exclusive_access();
    let out = *port;
    *port = port.wrapping_add(1).max(40000);
    out
}

fn read_sockaddr_port(token: usize, addr: usize) -> u16 {
    if addr == 0 {
        return 0;
    }
    let bytes = translated_byte_buffer(token, addr as *const u8, 4);
    let mut raw = [0u8; 4];
    let mut pos = 0usize;
    for slice in bytes {
        let n = (4 - pos).min(slice.len());
        raw[pos..pos + n].copy_from_slice(&slice[..n]);
        pos += n;
        if pos == 4 {
            break;
        }
    }
    u16::from_be_bytes([raw[2], raw[3]])
}

fn write_sockaddr_in(token: usize, addr: usize, addrlen: usize, port: u16) {
    if addr == 0 {
        return;
    }
    let n = addrlen.min(16);
    let mut raw = [0u8; 16];
    raw[0..2].copy_from_slice(&(AF_INET as u16).to_le_bytes());
    raw[2..4].copy_from_slice(&port.to_be_bytes());
    raw[4..8].copy_from_slice(&0x7f00_0001u32.to_be_bytes());
    let user_buf = translated_writable_byte_buffer(token, addr as *mut u8, n);
    let mut pos = 0usize;
    for slice in user_buf {
        if pos >= n {
            break;
        }
        let copy_len = (n - pos).min(slice.len());
        unsafe {
            core::ptr::copy_nonoverlapping(
                raw[pos..pos + copy_len].as_ptr(),
                slice.as_ptr() as *mut u8,
                copy_len,
            );
        }
        pos += copy_len;
    }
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

fn validate_path_string(path: &str) -> isize {
    const PATH_MAX: usize = 4096;
    const NAME_MAX: usize = 255;
    if path.len() >= PATH_MAX
        || path
            .split('/')
            .any(|component| component.as_bytes().len() > NAME_MAX)
    {
        return ENAMETOOLONG;
    }
    0
}

fn check_user_cstr_readable(token: usize, ptr: *const u8) -> isize {
    if ptr.is_null() {
        return EFAULT;
    }
    const USER_LOW_HALF_TOP: usize = 1usize << 38;
    let page_table = PageTable::from_token(token);
    let mut va = ptr as usize;
    for _ in 0..4096 {
        if va >= USER_LOW_HALF_TOP {
            return EFAULT;
        }
        let virt = VirtAddr::from(va);
        let Some(pte) = page_table.translate(virt.floor()) else {
            return EFAULT;
        };
        if !pte.readable() {
            return EFAULT;
        }
        let Some(pa) = page_table.translate_va(virt) else {
            return EFAULT;
        };
        let byte: u8 = *(pa.get_mut());
        if byte == 0 {
            return 0;
        }
        va += 1;
    }
    ENAMETOOLONG
}

fn check_user_range(token: usize, ptr: usize, len: usize, write: bool) -> isize {
    if ptr == 0 {
        return EFAULT;
    }
    let Some(end) = ptr.checked_add(len) else {
        return EFAULT;
    };
    const USER_LOW_HALF_TOP: usize = 1usize << 38;
    if end > USER_LOW_HALF_TOP {
        return EFAULT;
    }
    if write && !ensure_current_user_range_writable(token, ptr, len) {
        return EFAULT;
    }
    let page_table = PageTable::from_token(token);
    let mut va = ptr;
    while va < end {
        let virt = VirtAddr::from(va);
        let Some(pte) = page_table.translate(virt.floor()) else {
            return EFAULT;
        };
        if !pte.readable() || (write && !pte.writable()) {
            return EFAULT;
        }
        let next = (va + 4096) & !4095;
        va = next.max(va + 1);
    }
    0
}

fn permission_bits(path: &str, default_mode: u32) -> u32 {
    file_metadata(path)
        .map(|meta| meta.mode & 0o777)
        .unwrap_or(default_mode & 0o777)
}

fn effective_permission_bits(path: &str, uid: u32, gid: u32, default_mode: u32) -> u32 {
    if let Some(meta) = file_metadata(path) {
        let mode = meta.mode & 0o777;
        if uid == meta.uid {
            (mode >> 6) & 0o7
        } else if gid == meta.gid {
            (mode >> 3) & 0o7
        } else {
            mode & 0o7
        }
    } else {
        default_mode & 0o7
    }
}

fn path_exists(path: &str) -> bool {
    open_file(path, OpenFlags::RDONLY).is_some()
}

fn path_is_dir(path: &str) -> bool {
    open_file(path, OpenFlags::DIRECTORY).is_some()
}

fn path_has_nondir_prefix(path: &str) -> bool {
    let mut prefix = String::new();
    let components: Vec<&str> = path.split('/').filter(|component| !component.is_empty()).collect();
    for component in components.iter().take(components.len().saturating_sub(1)) {
        prefix.push('/');
        prefix.push_str(component);
        if path_exists(prefix.as_str()) && !path_is_dir(prefix.as_str()) {
            return true;
        }
    }
    false
}

fn mounted_readonly(path: &str) -> bool {
    let path = normalize_path(path);
    MOUNT_TABLE
        .exclusive_access()
        .iter()
        .any(|(mount_point, entry)| {
            (entry.flags & MS_RDONLY) != 0
                && (path == *mount_point || path.starts_with(format!("{}/", mount_point).as_str()))
        })
}

fn check_search_permission(path: &str, uid: u32, gid: u32) -> isize {
    if uid == 0 || path == "/" {
        return 0;
    }
    let mut prefix = String::new();
    for component in path.split('/').filter(|component| !component.is_empty()) {
        prefix.push('/');
        prefix.push_str(component);
        if prefix == path {
            break;
        }
        if !path_is_dir(prefix.as_str()) {
            return -2;
        }
        let bits = effective_permission_bits(prefix.as_str(), uid, gid, 0o755);
        if (bits & X_OK as u32) == 0 {
            return EACCES;
        }
    }
    0
}

fn check_access_permission(path: &str, mode: usize, uid: u32, gid: u32) -> isize {
    if (mode & !(R_OK | W_OK | X_OK)) != 0 {
        return EINVAL;
    }
    let Some(resolved_path) = resolve_symlink_path(path) else {
        return ELOOP;
    };
    let path = resolved_path.as_str();
    if path_has_nondir_prefix(path) {
        return ENOTDIR;
    }
    if !path_exists(path) {
        return -2;
    }
    let search = check_search_permission(path, uid, gid);
    if search != 0 {
        return search;
    }
    if mode == F_OK {
        return 0;
    }
    if (mode & W_OK) != 0 && mounted_readonly(path) {
        return EROFS;
    }
    let is_dir = path_is_dir(path);
    let default_mode = stat_ext4_metadata(path)
        .map(|meta| meta.mode & 0o7777)
        .unwrap_or_else(|| {
            if is_dir || is_busybox_applet_path(path) {
                0o755
            } else {
                0o644
            }
        });
    let mode_bits = permission_bits(path, default_mode);
    if uid == 0 {
        if (mode & X_OK) != 0 && (mode_bits & 0o111) == 0 {
            return EACCES;
        }
        return 0;
    }
    let bits = effective_permission_bits(path, uid, gid, default_mode);
    if (mode & R_OK) != 0 && (bits & R_OK as u32) == 0 {
        return EACCES;
    }
    if (mode & W_OK) != 0 && (bits & W_OK as u32) == 0 {
        return EACCES;
    }
    if (mode & X_OK) != 0 && (bits & X_OK as u32) == 0 {
        return EACCES;
    }
    0
}

fn apply_umask(mode: u32, umask: u32) -> u32 {
    mode & 0o7777 & !(umask & 0o777)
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
        let hash = path.as_bytes().iter().fold(1u64, |acc, byte| {
            acc.wrapping_mul(131).wrapping_add(*byte as u64)
        });
        (hash & 0x7fff_ffff).max(1)
    })
    .unwrap_or(fallback)
}

fn stat_ext4_metadata(path: &str) -> Option<ext4::Ext4Meta> {
    ext4::ext4_metadata(path)
}

fn is_tty_path(path: &str) -> bool {
    matches!(
        path,
        "/dev/tty" | "/dev/console" | "/dev/ttyS0" | "/dev/stdin" | "/dev/stdout" | "/dev/stderr"
    )
}

fn make_kstat(file: &Arc<dyn File + Send + Sync>, fallback_ino: u64) -> Kstat {
    let path = file.path();
    let ext4_meta = path
        .as_ref()
        .and_then(|path| stat_ext4_metadata(path.as_str()));
    let ino = inode_number(path.as_ref(), fallback_ino);
    let is_dir = ext4_meta
        .map(|meta| meta.is_dir)
        .unwrap_or_else(|| file.is_dir());
    let size = ext4_meta
        .map(|meta| meta.len as i64)
        .unwrap_or_else(|| file.size() as i64);
    let times = path
        .as_ref()
        .and_then(|path| FILE_TIMES.exclusive_access().get(path.as_str()).copied())
        .unwrap_or_default();
    let meta = path.as_ref().and_then(|path| file_metadata(path.as_str()));
    let default_perms = if path.as_deref().map(is_tty_path).unwrap_or(false)
        || matches!(
            path.as_deref(),
            Some("/dev/null" | "/dev/zero" | "/dev/fb0" | "/dev/loop-control" | "/dev/loop0")
        )
    {
        0o666
    } else if let Some(ext4_meta) = ext4_meta {
        ext4_meta.mode & 0o7777
    } else if is_dir {
        0o755
    } else {
        0o644
    };
    let meta_mode = meta.map(|meta| meta.mode);
    let mode_type = meta_mode.map(|mode| mode & S_IFMT).unwrap_or(0);
    let mode_perm = meta_mode.map(|mode| mode & 0o7777).unwrap_or(default_perms);
    let file_type = if mode_type != 0 {
        mode_type
    } else if matches!(path.as_deref(), Some("/dev/loop0")) {
        S_IFBLK
    } else if path.as_deref().map(is_tty_path).unwrap_or(false)
        || matches!(
        path.as_deref(),
        Some(
            "/dev/null"
                | "/dev/zero"
                | "/dev/fb0"
                | "/dev/loop-control"
                | "/dev/tty"
                | "/dev/console"
        )
    ) {
        StatMode::CHR.bits()
    } else if is_dir {
        StatMode::DIR.bits()
    } else {
        StatMode::FILE.bits()
    };
    Kstat {
        st_dev: 1,
        st_ino: ino,
        st_mode: file_type | mode_perm,
        st_nlink: meta.map(|meta| meta.nlink).unwrap_or(1),
        st_uid: meta.map(|meta| meta.uid).unwrap_or(0),
        st_gid: meta.map(|meta| meta.gid).unwrap_or(0),
        st_rdev: 0,
        __pad: 0,
        st_size: size,
        st_blksize: 4096,
        __pad2: 0,
        st_blocks: ((size.max(0) as u64).div_ceil(512)) as i64,
        st_atime_sec: times.atime_sec,
        st_atime_nsec: times.atime_nsec,
        st_mtime_sec: times.mtime_sec,
        st_mtime_nsec: times.mtime_nsec,
        st_ctime_sec: times.mtime_sec,
        st_ctime_nsec: times.mtime_nsec,
        __unused: [0; 2],
    }
}

fn write_statfs(token: usize, ptr: *mut u8) {
    *translated_refmut(token, ptr as *mut StatFs) = StatFs {
        f_type: 0xEF53,
        f_bsize: 4096,
        f_blocks: 1024,
        f_bfree: 512,
        f_bavail: 512,
        f_files: 1024,
        f_ffree: 512,
        f_fsid: [0; 2],
        f_namelen: 255,
        f_frsize: 4096,
        f_flags: 0,
        f_spare: [0; 4],
    };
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
        EBADF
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
        let read_slice = unsafe { core::slice::from_raw_parts_mut(kbuf.as_mut_ptr(), want) };
        let nread = in_file.read(UserBuffer::new(alloc::vec![read_slice]));
        if nread == 0 {
            break;
        }
        let write_slice = unsafe { core::slice::from_raw_parts_mut(kbuf.as_mut_ptr(), nread) };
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
        let nonblock = (inner.fd_flags.get(fd).copied().unwrap_or(0) & LINUX_O_NONBLOCK) != 0;
        if !file.readable() {
            return -1;
        }
        // release current task TCB manually to avoid multi-borrow
        drop(inner);
        if nonblock && (file.poll_events() & (POLLIN | POLLHUP | POLLERR)) == 0 {
            return EAGAIN;
        }
        trace!("kernel: sys_read .. file.read");
        file.read(UserBuffer::new(translated_writable_byte_buffer(
            token,
            buf as *mut u8,
            len,
        ))) as isize
    } else {
        EBADF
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
    let nread = file.read(UserBuffer::new(translated_writable_byte_buffer(
        token,
        buf as *mut u8,
        len,
    )));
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
    file.seek(offset, whence)
        .map(|pos| pos as isize)
        .unwrap_or(-1)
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
    if !path.starts_with('/') && _dirfd as isize != AT_FDCWD {
        let inner = process.inner_exclusive_access();
        if _dirfd >= inner.fd_table.len() || inner.fd_table[_dirfd].is_none() {
            return EBADF;
        }
        if !inner.fd_table[_dirfd].as_ref().unwrap().is_dir() {
            return ENOTDIR;
        }
    }
    let Some(path) = resolve_path(_dirfd, path.as_str()) else {
        return -1;
    };
    if (flags & LINUX_O_NOATIME) != 0 && process.inner_exclusive_access().euid != 0 {
        return -1;
    }
    let is_tmpfile = (flags & LINUX_O_TMPFILE) != 0;
    let path = if is_tmpfile {
        if open_file(path.as_str(), OpenFlags::DIRECTORY).is_none() {
            return -1;
        }
        let mut counter = TMPFILE_COUNTER.exclusive_access();
        let tmp_path = if path == "/" {
            format!("/.tmpfile{}", *counter)
        } else {
            format!("{}/.tmpfile{}", path, *counter)
        };
        *counter += 1;
        tmp_path
    } else {
        path
    };
    let open_flags = if is_tmpfile {
        OpenFlags::RDWR | OpenFlags::CREATE | OpenFlags::TRUNC
    } else {
        decode_open_flags(flags)
    };
    let existed_before = if !is_tmpfile && (flags & LINUX_O_CREAT) != 0 {
        open_file(path.as_str(), OpenFlags::RDONLY).is_some()
    } else {
        true
    };
    if let Some(inode) = open_file(path.as_str(), open_flags) {
        if !existed_before {
            let (uid, gid, umask) = {
                let inner = process.inner_exclusive_access();
                (inner.euid, inner.egid, inner.umask)
            };
            let mode = apply_umask(_mode, umask);
            create_metadata(path.as_str(), mode);
            let _ = chmod_path(path.as_str(), mode);
            let _ = chown_path(path.as_str(), uid, gid);
        }
        if (flags & LINUX_O_APPEND) != 0 {
            let _ = inode.seek(0, 2);
        }
        let mut inner = process.inner_exclusive_access();
        let Some(fd) = inner.alloc_fd() else {
            return EMFILE;
        };
        while inner.fd_flags.len() <= fd {
            inner.fd_flags.push(0);
        }
        inner.fd_flags[fd] = if is_tmpfile {
            (flags & !0x3) | LINUX_O_RDWR
        } else {
            flags
        };
        inner.fd_table[fd] = Some(inode);
        fd as isize
    } else if path == "/dev/fb0" {
        ENODEV
    } else {
        -2
    }
}

/// readlinkat syscall.
pub fn sys_readlinkat(_dirfd: usize, path: *const u8, buf: *mut u8, bufsiz: usize) -> isize {
    if path.is_null() || buf.is_null() || bufsiz == 0 {
        return EFAULT;
    }
    let token = current_user_token();
    let raw_path = translated_str(token, path);
    let Some(path) = resolve_path(_dirfd, raw_path.as_str()) else {
        return ENOENT;
    };
    let target = if let Some(target) = readlink_path(path.as_str()) {
        target
    } else {
        if open_file(path.as_str(), OpenFlags::RDONLY).is_some() {
            return EINVAL;
        }
        return ENOENT;
    };
    let bytes = target.as_bytes();
    let n = bytes.len().min(bufsiz);
    let user_buf = translated_writable_byte_buffer(token, buf, n);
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

#[repr(C)]
#[derive(Clone, Copy)]
struct PollTimeSpec {
    tv_sec: isize,
    tv_nsec: isize,
}

/// ppoll syscall with real fd readiness (`File::poll_events`), timeout
/// handling, temporary signal mask swap, and `-EINTR` signal interruption.
pub fn sys_ppoll(
    fds: *mut u8,
    nfds: usize,
    timeout: usize,
    sigmask: usize,
    sigsetsize: usize,
) -> isize {
    const UNBLOCKABLE_MASK: usize = (1usize << (9 - 1)) | (1usize << (19 - 1));
    if nfds > MAX_FD * 4 {
        return EINVAL;
    }
    let token = current_user_token();
    if nfds > 0 {
        let Some(total_bytes) = nfds.checked_mul(core::mem::size_of::<PollFd>()) else {
            return EINVAL;
        };
        let valid = check_user_range(token, fds as usize, total_bytes, true);
        if valid != 0 {
            return valid;
        }
    }
    let deadline_us = if timeout != 0 {
        let valid = check_user_range(token, timeout, core::mem::size_of::<PollTimeSpec>(), false);
        if valid != 0 {
            return valid;
        }
        let ts = *translated_ref(token, timeout as *const PollTimeSpec);
        if ts.tv_sec < 0 || ts.tv_nsec < 0 || ts.tv_nsec >= 1_000_000_000 {
            return EINVAL;
        }
        let dur_us = (ts.tv_sec as usize)
            .saturating_mul(1_000_000)
            .saturating_add((ts.tv_nsec as usize) / 1_000);
        Some(get_time_us().saturating_add(dur_us))
    } else {
        None
    };

    let saved_sigmask = if sigmask != 0 {
        if sigsetsize != core::mem::size_of::<usize>() {
            return EINVAL;
        }
        let valid = check_user_range(token, sigmask, core::mem::size_of::<usize>(), false);
        if valid != 0 {
            return valid;
        }
        let new_mask = *translated_ref(token, sigmask as *const usize) & !UNBLOCKABLE_MASK;
        let process = current_process();
        let mut inner = process.inner_exclusive_access();
        let old_mask = inner.sigmask;
        inner.sigmask = new_mask;
        Some(old_mask)
    } else {
        None
    };

    let result = loop {
        let mut ready = 0isize;
        let mut poll_entries: Vec<(i32, i16)> = Vec::with_capacity(nfds);
        for idx in 0..nfds {
            let pfd = translated_ref(
                token,
                unsafe { fds.add(idx * core::mem::size_of::<PollFd>()) } as *const PollFd,
            );
            poll_entries.push((pfd.fd, pfd.events));
        }

        let files: Vec<Option<Arc<dyn File + Send + Sync>>> = {
            let process = current_process();
            let inner = process.inner_exclusive_access();
            poll_entries
                .iter()
                .map(|&(fd, _)| {
                    if fd < 0 {
                        None
                    } else {
                        inner.fd_table.get(fd as usize).and_then(|opt| opt.clone())
                    }
                })
                .collect()
        };

        for (idx, (&(fd, events), file_opt)) in poll_entries.iter().zip(files.iter()).enumerate() {
            let revents = if fd < 0 {
                0
            } else if let Some(file) = file_opt {
                let avail = file.poll_events();
                (avail & (events & (POLLIN | POLLOUT))) | (avail & (POLLERR | POLLHUP))
            } else {
                POLLNVAL
            };
            let pfd = translated_refmut(
                token,
                unsafe { fds.add(idx * core::mem::size_of::<PollFd>()) } as *mut PollFd,
            );
            pfd.revents = revents;
            if revents != 0 {
                ready += 1;
            }
        }

        if ready > 0 {
            break ready;
        }
        let interrupted = {
            let process = current_process();
            let inner = process.inner_exclusive_access();
            let pending = inner.signals.bits() as usize;
            (pending & !inner.sigmask) != 0
        };
        if interrupted {
            break EINTR;
        }
        if let Some(dl) = deadline_us {
            if get_time_us() >= dl {
                break 0;
            }
        }
        suspend_current_and_run_next();
    };

    if let Some(old_mask) = saved_sigmask {
        current_process().inner_exclusive_access().sigmask = old_mask;
    }
    result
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
        return EBADF;
    }
    if inner.fd_table[fd].is_none() {
        return EBADF;
    }
    let file = inner.fd_table[fd].take().unwrap();
    if fd < inner.fd_flags.len() {
        inner.fd_flags[fd] = 0;
    }
    let owner = process.getpid() as i32;
    let path = fcntl_lock_path(&file, fd);
    drop(inner);
    remove_owned_file_locks(path.as_str(), owner);
    0
}
/// pipe2 syscall
pub fn sys_pipe(pipe: *mut u32, flags: u32) -> isize {
    trace!(
        "kernel:pid[{}] sys_pipe",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    if pipe.is_null() {
        return EFAULT;
    }
    let allowed = LINUX_O_NONBLOCK | LINUX_O_CLOEXEC;
    if (flags & !allowed) != 0 {
        return EINVAL;
    }
    let process = current_process();
    let token = current_user_token();
    let mut inner = process.inner_exclusive_access();
    let (pipe_read, pipe_write) = make_pipe();
    let Some(read_fd) = inner.alloc_fd() else {
        return EMFILE;
    };
    while inner.fd_flags.len() <= read_fd {
        inner.fd_flags.push(0);
    }
    inner.fd_flags[read_fd] = flags & allowed;
    inner.fd_table[read_fd] = Some(pipe_read);
    let Some(write_fd) = inner.alloc_fd() else {
        inner.fd_table[read_fd] = None;
        inner.fd_flags[read_fd] = 0;
        return EMFILE;
    };
    while inner.fd_flags.len() <= write_fd {
        inner.fd_flags.push(0);
    }
    inner.fd_flags[write_fd] = LINUX_O_WRONLY | (flags & allowed);
    inner.fd_table[write_fd] = Some(pipe_write);
    drop(inner);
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
        return EBADF;
    }
    if inner.fd_table[fd].is_none() {
        return EBADF;
    }
    let Some(new_fd) = inner.alloc_fd() else {
        return EMFILE;
    };
    inner.fd_table[new_fd] = Some(Arc::clone(inner.fd_table[fd].as_ref().unwrap()));
    while inner.fd_flags.len() <= new_fd {
        inner.fd_flags.push(0);
    }
    inner.fd_flags[new_fd] = inner.fd_flags.get(fd).copied().unwrap_or(0);
    new_fd as isize
}

pub fn sys_dup3_with_flags(old: usize, new: usize, flags: usize) -> isize {
    if flags & !(LINUX_O_CLOEXEC as usize) != 0 {
        return EINVAL;
    }
    if old == new {
        return EINVAL;
    }
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if old >= inner.fd_table.len() || inner.fd_table[old].is_none() {
        return EBADF;
    }
    if new >= inner.fd_limit.min(MAX_FD) {
        return EMFILE;
    }
    while inner.fd_table.len() <= new {
        inner.fd_table.push(None);
    }
    while inner.fd_flags.len() <= new {
        inner.fd_flags.push(0);
    }
    inner.fd_table[new] = Some(Arc::clone(inner.fd_table[old].as_ref().unwrap()));
    let mut new_flags = inner.fd_flags.get(old).copied().unwrap_or(0) & !LINUX_O_CLOEXEC;
    if flags & (LINUX_O_CLOEXEC as usize) != 0 {
        new_flags |= LINUX_O_CLOEXEC;
    }
    inner.fd_flags[new] = new_flags;
    new as isize
}

fn lock_end(start: i64, len: i64) -> Option<i64> {
    if len == 0 {
        None
    } else if len > 0 {
        Some(start.saturating_add(len))
    } else {
        Some(start)
    }
}

fn locks_overlap(a_start: i64, a_len: i64, b_start: i64, b_len: i64) -> bool {
    let a_low = if a_len < 0 {
        a_start.saturating_add(a_len)
    } else {
        a_start
    };
    let b_low = if b_len < 0 {
        b_start.saturating_add(b_len)
    } else {
        b_start
    };
    let a_high = lock_end(a_start, a_len);
    let b_high = lock_end(b_start, b_len);
    match (a_high, b_high) {
        (Some(a_high), Some(b_high)) => a_low < b_high && b_low < a_high,
        (Some(a_high), None) => b_low < a_high,
        (None, Some(b_high)) => a_low < b_high,
        (None, None) => true,
    }
}

fn locks_conflict(existing: FileLockEntry, requested: Flock, owner: i32) -> bool {
    if existing.owner == owner {
        return false;
    }
    if existing.l_type == F_RDLCK && requested.l_type == F_RDLCK {
        return false;
    }
    locks_overlap(
        existing.start,
        existing.len,
        requested.l_start,
        requested.l_len,
    )
}

fn normalize_lock_range(file: &Arc<dyn File + Send + Sync>, requested: Flock) -> Option<Flock> {
    let base = match requested.l_whence {
        SEEK_SET => 0,
        SEEK_CUR => file.seek(0, 1)? as i64,
        SEEK_END => file.size() as i64,
        _ => return None,
    };
    let start = base.checked_add(requested.l_start)?;
    if start < 0 {
        return None;
    }
    if requested.l_len < 0 {
        let low = start.checked_add(requested.l_len)?;
        if low < 0 {
            return None;
        }
        Some(Flock {
            l_type: requested.l_type,
            l_whence: SEEK_SET,
            l_start: low,
            l_len: -requested.l_len,
            l_pid: requested.l_pid,
        })
    } else {
        Some(Flock {
            l_type: requested.l_type,
            l_whence: SEEK_SET,
            l_start: start,
            l_len: requested.l_len,
            l_pid: requested.l_pid,
        })
    }
}

fn range_low(start: i64, len: i64) -> i64 {
    if len < 0 {
        start.saturating_add(len)
    } else {
        start
    }
}

fn range_high(start: i64, len: i64) -> Option<i64> {
    if len == 0 {
        None
    } else if len > 0 {
        Some(start.saturating_add(len))
    } else {
        Some(start)
    }
}

fn push_lock_range(out: &mut Vec<FileLockEntry>, source: FileLockEntry, low: i64, high: i64) {
    if high <= low {
        return;
    }
    out.push(FileLockEntry {
        owner: source.owner,
        l_type: source.l_type,
        start: low,
        len: high - low,
    });
}

fn replace_owned_lock_ranges(entries: &mut Vec<FileLockEntry>, owner: i32, requested: Flock) {
    let req_low = range_low(requested.l_start, requested.l_len);
    let req_high = range_high(requested.l_start, requested.l_len);
    let mut replaced = Vec::new();
    for entry in entries.iter().copied() {
        if entry.owner != owner
            || !locks_overlap(entry.start, entry.len, requested.l_start, requested.l_len)
        {
            replaced.push(entry);
            continue;
        }
        let old_low = range_low(entry.start, entry.len);
        let old_high = range_high(entry.start, entry.len);
        if old_low < req_low {
            push_lock_range(&mut replaced, entry, old_low, req_low);
        }
        if let (Some(req_high), Some(old_high)) = (req_high, old_high) {
            push_lock_range(&mut replaced, entry, req_high, old_high);
        }
    }
    *entries = replaced;
}

fn fcntl_lock_path(file: &Arc<dyn File + Send + Sync>, fd: usize) -> String {
    file.path().unwrap_or_else(|| format!("fd:{}", fd))
}

fn remove_owned_file_locks(path: &str, owner: i32) {
    let mut locks = FILE_LOCKS.exclusive_access();
    if let Some(entries) = locks.get_mut(path) {
        entries.retain(|entry| entry.owner != owner);
        if entries.is_empty() {
            locks.remove(path);
        }
    }
}

/// Release every POSIX record lock owned by a process.
pub fn release_process_file_locks(owner: i32) {
    let mut locks = FILE_LOCKS.exclusive_access();
    let mut empty_paths = Vec::new();
    for (path, entries) in locks.iter_mut() {
        entries.retain(|entry| entry.owner != owner);
        if entries.is_empty() {
            empty_paths.push(path.clone());
        }
    }
    for path in empty_paths {
        locks.remove(path.as_str());
    }
}

/// fcntl syscall
pub fn sys_fcntl(fd: usize, cmd: usize, arg: usize) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() || inner.fd_table[fd].is_none() {
        return EBADF;
    }
    match cmd {
        F_DUPFD | F_DUPFD_CLOEXEC => {
            let limit = inner.fd_limit.min(MAX_FD);
            if arg >= limit {
                return EMFILE;
            }
            let file = Arc::clone(inner.fd_table[fd].as_ref().unwrap());
            let mut new_fd = arg;
            while new_fd < inner.fd_table.len() && inner.fd_table[new_fd].is_some() {
                new_fd += 1;
            }
            if new_fd >= limit {
                return EMFILE;
            }
            while inner.fd_table.len() <= new_fd {
                inner.fd_table.push(None);
            }
            while inner.fd_flags.len() <= new_fd {
                inner.fd_flags.push(0);
            }
            inner.fd_table[new_fd] = Some(file);
            inner.fd_flags[new_fd] = inner.fd_flags.get(fd).copied().unwrap_or(0);
            new_fd as isize
        }
        F_GETFD => {
            if inner.fd_flags.get(fd).copied().unwrap_or(0) & LINUX_O_CLOEXEC != 0 {
                1
            } else {
                0
            }
        }
        F_SETFD => {
            while inner.fd_flags.len() <= fd {
                inner.fd_flags.push(0);
            }
            if (arg & 1) != 0 {
                inner.fd_flags[fd] |= LINUX_O_CLOEXEC;
            } else {
                inner.fd_flags[fd] &= !LINUX_O_CLOEXEC;
            }
            0
        }
        F_GETFL => inner.fd_flags.get(fd).copied().unwrap_or(0) as isize,
        F_SETFL => {
            while inner.fd_flags.len() <= fd {
                inner.fd_flags.push(0);
            }
            let access_mode = inner.fd_flags[fd] & 0x3;
            inner.fd_flags[fd] = access_mode | ((arg as u32) & !0x3);
            0
        }
        F_GETLK => {
            let file = Arc::clone(inner.fd_table[fd].as_ref().unwrap());
            let owner = process.getpid() as i32;
            let path = fcntl_lock_path(&file, fd);
            drop(inner);
            let token = current_user_token();
            let valid = check_user_range(token, arg, core::mem::size_of::<Flock>(), true);
            if valid != 0 {
                return valid;
            }
            let requested = *translated_ref(token, arg as *const Flock);
            let flock = translated_refmut(token, arg as *mut Flock);
            if requested.l_type != F_RDLCK && requested.l_type != F_WRLCK {
                return EINVAL;
            }
            if requested.l_whence != SEEK_SET
                && requested.l_whence != SEEK_CUR
                && requested.l_whence != SEEK_END
            {
                return EINVAL;
            }
            let Some(requested) = normalize_lock_range(&file, requested) else {
                return EINVAL;
            };
            let locks = FILE_LOCKS.exclusive_access();
            if let Some(conflict) = locks
                .get(path.as_str())
                .and_then(|entries| {
                    entries
                        .iter()
                        .filter(|entry| locks_conflict(**entry, requested, owner))
                        .min_by_key(|entry| range_low(entry.start, entry.len))
                })
                .copied()
            {
                flock.l_type = conflict.l_type;
                flock.l_start = conflict.start;
                flock.l_len = conflict.len;
                flock.l_pid = conflict.owner;
            } else {
                flock.l_type = F_UNLCK;
            }
            0
        }
        F_SETLK | F_SETLKW => {
            let file = Arc::clone(inner.fd_table[fd].as_ref().unwrap());
            let owner = process.getpid() as i32;
            let path = fcntl_lock_path(&file, fd);
            drop(inner);
            let token = current_user_token();
            let valid = check_user_range(token, arg, core::mem::size_of::<Flock>(), false);
            if valid != 0 {
                return valid;
            }
            let requested = *translated_ref(token, arg as *const Flock);
            if requested.l_type != F_RDLCK
                && requested.l_type != F_WRLCK
                && requested.l_type != F_UNLCK
            {
                return EINVAL;
            }
            if requested.l_whence != SEEK_SET
                && requested.l_whence != SEEK_CUR
                && requested.l_whence != SEEK_END
            {
                return EINVAL;
            }
            let Some(requested) = normalize_lock_range(&file, requested) else {
                return EINVAL;
            };
            loop {
                let mut locks = FILE_LOCKS.exclusive_access();
                let entries = locks.entry(path.clone()).or_insert_with(Vec::new);
                if requested.l_type == F_UNLCK {
                    replace_owned_lock_ranges(entries, owner, requested);
                    return 0;
                }
                if entries
                    .iter()
                    .any(|entry| locks_conflict(*entry, requested, owner))
                {
                    if cmd != F_SETLKW {
                        return EACCES;
                    }
                    drop(locks);
                    crate::task::suspend_current_and_run_next();
                    continue;
                }
                replace_owned_lock_ranges(entries, owner, requested);
                entries.push(FileLockEntry {
                    owner,
                    l_type: requested.l_type,
                    start: requested.l_start,
                    len: requested.l_len,
                });
                entries.sort_by_key(|entry| range_low(entry.start, entry.len));
                return 0;
            }
        }
        _ => EINVAL,
    }
}

fn zero_user_bytes(token: usize, arg: usize, len: usize) -> isize {
    if arg == 0 {
        return EFAULT;
    }
    let user_buf = translated_writable_byte_buffer(token, arg as *mut u8, len);
    for slice in user_buf {
        unsafe { core::ptr::write_bytes(slice.as_ptr() as *mut u8, 0, slice.len()) };
    }
    0
}

fn read_user_exact<const N: usize>(token: usize, arg: usize) -> Result<[u8; N], isize> {
    let valid = check_user_range(token, arg, N, false);
    if valid != 0 {
        return Err(valid);
    }
    let user_buf = translated_byte_buffer(token, arg as *const u8, N);
    let mut out = [0u8; N];
    let mut pos = 0usize;
    for slice in user_buf {
        let n = (N - pos).min(slice.len());
        out[pos..pos + n].copy_from_slice(&slice[..n]);
        pos += n;
        if pos == N {
            break;
        }
    }
    if pos == N {
        Ok(out)
    } else {
        Err(EFAULT)
    }
}

fn write_user_exact(token: usize, arg: usize, raw: &[u8]) -> isize {
    let valid = check_user_range(token, arg, raw.len(), true);
    if valid != 0 {
        return valid;
    }
    let user_buf = translated_writable_byte_buffer(token, arg as *mut u8, raw.len());
    let mut pos = 0usize;
    for slice in user_buf {
        let n = (raw.len() - pos).min(slice.len());
        slice[..n].copy_from_slice(&raw[pos..pos + n]);
        pos += n;
        if pos == raw.len() {
            break;
        }
    }
    if pos == raw.len() {
        0
    } else {
        EFAULT
    }
}

fn write_user_u32(token: usize, arg: usize, value: u32) -> isize {
    if arg == 0 {
        return EFAULT;
    }
    let raw = value.to_ne_bytes();
    write_user_exact(token, arg, &raw)
}

fn loop_index_from_path(path: Option<&String>) -> Option<usize> {
    let path = path?;
    let rest = path.strip_prefix("/dev/loop")?;
    if rest.is_empty() || rest.as_bytes().iter().any(|byte| !byte.is_ascii_digit()) {
        return None;
    }
    rest.parse::<usize>().ok()
}

pub fn sys_ioctl(fd: usize, request: usize, arg: usize) -> isize {
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() || inner.fd_table[fd].is_none() {
        return EBADF;
    }
    let file = inner.fd_table[fd].as_ref().unwrap().clone();
    let path = file.path();
    drop(inner);
    let token = current_user_token();
    let request = request & 0xffff_ffff;
    match request {
        TCGETS => {
            if path.as_deref().map(is_tty_path).unwrap_or(false) {
                let termios = tty_get_termios();
                let mut raw = [0u8; KERNEL_TERMIOS_SIZE];
                // SAFETY: `KernelTermios` is `#[repr(C)]` with exact size 36 bytes
                // and contains only primitive integer fields (no padding).
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        (&termios as *const KernelTermios).cast::<u8>(),
                        raw.as_mut_ptr(),
                        KERNEL_TERMIOS_SIZE,
                    );
                }
                write_user_exact(token, arg, &raw)
            } else {
                ENOTTY
            }
        }
        TCSETS | TCSETSW | TCSETSF => {
            if path.as_deref().map(is_tty_path).unwrap_or(false) {
                let raw = match read_user_exact::<KERNEL_TERMIOS_SIZE>(token, arg) {
                    Ok(raw) => raw,
                    Err(err) => return err,
                };
                let mut termios = KernelTermios::default();
                // SAFETY: `KernelTermios` is `#[repr(C)]` with exact size 36 bytes
                // and all bit patterns are valid.
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        raw.as_ptr(),
                        (&mut termios as *mut KernelTermios).cast::<u8>(),
                        KERNEL_TERMIOS_SIZE,
                    );
                }
                tty_set_termios(termios, request == TCSETSF);
                0
            } else {
                ENOTTY
            }
        }
        TIOCSCTTY | TIOCSPGRP => {
            if path.as_deref().map(is_tty_path).unwrap_or(false) {
                0
            } else {
                ENOTTY
            }
        }
        TIOCGPGRP => {
            if path.as_deref().map(is_tty_path).unwrap_or(false) {
                write_user_u32(token, arg, process.inner_exclusive_access().pgid as u32)
            } else {
                ENOTTY
            }
        }
        TIOCGWINSZ => {
            if path.as_deref().map(is_tty_path).unwrap_or(false) {
                let ws = tty_get_winsize();
                let mut raw = [0u8; core::mem::size_of::<Winsize>()];
                // SAFETY: `Winsize` is `#[repr(C)]` with four `u16` fields (8 bytes).
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        (&ws as *const Winsize).cast::<u8>(),
                        raw.as_mut_ptr(),
                        raw.len(),
                    );
                }
                write_user_exact(token, arg, &raw)
            } else {
                ENOTTY
            }
        }
        TIOCSWINSZ => {
            if path.as_deref().map(is_tty_path).unwrap_or(false) {
                let raw = match read_user_exact::<8>(token, arg) {
                    Ok(raw) => raw,
                    Err(err) => return err,
                };
                let mut ws = Winsize::default();
                // SAFETY: `Winsize` is `#[repr(C)]` with exact size 8 bytes.
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        raw.as_ptr(),
                        (&mut ws as *mut Winsize).cast::<u8>(),
                        raw.len(),
                    );
                }
                tty_set_winsize(ws);
                0
            } else {
                ENOTTY
            }
        }
        FBIOGET_FSCREENINFO => {
            if path.as_deref() != Some("/dev/fb0") {
                return ENOTTY;
            }
            let Some(gpu) = gpu_device() else {
                return ENODEV;
            };
            let info = fb_fix_screeninfo(gpu.as_ref());
            let mut raw = [0u8; core::mem::size_of::<FbFixScreenInfo>()];
            // SAFETY: `FbFixScreenInfo` is `#[repr(C)]` with verified 80-byte
            // layout; zero-initializing `raw` and copying via raw bytes avoids
            // exposing uninitialized padding.
            unsafe {
                core::ptr::write_bytes(raw.as_mut_ptr(), 0, raw.len());
                core::ptr::copy_nonoverlapping(
                    (&info as *const FbFixScreenInfo).cast::<u8>(),
                    raw.as_mut_ptr(),
                    raw.len(),
                );
            }
            write_user_exact(token, arg, &raw)
        }
        FBIOGET_VSCREENINFO => {
            if path.as_deref() != Some("/dev/fb0") {
                return ENOTTY;
            }
            let Some(gpu) = gpu_device() else {
                return ENODEV;
            };
            let info = fb_var_screeninfo(gpu.as_ref());
            let mut raw = [0u8; core::mem::size_of::<FbVarScreenInfo>()];
            // SAFETY: `FbVarScreenInfo` is `#[repr(C)]` with verified 160-byte
            // layout containing only `u32` fields (no padding).
            unsafe {
                core::ptr::copy_nonoverlapping(
                    (&info as *const FbVarScreenInfo).cast::<u8>(),
                    raw.as_mut_ptr(),
                    raw.len(),
                );
            }
            write_user_exact(token, arg, &raw)
        }
        FBIOPUT_VSCREENINFO => {
            if path.as_deref() != Some("/dev/fb0") {
                return ENOTTY;
            }
            if gpu_device().is_none() {
                return ENODEV;
            }
            let raw = match read_user_exact::<{ core::mem::size_of::<FbVarScreenInfo>() }>(
                token, arg,
            ) {
                Ok(raw) => raw,
                Err(err) => return err,
            };
            let mut vinfo = FbVarScreenInfo::default();
            // SAFETY: `FbVarScreenInfo` is `#[repr(C)]` with 160 bytes of `u32`
            // fields and all bit patterns are valid.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    raw.as_ptr(),
                    (&mut vinfo as *mut FbVarScreenInfo).cast::<u8>(),
                    raw.len(),
                );
            }
            if vinfo.bits_per_pixel != 0 && vinfo.bits_per_pixel != 32 {
                return EINVAL;
            }
            0
        }
        FBIOPAN_DISPLAY => {
            if path.as_deref() != Some("/dev/fb0") {
                return ENOTTY;
            }
            if arg != 0 {
                if let Err(err) =
                    read_user_exact::<{ core::mem::size_of::<FbVarScreenInfo>() }>(token, arg)
                {
                    return err;
                }
            }
            let Some(gpu) = gpu_device() else {
                return ENODEV;
            };
            match gpu.flush() {
                Ok(()) => 0,
                Err(err) => err,
            }
        }
        RTC_RD_TIME => zero_user_bytes(token, arg, 36),
        LOOP_CTL_GET_FREE => {
            if path.as_deref() == Some("/dev/loop-control") {
                0
            } else {
                ENOTTY
            }
        }
        LOOP_SET_FD => {
            let Some(index) = loop_index_from_path(path.as_ref()) else {
                return ENOTTY;
            };
            let backing_size = {
                let inner = process.inner_exclusive_access();
                if arg >= inner.fd_table.len() {
                    return EBADF;
                }
                let Some(backing) = inner.fd_table[arg].as_ref() else {
                    return EBADF;
                };
                backing.size()
            };
            LOOP_DEVICES.exclusive_access().insert(
                index,
                LoopDeviceState {
                    attached: true,
                    size: backing_size,
                },
            );
            0
        }
        LOOP_CLR_FD => {
            let Some(index) = loop_index_from_path(path.as_ref()) else {
                return ENOTTY;
            };
            let mut devices = LOOP_DEVICES.exclusive_access();
            match devices.get_mut(&index) {
                Some(state) if state.attached => {
                    state.attached = false;
                    0
                }
                _ => ENXIO,
            }
        }
        LOOP_SET_STATUS => {
            let Some(index) = loop_index_from_path(path.as_ref()) else {
                return ENOTTY;
            };
            if LOOP_DEVICES
                .exclusive_access()
                .get(&index)
                .map(|state| state.attached)
                .unwrap_or(false)
            {
                0
            } else {
                ENXIO
            }
        }
        LOOP_GET_STATUS => {
            let Some(index) = loop_index_from_path(path.as_ref()) else {
                return ENOTTY;
            };
            if LOOP_DEVICES
                .exclusive_access()
                .get(&index)
                .map(|state| state.attached)
                .unwrap_or(false)
            {
                zero_user_bytes(token, arg, 164)
            } else {
                ENXIO
            }
        }
        BLKGETSIZE64 => {
            let Some(index) = loop_index_from_path(path.as_ref()) else {
                return ENOTTY;
            };
            if arg == 0 {
                return EFAULT;
            }
            let size = LOOP_DEVICES
                .exclusive_access()
                .get(&index)
                .filter(|state| state.attached)
                .map(|state| state.size)
                .unwrap_or(0);
            if size == 0 {
                return ENXIO;
            }
            *translated_refmut(token, arg as *mut u64) = size as u64;
            0
        }
        _ => ENOTTY,
    }
}

pub fn sys_socket(domain: usize, socket_type: usize, _protocol: usize) -> isize {
    if domain != AF_INET {
        return -1;
    }
    let kind = socket_type & 0xf;
    if kind != SOCK_STREAM && kind != SOCK_DGRAM {
        return -1;
    }
    let file = allocate_socket(kind);
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let Some(fd) = inner.alloc_fd() else {
        return EMFILE;
    };
    while inner.fd_flags.len() <= fd {
        inner.fd_flags.push(0);
    }
    let mut flags = LINUX_O_RDWR;
    if (socket_type & SOCK_NONBLOCK) != 0 {
        flags |= LINUX_O_NONBLOCK;
    }
    if (socket_type & SOCK_CLOEXEC) != 0 {
        flags |= LINUX_O_CLOEXEC;
    }
    inner.fd_flags[fd] = flags;
    inner.fd_table[fd] = Some(file);
    fd as isize
}

pub fn sys_bind(fd: usize, addr: usize, _addrlen: usize) -> isize {
    let token = current_user_token();
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    let Some(file) = inner.fd_table[fd].as_ref() else {
        return -1;
    };
    let Some(id) = socket_id(file) else {
        return -1;
    };
    drop(inner);
    let mut port = read_sockaddr_port(token, addr);
    if port == 0 {
        port = next_socket_port();
    }
    let mut sockets = SOCKETS.exclusive_access();
    let Some(state) = sockets.get_mut(&id) else {
        return -1;
    };
    state.port = port;
    0
}

pub fn sys_getsockname(fd: usize, addr: usize, addrlen: usize) -> isize {
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    let Some(file) = inner.fd_table[fd].as_ref() else {
        return -1;
    };
    let Some(id) = socket_id(file) else {
        return -1;
    };
    drop(inner);
    let port = SOCKETS
        .exclusive_access()
        .get(&id)
        .map(|state| state.port)
        .unwrap_or(0);
    let token = current_user_token();
    let len = if addrlen == 0 {
        16
    } else {
        *translated_ref(token, addrlen as *const u32) as usize
    };
    write_sockaddr_in(token, addr, len, port);
    if addrlen != 0 {
        *translated_refmut(token, addrlen as *mut u32) = 16;
    }
    0
}

pub fn sys_setsockopt(
    _fd: usize,
    _level: usize,
    _optname: usize,
    _optval: usize,
    _optlen: usize,
) -> isize {
    0
}

pub fn sys_sendto(
    fd: usize,
    buf: *const u8,
    len: usize,
    _flags: usize,
    addr: usize,
    _addrlen: usize,
) -> isize {
    if buf.is_null() {
        return -1;
    }
    let token = current_user_token();
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() || inner.fd_table[fd].is_none() {
        return -1;
    }
    drop(inner);
    let mut data = Vec::new();
    for slice in translated_byte_buffer(token, buf, len) {
        data.extend_from_slice(slice);
    }
    let port = read_sockaddr_port(token, addr);
    let mut sockets = SOCKETS.exclusive_access();
    if let Some((_id, state)) = sockets
        .iter_mut()
        .find(|(_id, state)| state.kind == SOCK_DGRAM && state.port == port)
    {
        state.recvq.push(data);
    }
    len as isize
}

pub fn sys_recvfrom(
    fd: usize,
    buf: *mut u8,
    len: usize,
    _flags: usize,
    addr: usize,
    addrlen: usize,
) -> isize {
    if buf.is_null() {
        return -1;
    }
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    let Some(file) = inner.fd_table[fd].as_ref() else {
        return -1;
    };
    let Some(id) = socket_id(file) else {
        return -1;
    };
    drop(inner);
    let mut sockets = SOCKETS.exclusive_access();
    let Some(state) = sockets.get_mut(&id) else {
        return -1;
    };
    let Some(data) = state.recvq.pop() else {
        return -11;
    };
    let n = len.min(data.len());
    let token = current_user_token();
    let user_buf = translated_writable_byte_buffer(token, buf, n);
    let mut pos = 0usize;
    for slice in user_buf {
        if pos >= n {
            break;
        }
        let copy_len = (n - pos).min(slice.len());
        unsafe {
            core::ptr::copy_nonoverlapping(
                data[pos..pos + copy_len].as_ptr(),
                slice.as_ptr() as *mut u8,
                copy_len,
            );
        }
        pos += copy_len;
    }
    write_sockaddr_in(token, addr, 16, state.port);
    if addrlen != 0 {
        *translated_refmut(token, addrlen as *mut u32) = 16;
    }
    n as isize
}

pub fn sys_listen(fd: usize, _backlog: usize) -> isize {
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    let Some(file) = inner.fd_table[fd].as_ref() else {
        return -1;
    };
    let Some(id) = socket_id(file) else {
        return -1;
    };
    drop(inner);
    let mut sockets = SOCKETS.exclusive_access();
    let Some(state) = sockets.get_mut(&id) else {
        return -1;
    };
    state.listening = true;
    0
}

pub fn sys_connect(fd: usize, addr: usize, _addrlen: usize) -> isize {
    let token = current_user_token();
    let port = read_sockaddr_port(token, addr);
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() || inner.fd_table[fd].is_none() {
        return -1;
    }
    drop(inner);
    let sockets = SOCKETS.exclusive_access();
    let Some((&server_id, _)) = sockets
        .iter()
        .find(|(_id, state)| state.kind == SOCK_STREAM && state.listening && state.port == port)
    else {
        return EINPROGRESS;
    };
    drop(sockets);
    let accepted = allocate_socket(SOCK_STREAM);
    let Some(accepted_id) = socket_id(&accepted) else {
        return -1;
    };
    let mut sockets = SOCKETS.exclusive_access();
    if let Some(server) = sockets.get_mut(&server_id) {
        server.pending.push(accepted_id);
    }
    0
}

pub fn sys_accept(fd: usize, addr: usize, addrlen: usize) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    let Some(file) = inner.fd_table[fd].as_ref() else {
        return -1;
    };
    let Some(id) = socket_id(file) else {
        return -1;
    };
    let mut sockets = SOCKETS.exclusive_access();
    let Some(server) = sockets.get_mut(&id) else {
        return -1;
    };
    let Some(accepted_id) = server.pending.pop() else {
        return -11;
    };
    let port = server.port;
    drop(sockets);
    let Some(new_fd) = inner.alloc_fd() else {
        return EMFILE;
    };
    while inner.fd_flags.len() <= new_fd {
        inner.fd_flags.push(0);
    }
    inner.fd_flags[new_fd] = LINUX_O_RDWR;
    inner.fd_table[new_fd] = Some(Arc::new(SocketFile { id: accepted_id }));
    drop(inner);
    let token = current_user_token();
    write_sockaddr_in(token, addr, 16, port);
    if addrlen != 0 {
        *translated_refmut(token, addrlen as *mut u32) = 16;
    }
    new_fd as isize
}

pub fn sys_getcwd(buf: *mut u8, len: usize) -> isize {
    let cwd = {
        let process = current_process();
        let cwd = process.inner_exclusive_access().cwd.clone();
        cwd
    };
    let bytes = cwd.as_bytes();
    let write_len = bytes.len() + 1;
    if len < write_len {
        return ERANGE;
    }
    if buf.is_null() {
        return EFAULT;
    }
    let token = current_user_token();
    let user_buf = translated_writable_byte_buffer(token, buf, write_len);
    let mapped_len: usize = user_buf.iter().map(|slice| slice.len()).sum();
    if mapped_len < write_len {
        return EFAULT;
    }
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
    let readable = check_user_cstr_readable(token, path);
    if readable != 0 {
        return readable;
    }
    let path = translated_str(token, path);
    let path_check = validate_path_string(path.as_str());
    if path_check != 0 {
        return path_check;
    }
    let Some(path) = resolve_path(AT_FDCWD as usize, path.as_str()) else {
        return -2;
    };
    if resolve_symlink_path(path.as_str()).is_none() {
        return ELOOP;
    }
    if !path_exists(path.as_str()) {
        return -2;
    }
    let Some(_inode) = open_file(path.as_str(), OpenFlags::DIRECTORY) else {
        return ENOTDIR;
    };
    let (uid, gid) = {
        let process = current_process();
        let inner = process.inner_exclusive_access();
        (inner.euid, inner.egid)
    };
    let search = check_search_permission(path.as_str(), uid, gid);
    if search != 0 {
        return search;
    }
    if uid != 0 {
        let bits = effective_permission_bits(path.as_str(), uid, gid, 0o755);
        if (bits & X_OK as u32) == 0 {
            return EACCES;
        }
    }
    current_process().inner_exclusive_access().cwd = path;
    0
}

pub fn sys_fchdir(fd: usize) -> isize {
    let process = current_process();
    let file = {
        let inner = process.inner_exclusive_access();
        if fd >= inner.fd_table.len() {
            return EBADF;
        }
        let Some(file) = &inner.fd_table[fd] else {
            return EBADF;
        };
        Arc::clone(file)
    };
    if !file.is_dir() {
        return ENOTDIR;
    }
    let Some(path) = file.path() else {
        return ENOTDIR;
    };
    let (uid, gid) = {
        let inner = process.inner_exclusive_access();
        (inner.euid, inner.egid)
    };
    let search = check_search_permission(path.as_str(), uid, gid);
    if search != 0 {
        return search;
    }
    if uid != 0 {
        let bits = effective_permission_bits(path.as_str(), uid, gid, 0o755);
        if (bits & X_OK as u32) == 0 {
            return EACCES;
        }
    }
    process.inner_exclusive_access().cwd = path;
    0
}

pub fn sys_faccessat(dirfd: usize, path: *const u8, mode: usize, flags: usize) -> isize {
    if path.is_null() {
        return -1;
    }
    const USER_LOW_HALF_TOP: usize = 1usize << 38;
    if path as usize >= USER_LOW_HALF_TOP {
        return EFAULT;
    }
    let token = current_user_token();
    if PageTable::from_token(token)
        .translate_va(VirtAddr::from(path as usize))
        .is_none()
    {
        return EFAULT;
    }
    let path = translated_str(token, path);
    let path_check = validate_path_string(path.as_str());
    if path_check != 0 {
        return path_check;
    }
    let Some(path) = resolve_path(dirfd, path.as_str()) else {
        return -2;
    };
    let process = current_process();
    let (uid, gid) = if (flags & AT_EACCESS) != 0 {
        let inner = process.inner_exclusive_access();
        (inner.euid, inner.egid)
    } else {
        let inner = process.inner_exclusive_access();
        (inner.uid, inner.gid)
    };
    check_access_permission(path.as_str(), mode, uid, gid)
}

pub fn sys_umask(mask: u32) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let old = inner.umask & 0o777;
    inner.umask = mask & 0o777;
    old as isize
}

pub fn sys_mkdirat(_dirfd: usize, _path: *const u8, _mode: u32) -> isize {
    let token = current_user_token();
    let path = translated_str(token, _path);
    let Some(path) = resolve_path(_dirfd, path.as_str()) else {
        return -1;
    };
    if mkdir_p(path.as_str()) {
        let process = current_process();
        let (uid, gid, umask) = {
            let inner = process.inner_exclusive_access();
            (inner.euid, inner.egid, inner.umask)
        };
        let mode = apply_umask(_mode, umask);
        create_metadata(path.as_str(), mode);
        let _ = chmod_path(path.as_str(), mode);
        let _ = chown_path(path.as_str(), uid, gid);
        0
    } else {
        -1
    }
}

/// Create a filesystem node relative to `dirfd`.
pub fn sys_mknodat(dirfd: usize, path: *const u8, mode: u32, _dev: u32) -> isize {
    if path.is_null() {
        return EFAULT;
    }
    let token = current_user_token();
    let raw_path = translated_str(token, path);
    let Some(path) = resolve_path(dirfd, raw_path.as_str()) else {
        return -1;
    };
    if path_exists(path.as_str()) {
        return EEXIST;
    }
    let kind = mode & S_IFMT;
    if kind != 0 && kind != S_IFIFO && kind != S_IFREG {
        return EINVAL;
    }
    let Some(_inode) = open_file(path.as_str(), OpenFlags::CREATE | OpenFlags::RDWR) else {
        return -1;
    };
    let process = current_process();
    let (uid, gid, umask) = {
        let inner = process.inner_exclusive_access();
        (inner.euid, inner.egid, inner.umask)
    };
    let mode_perm = apply_umask(mode, umask);
    let stored_mode = if kind == 0 {
        mode_perm | S_IFREG
    } else {
        mode_perm | kind
    };
    create_metadata(path.as_str(), stored_mode);
    let _ = chmod_path(path.as_str(), mode_perm);
    let _ = chown_path(path.as_str(), uid, gid);
    0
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
        let d_type = dirent_type(full.as_str());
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
    let user_buf = translated_writable_byte_buffer(token, buf, kbuf.len());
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

pub fn sys_statfs(path: *const u8, buf: *mut u8) -> isize {
    if path.is_null() || buf.is_null() {
        return -1;
    }
    let token = current_user_token();
    let raw_path = translated_str(token, path);
    if resolve_path(AT_FDCWD as usize, raw_path.as_str()).is_none() {
        return -1;
    }
    write_statfs(token, buf);
    0
}

pub fn sys_fstatfs(fd: usize, buf: *mut u8) -> isize {
    if buf.is_null() {
        return -1;
    }
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() || inner.fd_table[fd].is_none() {
        return -1;
    }
    let token = current_user_token();
    write_statfs(token, buf);
    0
}

pub fn sys_truncate(path: *const u8, len: usize) -> isize {
    if path.is_null() {
        return -1;
    }
    let token = current_user_token();
    let raw_path = translated_str(token, path);
    let Some(path) = resolve_path(AT_FDCWD as usize, raw_path.as_str()) else {
        return -2;
    };
    let Some(file) = open_file(path.as_str(), OpenFlags::RDWR | OpenFlags::CREATE) else {
        return -2;
    };
    if file.truncate(len).is_some() {
        0
    } else {
        -1
    }
}

pub fn sys_ftruncate(fd: usize, len: usize) -> isize {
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
    if file.truncate(len).is_some() {
        0
    } else {
        -1
    }
}

pub fn sys_fchmod(fd: usize, mode: u32) -> isize {
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() || inner.fd_table[fd].is_none() {
        return -1;
    }
    let Some(path) = inner.fd_table[fd].as_ref().and_then(|file| file.path()) else {
        return -1;
    };
    drop(inner);
    if chmod_path(path.as_str(), mode) {
        0
    } else {
        -1
    }
}

pub fn sys_fchmodat(dirfd: usize, path: *const u8, mode: u32) -> isize {
    let token = current_user_token();
    let raw_path = if path.is_null() {
        String::new()
    } else {
        translated_str(token, path)
    };
    if raw_path.is_empty() {
        return sys_fchmod(dirfd, mode);
    }
    let Some(path) = resolve_path(dirfd, raw_path.as_str()) else {
        return -2;
    };
    if open_file(path.as_str(), OpenFlags::RDONLY).is_none() {
        return -2;
    }
    if chmod_path(path.as_str(), mode) {
        0
    } else {
        -1
    }
}

pub fn sys_fchown(fd: usize, uid: u32, gid: u32) -> isize {
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() || inner.fd_table[fd].is_none() {
        return -1;
    }
    let Some(path) = inner.fd_table[fd].as_ref().and_then(|file| file.path()) else {
        return -1;
    };
    drop(inner);
    if chown_path(path.as_str(), uid, gid) {
        0
    } else {
        -1
    }
}

pub fn sys_fchownat(dirfd: usize, path: *const u8, uid: u32, gid: u32, flags: u32) -> isize {
    let token = current_user_token();
    let raw_path = if path.is_null() {
        String::new()
    } else {
        translated_str(token, path)
    };
    if raw_path.is_empty() && (flags & AT_EMPTY_PATH) != 0 {
        return sys_fchown(dirfd, uid, gid);
    }
    let Some(path) = resolve_path(dirfd, raw_path.as_str()) else {
        return -2;
    };
    if open_file(path.as_str(), OpenFlags::RDONLY).is_none() {
        return -2;
    }
    if chown_path(path.as_str(), uid, gid) {
        0
    } else {
        -1
    }
}

pub fn sys_statx(
    dirfd: usize,
    path: *const u8,
    flags: u32,
    _mask: u32,
    statx_ptr: *mut u8,
) -> isize {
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
        stx_atime: StatxTimestamp {
            sec: kstat.st_atime_sec,
            nsec: kstat.st_atime_nsec as u32,
            __reserved: 0,
        },
        stx_btime: StatxTimestamp {
            sec: kstat.st_ctime_sec,
            nsec: kstat.st_ctime_nsec as u32,
            __reserved: 0,
        },
        stx_ctime: StatxTimestamp {
            sec: kstat.st_ctime_sec,
            nsec: kstat.st_ctime_nsec as u32,
            __reserved: 0,
        },
        stx_mtime: StatxTimestamp {
            sec: kstat.st_mtime_sec,
            nsec: kstat.st_mtime_nsec as u32,
            __reserved: 0,
        },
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

pub fn sys_utimensat(_dirfd: usize, path: *const u8, times: usize, _flags: u32) -> isize {
    const UTIME_NOW: i64 = 0x3fff_ffff;
    const UTIME_OMIT: i64 = 0x3fff_fffe;
    let token = current_user_token();
    let raw_path = if path.is_null() {
        String::new()
    } else {
        translated_str(token, path)
    };
    let file_path = if raw_path.is_empty() {
        let process = current_process();
        let inner = process.inner_exclusive_access();
        if _dirfd >= inner.fd_table.len() || inner.fd_table[_dirfd].is_none() {
            return -9;
        }
        let Some(path) = inner.fd_table[_dirfd].as_ref().and_then(|file| file.path()) else {
            return -9;
        };
        path
    } else {
        if raw_path.starts_with("/dev/null/") || raw_path.starts_with("/dev/zero/") {
            return -20;
        }
        let Some(path) = resolve_path(_dirfd, raw_path.as_str()) else {
            return -1;
        };
        if path.starts_with("/dev/null/") || path.starts_with("/dev/zero/") {
            return -20;
        }
        if open_file(path.as_str(), OpenFlags::RDONLY).is_none() {
            return -2;
        }
        path
    };
    let old = FILE_TIMES
        .exclusive_access()
        .get(file_path.as_str())
        .copied()
        .unwrap_or_default();
    let mut new_times = old;
    if times == 0 {
        let now_us = get_time_us() as i64;
        new_times.atime_sec = now_us / 1_000_000;
        new_times.atime_nsec = (now_us % 1_000_000) * 1_000;
        new_times.mtime_sec = new_times.atime_sec;
        new_times.mtime_nsec = new_times.atime_nsec;
    } else {
        let atime = translated_ref(token, times as *const FsTimeSpec);
        let mtime = translated_ref(
            token,
            (times + core::mem::size_of::<FsTimeSpec>()) as *const FsTimeSpec,
        );
        if atime.nsec != UTIME_OMIT {
            if atime.nsec == UTIME_NOW {
                let now_us = get_time_us() as i64;
                new_times.atime_sec = now_us / 1_000_000;
                new_times.atime_nsec = (now_us % 1_000_000) * 1_000;
            } else {
                new_times.atime_sec = atime.sec;
                new_times.atime_nsec = atime.nsec;
            }
        }
        if mtime.nsec != UTIME_OMIT {
            if mtime.nsec == UTIME_NOW {
                let now_us = get_time_us() as i64;
                new_times.mtime_sec = now_us / 1_000_000;
                new_times.mtime_nsec = (now_us % 1_000_000) * 1_000;
            } else {
                new_times.mtime_sec = mtime.sec;
                new_times.mtime_nsec = mtime.nsec;
            }
        }
    }
    FILE_TIMES.exclusive_access().insert(file_path, new_times);
    0
}

/// YOUR JOB: Implement linkat.
pub fn sys_linkat(
    old_dirfd: usize,
    old_name: *const u8,
    new_dirfd: usize,
    new_name: *const u8,
) -> isize {
    if old_name.is_null() || new_name.is_null() {
        return -1;
    }
    let token = current_user_token();
    let old_raw = translated_str(token, old_name);
    let new_raw = translated_str(token, new_name);
    let Some(old_path) = resolve_path(old_dirfd, old_raw.as_str()) else {
        return -2;
    };
    let Some(new_path) = resolve_path(new_dirfd, new_raw.as_str()) else {
        return -2;
    };
    if link_path(old_path.as_str(), new_path.as_str()) {
        0
    } else {
        -1
    }
}

pub fn sys_symlinkat(target: *const u8, new_dirfd: usize, linkpath: *const u8) -> isize {
    if target.is_null() || linkpath.is_null() {
        return -1;
    }
    let token = current_user_token();
    let target_raw = translated_str(token, target);
    let link_raw = translated_str(token, linkpath);
    let Some(link_path_name) = resolve_path(new_dirfd, link_raw.as_str()) else {
        return -2;
    };
    if symlink_path(target_raw.as_str(), link_path_name.as_str()) {
        0
    } else {
        -1
    }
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
    if remove_path(path.as_str()) {
        0
    } else {
        -1
    }
}

pub fn sys_renameat(
    olddirfd: usize,
    oldpath: *const u8,
    newdirfd: usize,
    newpath: *const u8,
) -> isize {
    let token = current_user_token();
    let old = translated_str(token, oldpath);
    let new = translated_str(token, newpath);
    let Some(old) = resolve_path(olddirfd, old.as_str()) else {
        return -1;
    };
    let Some(new) = resolve_path(newdirfd, new.as_str()) else {
        return -1;
    };
    if rename_path(old.as_str(), new.as_str()) {
        0
    } else {
        -1
    }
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
    if let Some(entry) = table.get_mut(target.as_str()) {
        if (flags & MS_REMOUNT) == 0 {
            return -1;
        }
        entry.flags = flags;
        if !source.is_empty() {
            entry.source = source;
        }
        if !fstype.is_empty() {
            entry.fstype = fstype;
        }
        return 0;
    }
    table.insert(
        target,
        MountEntry {
            source,
            fstype,
            flags,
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

/// Synchronize a file descriptor or flush a device such as `/dev/fb0`.
pub fn sys_fsync(fd: usize) -> isize {
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return EBADF;
    }
    let Some(file) = inner.fd_table[fd].as_ref().cloned() else {
        return EBADF;
    };
    drop(inner);
    file.sync()
}

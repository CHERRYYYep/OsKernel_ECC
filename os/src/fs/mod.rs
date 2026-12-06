//! File trait & inode(dir, file, pipe, stdin, stdout)

/// Read-only ext4 helpers for judge disk.
pub mod ext4;
mod fb;
mod inode;
mod pipe;
mod stdio;

use crate::mm::UserBuffer;

/// Linux `poll(2)` readable data ready bit.
pub const POLLIN: i16 = 0x0001;
/// Linux `poll(2)` writable without blocking bit.
pub const POLLOUT: i16 = 0x0004;
/// Linux `poll(2)` error condition bit.
pub const POLLERR: i16 = 0x0008;
/// Linux `poll(2)` hang-up / peer closed bit.
pub const POLLHUP: i16 = 0x0010;
/// Linux `poll(2)` invalid fd bit.
pub const POLLNVAL: i16 = 0x0020;

/// trait File for all file types
pub trait File: Send + Sync {
    /// the file readable?
    fn readable(&self) -> bool;
    /// the file writable?
    fn writable(&self) -> bool;
    /// read from the file to buf, return the number of bytes read
    fn read(&self, buf: UserBuffer) -> usize;
    /// write to the file from buf, return the number of bytes written
    fn write(&self, buf: UserBuffer) -> usize;
    /// list directory entries if it is a directory-like file
    fn list_dir(&self) -> Option<alloc::vec::Vec<alloc::string::String>> {
        None
    }
    /// current directory stream position for `getdents64`
    fn dir_offset(&self) -> Option<usize> {
        None
    }
    /// update directory stream position for `getdents64`
    fn set_dir_offset(&self, _offset: usize) {}
    /// canonical path for path-aware syscalls like `openat`
    fn path(&self) -> Option<alloc::string::String> {
        None
    }
    /// whether this file represents a directory
    fn is_dir(&self) -> bool {
        false
    }
    /// best-effort file size
    fn size(&self) -> usize {
        0
    }
    /// best-effort full file snapshot for simple file-backed mappings
    fn snapshot(&self) -> alloc::vec::Vec<u8> {
        alloc::vec::Vec::new()
    }
    /// shared read-only file snapshot avoiding full buffer clones when backed by cached ext4 data
    fn snapshot_arc(&self) -> alloc::sync::Arc<alloc::vec::Vec<u8>> {
        alloc::sync::Arc::new(self.snapshot())
    }
    /// update/read the file offset for seekable files
    fn seek(&self, _offset: isize, _whence: usize) -> Option<usize> {
        None
    }
    /// resize a regular file if the backing store supports it
    fn truncate(&self, _len: usize) -> Option<()> {
        None
    }
    /// Bitmask of currently ready Linux `poll(2)` events (`POLLIN`, `POLLOUT`,
    /// `POLLERR`, `POLLHUP`). Regular files and always-ready pseudo-devices
    /// default to reporting readable/writable immediately.
    fn poll_events(&self) -> i16 {
        let mut revents = 0i16;
        if self.readable() {
            revents |= POLLIN;
        }
        if self.writable() {
            revents |= POLLOUT;
        }
        revents
    }
    /// Direct physical frames backing a `MAP_SHARED` device mapping (e.g. `/dev/fb0`).
    fn mmap_frames(
        &self,
        _offset: usize,
        _page_count: usize,
    ) -> Option<alloc::vec::Vec<alloc::sync::Arc<crate::mm::FrameTracker>>> {
        None
    }
    /// Synchronize/flush file or device state (`fsync` / `fdatasync`).
    fn sync(&self) -> isize {
        0
    }
}

/// The stat of a inode
#[repr(C)]
#[derive(Debug)]
pub struct Stat {
    /// ID of device containing file
    pub dev: u64,
    /// inode number
    pub ino: u64,
    /// file type and mode
    pub mode: StatMode,
    /// number of hard links
    pub nlink: u32,
    /// unused pad
    pad: [u64; 7],
}

bitflags! {
    /// The mode of a inode
    /// whether a directory or a file
    pub struct StatMode: u32 {
        /// null
        const NULL  = 0;
        /// directory
        const DIR   = 0o040000;
        /// ordinary regular file
        const FILE  = 0o100000;
        /// fifo special file
        const FIFO  = 0o010000;
        /// character device
        const CHR   = 0o020000;
        /// block device
        const BLK   = 0o060000;
    }
}

pub use fb::{
    fb_fix_screeninfo, fb_var_screeninfo, FbBitfield, FbFixScreenInfo, FbVarScreenInfo,
    FBIOGET_FSCREENINFO, FBIOGET_VSCREENINFO, FBIOPAN_DISPLAY, FBIOPUT_VSCREENINFO,
};
pub use inode::{
    chmod_path, chown_path, create_metadata, dirent_type, file_metadata, is_busybox_applet_path,
    link_path, list_apps, list_root_entries, mkdir_p, open_file, readlink_path, remove_path,
    rename_path, reset_overlay, resolve_symlink_path, symlink_path, OSInode, OpenFlags,
};
pub use pipe::{make_pipe, Pipe};
pub use stdio::{
    tty_get_termios, tty_get_winsize, tty_poll_readable, tty_set_termios, tty_set_winsize,
    KernelTermios, Stdin, Stdout, Winsize,
};

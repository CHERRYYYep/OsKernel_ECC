use crate::drivers::block::TEST_BLOCK_DEVICE;
use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::{Display, Formatter, Result as FmtResult};
use easy_fs::BlockDevice;
use ext4_view::{Ext4, Ext4Read, IoError};

const BLOCK_SIZE: usize = 512;

#[derive(Debug)]
struct Ext4IoError;

impl Display for Ext4IoError {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        write!(f, "ext4 io error")
    }
}

impl IoError for Ext4IoError {}

#[derive(Clone)]
struct Ext4BlockReader {
    dev: alloc::sync::Arc<dyn BlockDevice>,
}

impl Ext4Read for Ext4BlockReader {
    fn read(
        &mut self,
        start_byte: u64,
        dst: &mut [u8],
    ) -> Result<(), Box<dyn IoError>> {
        if start_byte > usize::MAX as u64 {
            return Err(Box::new(Ext4IoError));
        }
        let mut pos = 0usize;
        while pos < dst.len() {
            let abs = start_byte as usize + pos;
            let block_id = abs / BLOCK_SIZE;
            let block_off = abs % BLOCK_SIZE;
            let mut block = [0u8; BLOCK_SIZE];
            self.dev.read_block(block_id, &mut block);
            let n = (dst.len() - pos).min(BLOCK_SIZE - block_off);
            dst[pos..pos + n].copy_from_slice(&block[block_off..block_off + n]);
            pos += n;
        }
        Ok(())
    }
}

fn with_ext4<T>(f: impl FnOnce(&Ext4) -> Option<T>) -> Option<T> {
    let reader = Ext4BlockReader {
        dev: TEST_BLOCK_DEVICE.clone(),
    };
    let fs = Ext4::load(Box::new(reader)).ok()?;
    f(&fs)
}

fn norm(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        let mut s = String::from("/");
        s.push_str(path);
        s
    }
}

/// Read an ext4 file from judge disk into memory.
pub fn ext4_read_file(path: &str) -> Option<Vec<u8>> {
    let p = norm(path);
    with_ext4(|fs| fs.read(p.as_str()).ok())
}

/// List root directory entries from judge ext4 disk.
pub fn ext4_list_root() -> Option<Vec<String>> {
    ext4_list_dir("/")
}

/// List directory entries from a directory on judge ext4 disk.
pub fn ext4_list_dir(path: &str) -> Option<Vec<String>> {
    let p = norm(path);
    with_ext4(|fs| {
        let mut out = Vec::new();
        let rd = fs.read_dir(p.as_str()).ok()?;
        for ent in rd {
            let ent = ent.ok()?;
            let name = match ent.file_name().as_str() {
                Ok(s) => s.to_string(),
                Err(_) => continue,
            };
            out.push(name);
        }
        Some(out)
    })
}

/// Return true if the given path is a readable directory on judge disk.
pub fn ext4_is_dir(path: &str) -> bool {
    ext4_list_dir(path).is_some()
}

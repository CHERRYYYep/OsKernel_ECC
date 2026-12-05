//! Shared ELF executable and `PT_INTERP` loader used by `execve`, boot init,
//! and the judge runner.
//!
//! This module keeps normal ELF loading semantics separate from explicit
//! competition-image compatibility rules:
//! - Static ELF (no `PT_INTERP`) returns [`ElfInterp::None`].
//! - Dynamic ELF with a valid interpreter returns [`ElfInterp::Loaded`].
//! - Missing or invalid ELF / interpreter always returns an explicit
//!   [`ElfLoadError`] instead of silently falling back to static execution.

use crate::fs::{open_file, OpenFlags};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use xmas_elf::dynamic;
use xmas_elf::program::{SegmentData, Type};
use xmas_elf::ElfFile;

const ENOENT: isize = -2;
const ENOEXEC: isize = -8;

/// Explicit compatibility knobs for the competition ext4 root images
/// (`sdcard-rv.img` / `sdcard-la.img`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JudgeCompatConfig {
    /// Rewrite `/lib/*` and `/lib64/*` interpreter requests for binaries under
    /// `/glibc/` and `/musl/` to the corresponding image library directory.
    pub root_lib_aliases: bool,
    /// Ignore `PT_INTERP` on static binaries under `/glibc/` or `/musl/` whose
    /// `PT_DYNAMIC` carries no `DT_NEEDED` and no non-zero relocations
    /// (observed in `sdcard-la.img` `basic/*` tests).
    pub ignore_empty_dynamic_interp: bool,
}

impl JudgeCompatConfig {
    /// Default compatibility configuration for the current build.
    ///
    /// Set `OSKERNEL_DISABLE_JUDGE_ELF_COMPAT=1` at compile time to enforce
    /// strict Linux paths without judge-image aliases or exceptions.
    pub const fn current() -> Self {
        let enabled = option_env!("OSKERNEL_DISABLE_JUDGE_ELF_COMPAT").is_none();
        Self {
            root_lib_aliases: enabled,
            ignore_empty_dynamic_interp: enabled,
        }
    }
}

/// Resolved dynamic interpreter state for a validated ELF image.
pub enum ElfInterp {
    /// Executable is static (or exempted by explicit judge-image compat) and
    /// requires no dynamic linker.
    None,
    /// Required dynamic interpreter image was located and validated as an ELF.
    Loaded(Arc<Vec<u8>>),
}

/// Validated ELF executable paired with its resolved interpreter state.
pub struct LoadedElf {
    /// Raw executable bytes.
    pub image: Arc<Vec<u8>>,
    /// Interpreter loading result.
    pub interp: ElfInterp,
}

/// Failure modes for ELF validation and interpreter loading.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ElfLoadError {
    /// Target executable file does not exist.
    NotFound,
    /// Executable is not a valid ELF or contains a malformed `PT_INTERP`.
    InvalidFormat,
    /// Executable requests a `PT_INTERP` that does not exist.
    MissingInterpreter(String),
    /// Resolved `PT_INTERP` file exists but is not a valid ELF.
    InvalidInterpreter(String),
}

impl ElfLoadError {
    /// Convert loader failure to a negative Linux errno for `execve`.
    pub fn to_errno(&self) -> isize {
        match self {
            Self::NotFound | Self::MissingInterpreter(_) => ENOENT,
            Self::InvalidFormat | Self::InvalidInterpreter(_) => ENOEXEC,
        }
    }
}

/// Read and validate an ELF executable (and any required `PT_INTERP`) from `exec_path`.
pub fn load_elf_from_path(exec_path: &str) -> Result<LoadedElf, ElfLoadError> {
    let Some(inode) = open_file(exec_path, OpenFlags::RDONLY) else {
        return Err(ElfLoadError::NotFound);
    };
    let image = inode.read_all_arc();
    load_elf_from_bytes(exec_path, image)
}

/// Validate an already-read ELF executable and load its `PT_INTERP` if required.
///
/// Callers must call this *before* mutating process metadata or replacing the
/// current address space so that missing/invalid interpreters fail cleanly.
pub fn load_elf_from_bytes(
    exec_path: &str,
    image: Arc<Vec<u8>>,
) -> Result<LoadedElf, ElfLoadError> {
    load_elf_with_config(exec_path, image, JudgeCompatConfig::current())
}

/// Validate an ELF executable and load its interpreter under an explicit
/// [`JudgeCompatConfig`].
pub fn load_elf_with_config(
    exec_path: &str,
    image: Arc<Vec<u8>>,
    compat: JudgeCompatConfig,
) -> Result<LoadedElf, ElfLoadError> {
    if image.len() < 4 || &image[..4] != b"\x7fELF" {
        return Err(ElfLoadError::InvalidFormat);
    }
    let Ok(elf) = ElfFile::new(image.as_slice()) else {
        return Err(ElfLoadError::InvalidFormat);
    };
    let Some(raw_interp_path) = extract_pt_interp(&elf, image.as_slice())? else {
        return Ok(LoadedElf {
            image,
            interp: ElfInterp::None,
        });
    };
    if compat.ignore_empty_dynamic_interp && is_judge_empty_dynamic_elf(&elf, exec_path) {
        return Ok(LoadedElf {
            image,
            interp: ElfInterp::None,
        });
    }
    let resolved_interp = resolve_interp_path(exec_path, raw_interp_path.as_str(), compat);
    let Some(interp_inode) = open_file(resolved_interp.as_str(), OpenFlags::RDONLY) else {
        return Err(ElfLoadError::MissingInterpreter(resolved_interp));
    };
    let interp_image = interp_inode.read_all_arc();
    if interp_image.len() < 4
        || &interp_image[..4] != b"\x7fELF"
        || ElfFile::new(interp_image.as_slice()).is_err()
    {
        return Err(ElfLoadError::InvalidInterpreter(resolved_interp));
    }
    Ok(LoadedElf {
        image,
        interp: ElfInterp::Loaded(interp_image),
    })
}

fn extract_pt_interp(elf: &ElfFile, elf_data: &[u8]) -> Result<Option<String>, ElfLoadError> {
    for i in 0..elf.header.pt2.ph_count() {
        let Ok(ph) = elf.program_header(i) else {
            return Err(ElfLoadError::InvalidFormat);
        };
        if !matches!(ph.get_type(), Ok(Type::Interp)) {
            continue;
        }
        let start = ph.offset() as usize;
        let Some(end) = start.checked_add(ph.file_size() as usize) else {
            return Err(ElfLoadError::InvalidFormat);
        };
        let Some(bytes) = elf_data.get(start..end) else {
            return Err(ElfLoadError::InvalidFormat);
        };
        let nul = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        let Ok(path) = core::str::from_utf8(&bytes[..nul]) else {
            return Err(ElfLoadError::InvalidFormat);
        };
        if path.is_empty() {
            return Err(ElfLoadError::InvalidFormat);
        }
        return Ok(Some(path.to_string()));
    }
    Ok(None)
}

fn is_judge_empty_dynamic_elf(elf: &ElfFile, exec_path: &str) -> bool {
    if !(exec_path.starts_with("/musl/") || exec_path.starts_with("/glibc/")) {
        return false;
    }
    let has_dynamic = elf
        .program_iter()
        .any(|ph| matches!(ph.get_type(), Ok(Type::Dynamic)));
    if !has_dynamic {
        return false;
    }
    let needs_dynamic_loader = elf
        .program_iter()
        .filter(|ph| matches!(ph.get_type(), Ok(Type::Dynamic)))
        .flat_map(|ph| match ph.get_data(elf) {
            Ok(SegmentData::Dynamic64(entries)) => entries.iter(),
            _ => [].iter(),
        })
        .any(|entry| {
            matches!(
                entry.get_tag(),
                Ok(dynamic::Tag::Needed)
                    | Ok(dynamic::Tag::Rela)
                    | Ok(dynamic::Tag::RelaSize)
                    | Ok(dynamic::Tag::JmpRel)
                    | Ok(dynamic::Tag::PltRelSize)
            ) && entry.get_val().unwrap_or(0) != 0
        });
    !needs_dynamic_loader
}

fn resolve_interp_path(exec_path: &str, interp_path: &str, compat: JudgeCompatConfig) -> String {
    if compat.root_lib_aliases {
        if let Some(name) = interp_path
            .strip_prefix("/lib64/")
            .or_else(|| interp_path.strip_prefix("/lib/"))
        {
            if exec_path.starts_with("/glibc/") {
                return format!("/glibc/lib/{}", name);
            }
            if exec_path.starts_with("/musl/") {
                let mapped = format!("/musl/lib/{}", name);
                if open_file(mapped.as_str(), OpenFlags::RDONLY).is_some() {
                    return mapped;
                }
                if name.starts_with("ld-musl-riscv64")
                    || name.starts_with("ld-musl-loongarch")
                    || name == "ld-linux-loongarch-lp64d.so.1"
                {
                    return String::from("/musl/lib/libc.so");
                }
            }
        }
    }
    canonicalize_path(interp_path)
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

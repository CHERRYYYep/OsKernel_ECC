//! Shared ELF executable and `PT_INTERP` validator/loader used by `execve`,
//! `spawn`, boot init, and the test runner.
//!
//! ELF loading follows a strict two-phase design:
//! 1. **Validate & plan** ([`load_elf_from_path`] / [`load_elf_with_config`]):
//!    validate ELF64 headers, target `e_machine`, program header table bounds,
//!    `PT_INTERP` resolution, `PT_LOAD`/`PT_TLS` ranges, checked arithmetic,
//!    reserved kernel VA boundaries, entry point, and initial stack/TLS layout
//!    into an [`ElfLoadPlan`].
//! 2. **Commit** (`MemorySet::try_from_loaded_elf`): map the validated plan
//!    fallibly into a fresh address space without `.unwrap()` or panics.
//!
//! Normal ELF loading semantics stay separate from explicit competition-image
//! compatibility rules:
//! - Static ELF (no `PT_INTERP`) returns [`ElfInterp::None`].
//! - Dynamic ELF with a valid interpreter returns [`ElfInterp::Loaded`].
//! - Missing or invalid ELF / interpreter always returns an explicit
//!   [`ElfLoadError`] instead of silently falling back to static execution.

use crate::arch::paging;
use crate::config::{RootfsCompatConfig, PAGE_SIZE, USER_STACK_SIZE};
use crate::fs::{open_file, OpenFlags};
use crate::mm::{ElfInfo, MapPermission};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::convert::TryFrom;
use core::mem::{align_of, size_of};
use xmas_elf::dynamic;
use xmas_elf::header::{Class, Data, Machine};
use xmas_elf::program::{ProgramHeader64, SegmentData, Type};
use xmas_elf::ElfFile;

const ENOENT: isize = -2;
const ENOEXEC: isize = -8;
const ENOMEM: isize = -12;

/// Fixed virtual load bias used for the dynamic interpreter (`PT_INTERP`).
pub const INTERP_BASE: usize = 0x4000_0000;
const HEAP_HEADROOM: usize = 0x0100_0000;

#[cfg(target_arch = "riscv64")]
const EXPECTED_ELF_MACHINE: u16 = 243;
#[cfg(target_arch = "loongarch64")]
const EXPECTED_ELF_MACHINE: u16 = 258;

/// Validated mapping plan for one `PT_LOAD` segment.
#[derive(Clone, Copy, Debug)]
pub struct LoadSegmentPlan {
    /// Start byte offset in the ELF image slice.
    pub file_start: usize,
    /// Exclusive end byte offset in the ELF image slice.
    pub file_end: usize,
    /// Start virtual address in the user address space (including load bias).
    pub start_va: usize,
    /// Exclusive end virtual address in the user address space.
    pub end_va: usize,
    /// Page permissions (`MapPermission::U` plus ELF `R`/`W`/`X`).
    pub perm: MapPermission,
    /// Whether the segment carries `PF_X`.
    pub executable: bool,
}

/// Validated load plan for a single ELF image (executable or interpreter).
#[derive(Clone, Debug)]
pub struct ElfImagePlan {
    /// Validated `PT_LOAD` segments in program-header order.
    pub segments: Vec<LoadSegmentPlan>,
    /// Virtual address of the ELF entry point (including load bias).
    pub entry: usize,
    /// Virtual address of the ELF program header table (`AT_PHDR`), or 0.
    pub phdr: usize,
    /// Size of each program header entry (`AT_PHENT`).
    pub phent: usize,
    /// Number of program header entries (`AT_PHNUM`).
    pub phnum: usize,
    /// Virtual address of the `PT_TLS` template image, or 0.
    pub tls_vaddr: usize,
    /// File-backed byte count in `PT_TLS`.
    pub tls_filesz: usize,
    /// Total byte count in `PT_TLS` (including `.tbss`).
    pub tls_memsz: usize,
    /// `PT_TLS` alignment (at least 1).
    pub tls_align: usize,
    /// Page-aligned exclusive end virtual address across all `PT_LOAD` segments.
    pub max_end_va: usize,
}

/// Complete validated address-space plan for an executable and optional interpreter.
#[derive(Clone, Debug)]
pub struct ElfLoadPlan {
    /// Main executable plan.
    pub app: ElfImagePlan,
    /// Optional dynamic interpreter plan (biased by [`INTERP_BASE`]).
    pub interp: Option<ElfImagePlan>,
    /// Optional static TLS allocation range `(tls_base, tls_end)`.
    pub tls_region: Option<(usize, usize)>,
    /// Initial user stack base placed above heap headroom and static TLS.
    pub user_stack_base: usize,
    /// Linux auxv and process startup metadata.
    pub info: ElfInfo,
}

/// Resolved dynamic interpreter state for a validated ELF image.
pub enum ElfInterp {
    /// Executable is static (or exempted by explicit judge-image compat) and
    /// requires no dynamic linker.
    None,
    /// Required dynamic interpreter image was located and validated as an ELF.
    Loaded(Arc<Vec<u8>>),
}

/// Validated ELF executable paired with its resolved interpreter and load plan.
pub struct LoadedElf {
    /// Raw executable bytes.
    pub image: Arc<Vec<u8>>,
    /// Interpreter loading result.
    pub interp: ElfInterp,
    /// Pre-validated mapping and layout plan ready for `MemorySet` construction.
    pub plan: ElfLoadPlan,
}

/// Failure modes for ELF validation, interpreter loading, and address-space commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ElfLoadError {
    /// Target executable file does not exist.
    NotFound,
    /// Executable is not a valid ELF or has malformed headers/segments.
    InvalidFormat,
    /// Executable requests a `PT_INTERP` that does not exist.
    MissingInterpreter(String),
    /// Resolved `PT_INTERP` file exists but is not a valid ELF for this target.
    InvalidInterpreter(String),
    /// Physical memory was exhausted while constructing the new address space.
    OutOfMemory,
}

impl ElfLoadError {
    /// Convert loader failure to a negative Linux errno for `execve` / `spawn`.
    pub fn to_errno(&self) -> isize {
        match self {
            Self::NotFound | Self::MissingInterpreter(_) => ENOENT,
            Self::InvalidFormat | Self::InvalidInterpreter(_) => ENOEXEC,
            Self::OutOfMemory => ENOMEM,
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
/// current address space so that malformed ELFs or missing/invalid interpreters
/// fail cleanly.
pub fn load_elf_from_bytes(
    exec_path: &str,
    image: Arc<Vec<u8>>,
) -> Result<LoadedElf, ElfLoadError> {
    load_elf_with_config(exec_path, image, RootfsCompatConfig::current())
}

/// Validate an ELF executable and load its interpreter under an explicit
/// [`RootfsCompatConfig`].
pub fn load_elf_with_config(
    exec_path: &str,
    image: Arc<Vec<u8>>,
    compat: RootfsCompatConfig,
) -> Result<LoadedElf, ElfLoadError> {
    let elf = parse_validated_elf_header(image.as_slice(), ElfLoadError::InvalidFormat)?;
    let app_plan = validate_elf_image(&elf, image.as_slice(), 0, ElfLoadError::InvalidFormat)?;

    let raw_interp_path = extract_pt_interp(&elf, image.as_slice())?;
    let use_interp = match raw_interp_path {
        None => None,
        Some(_) if compat.ignore_empty_dynamic_interp && is_judge_empty_dynamic_elf(&elf, image.as_slice(), exec_path) => {
            None
        }
        Some(path) => Some(path),
    };

    let (interp, interp_plan) = match use_interp {
        None => (ElfInterp::None, None),
        Some(raw_interp_path) => {
            let resolved_interp = resolve_interp_path(exec_path, raw_interp_path.as_str(), compat);
            let Some(interp_inode) = open_file(resolved_interp.as_str(), OpenFlags::RDONLY) else {
                return Err(ElfLoadError::MissingInterpreter(resolved_interp));
            };
            let interp_image = interp_inode.read_all_arc();
            let interp_elf = parse_validated_elf_header(
                interp_image.as_slice(),
                ElfLoadError::InvalidInterpreter(resolved_interp.clone()),
            )?;
            let plan = validate_elf_image(
                &interp_elf,
                interp_image.as_slice(),
                INTERP_BASE,
                ElfLoadError::InvalidInterpreter(resolved_interp),
            )?;
            (ElfInterp::Loaded(interp_image), Some(plan))
        }
    };

    let plan = build_load_plan(app_plan, interp_plan)?;
    Ok(LoadedElf {
        image,
        interp,
        plan,
    })
}

fn align_up_checked(value: usize, align: usize) -> Option<usize> {
    let mask = align.checked_sub(1)?;
    value.checked_add(mask).map(|v| v & !mask)
}

fn page_range(seg: &LoadSegmentPlan) -> Option<(usize, usize)> {
    let start = seg.start_va & !(PAGE_SIZE - 1);
    let end = align_up_checked(seg.end_va, PAGE_SIZE)?;
    Some((start, end))
}

fn parse_validated_elf_header<'a>(
    elf_data: &'a [u8],
    invalid_err: ElfLoadError,
) -> Result<ElfFile<'a>, ElfLoadError> {
    if elf_data.len() < 64 || &elf_data[..4] != b"\x7fELF" {
        return Err(invalid_err);
    }
    let Ok(elf) = ElfFile::new(elf_data) else {
        return Err(invalid_err);
    };
    if elf.header.pt1.class() != Class::SixtyFour || elf.header.pt1.data() != Data::LittleEndian {
        return Err(invalid_err);
    }
    if elf.header.pt2.machine().as_machine() != Machine::Other(EXPECTED_ELF_MACHINE) {
        return Err(invalid_err);
    }
    let ph_count = usize::from(elf.header.pt2.ph_count());
    let ph_entry_size = usize::from(elf.header.pt2.ph_entry_size());
    let Ok(ph_offset) = usize::try_from(elf.header.pt2.ph_offset()) else {
        return Err(invalid_err);
    };
    if ph_count == 0
        || ph_entry_size != size_of::<ProgramHeader64>()
        || ph_offset < 64
        || ((elf_data.as_ptr() as usize).wrapping_add(ph_offset)) % align_of::<ProgramHeader64>()
            != 0
    {
        return Err(invalid_err);
    }
    let Some(ph_table_bytes) = ph_count.checked_mul(ph_entry_size) else {
        return Err(invalid_err);
    };
    let Some(ph_table_end) = ph_offset.checked_add(ph_table_bytes) else {
        return Err(invalid_err);
    };
    if ph_table_end > elf_data.len() {
        return Err(invalid_err);
    }
    Ok(elf)
}

fn validate_elf_image(
    elf: &ElfFile,
    elf_data: &[u8],
    load_bias: usize,
    invalid_err: ElfLoadError,
) -> Result<ElfImagePlan, ElfLoadError> {
    let ph_count = elf.header.pt2.ph_count();
    let ph_offset = usize::try_from(elf.header.pt2.ph_offset()).map_err(|_| invalid_err.clone())?;
    let ph_entry_size = usize::from(elf.header.pt2.ph_entry_size());

    let mut segments: Vec<LoadSegmentPlan> = Vec::new();
    let mut phdr = 0usize;
    let mut tls_vaddr = 0usize;
    let mut tls_filesz = 0usize;
    let mut tls_memsz = 0usize;
    let mut tls_align = 1usize;
    let mut max_end_va = 0usize;

    for i in 0..ph_count {
        let Ok(ph) = elf.program_header(i) else {
            return Err(invalid_err);
        };
        let Ok(ph_type) = ph.get_type() else {
            return Err(invalid_err);
        };
        match ph_type {
            Type::Tls => {
                let Ok(vaddr) = usize::try_from(ph.virtual_addr()) else {
                    return Err(invalid_err);
                };
                let Ok(filesz) = usize::try_from(ph.file_size()) else {
                    return Err(invalid_err);
                };
                let Ok(memsz) = usize::try_from(ph.mem_size()) else {
                    return Err(invalid_err);
                };
                let Ok(align) = usize::try_from(ph.align()) else {
                    return Err(invalid_err);
                };
                if filesz > memsz {
                    return Err(invalid_err);
                }
                let Some(biased_vaddr) = load_bias.checked_add(vaddr) else {
                    return Err(invalid_err);
                };
                let Some(tls_end) = biased_vaddr.checked_add(memsz) else {
                    return Err(invalid_err);
                };
                if memsz > 0 && paging::overlaps_reserved_kernel_va(biased_vaddr, tls_end) {
                    return Err(invalid_err);
                }
                tls_vaddr = biased_vaddr;
                tls_filesz = filesz;
                tls_memsz = memsz;
                tls_align = align.max(1);
            }
            Type::Load => {
                let Ok(file_start) = usize::try_from(ph.offset()) else {
                    return Err(invalid_err);
                };
                let Ok(file_size) = usize::try_from(ph.file_size()) else {
                    return Err(invalid_err);
                };
                let Ok(mem_size) = usize::try_from(ph.mem_size()) else {
                    return Err(invalid_err);
                };
                let Ok(vaddr) = usize::try_from(ph.virtual_addr()) else {
                    return Err(invalid_err);
                };
                if file_size > mem_size {
                    return Err(invalid_err);
                }
                let Some(file_end) = file_start.checked_add(file_size) else {
                    return Err(invalid_err);
                };
                if file_end > elf_data.len() {
                    return Err(invalid_err);
                }
                let Some(start_va) = load_bias.checked_add(vaddr) else {
                    return Err(invalid_err);
                };
                let Some(end_va) = start_va.checked_add(mem_size) else {
                    return Err(invalid_err);
                };
                if phdr == 0 && ph_offset >= file_start && ph_offset < file_end {
                    let Some(phdr_va) = start_va.checked_add(ph_offset - file_start) else {
                        return Err(invalid_err);
                    };
                    phdr = phdr_va;
                }
                if mem_size == 0 {
                    continue;
                }
                let page_start = start_va & !(PAGE_SIZE - 1);
                let Some(page_end) = align_up_checked(end_va, PAGE_SIZE) else {
                    return Err(invalid_err);
                };
                if paging::overlaps_reserved_kernel_va(page_start, page_end) {
                    return Err(invalid_err);
                }
                if segments
                    .iter()
                    .any(|prev| start_va < prev.end_va && end_va > prev.start_va)
                {
                    return Err(invalid_err);
                }
                let mut perm = MapPermission::U;
                let ph_flags = ph.flags();
                if ph_flags.is_read() {
                    perm |= MapPermission::R;
                }
                if ph_flags.is_write() {
                    perm |= MapPermission::W;
                }
                if ph_flags.is_execute() {
                    perm |= MapPermission::X;
                }
                segments.push(LoadSegmentPlan {
                    file_start,
                    file_end,
                    start_va,
                    end_va,
                    perm,
                    executable: ph_flags.is_execute(),
                });
                if page_end > max_end_va {
                    max_end_va = page_end;
                }
            }
            _ => {}
        }
    }

    if segments.is_empty() {
        return Err(invalid_err);
    }

    let Ok(raw_entry) = usize::try_from(elf.header.pt2.entry_point()) else {
        return Err(invalid_err);
    };
    let Some(entry) = load_bias.checked_add(raw_entry) else {
        return Err(invalid_err);
    };
    let Some(entry_end) = entry.checked_add(4) else {
        return Err(invalid_err);
    };
    if paging::overlaps_reserved_kernel_va(entry, entry_end)
        || !segments
            .iter()
            .any(|seg| entry >= seg.start_va && entry < seg.end_va)
    {
        return Err(invalid_err);
    }

    if tls_memsz > 0 && tls_filesz > 0 {
        let Some(tls_file_end) = tls_vaddr.checked_add(tls_filesz) else {
            return Err(invalid_err);
        };
        let tls_covered = segments
            .iter()
            .any(|seg| tls_vaddr >= seg.start_va && tls_file_end <= seg.end_va);
        if !tls_covered {
            return Err(invalid_err);
        }
    }

    Ok(ElfImagePlan {
        segments,
        entry,
        phdr,
        phent: ph_entry_size,
        phnum: usize::from(ph_count),
        tls_vaddr,
        tls_filesz,
        tls_memsz,
        tls_align,
        max_end_va,
    })
}

fn build_load_plan(
    app: ElfImagePlan,
    interp: Option<ElfImagePlan>,
) -> Result<ElfLoadPlan, ElfLoadError> {
    if let Some(ref interp_plan) = interp {
        for app_seg in &app.segments {
            let Some((a_start, a_end)) = page_range(app_seg) else {
                return Err(ElfLoadError::InvalidFormat);
            };
            for interp_seg in &interp_plan.segments {
                let Some((i_start, i_end)) = page_range(interp_seg) else {
                    return Err(ElfLoadError::InvalidFormat);
                };
                if a_start < i_end && a_end > i_start {
                    return Err(ElfLoadError::InvalidFormat);
                }
            }
        }
    }

    let max_end_va = match &interp {
        Some(interp_plan) => app.max_end_va.max(interp_plan.max_end_va),
        None => app.max_end_va,
    };
    let heap_bottom = max_end_va;
    let mut user_stack_base = heap_bottom
        .checked_add(HEAP_HEADROOM)
        .ok_or(ElfLoadError::InvalidFormat)?;
    let mut tls_base = 0usize;
    let mut tls_region = None;

    if app.tls_memsz != 0 {
        tls_base = user_stack_base;
        let tls_raw = app
            .tls_memsz
            .checked_add(0x800 + 256)
            .ok_or(ElfLoadError::InvalidFormat)?;
        let tls_len = align_up_checked(tls_raw.max(0x1000), PAGE_SIZE)
            .ok_or(ElfLoadError::InvalidFormat)?;
        let tls_end = tls_base
            .checked_add(tls_len)
            .ok_or(ElfLoadError::InvalidFormat)?;
        if paging::overlaps_reserved_kernel_va(tls_base, tls_end) {
            return Err(ElfLoadError::InvalidFormat);
        }
        tls_region = Some((tls_base, tls_end));
        user_stack_base = tls_end
            .checked_add(PAGE_SIZE)
            .ok_or(ElfLoadError::InvalidFormat)?;
    }

    let stack_end = user_stack_base
        .checked_add(USER_STACK_SIZE)
        .ok_or(ElfLoadError::InvalidFormat)?;
    if paging::overlaps_reserved_kernel_va(user_stack_base, stack_end) {
        return Err(ElfLoadError::InvalidFormat);
    }

    let (entry, at_base) = match &interp {
        Some(interp_plan) => (interp_plan.entry, INTERP_BASE),
        None => (app.entry, 0),
    };
    let info = ElfInfo {
        entry,
        at_entry: app.entry,
        phdr: app.phdr,
        phent: app.phent,
        phnum: app.phnum,
        at_base,
        tls_vaddr: app.tls_vaddr,
        tls_filesz: app.tls_filesz,
        tls_memsz: app.tls_memsz,
        tls_align: app.tls_align,
        tls_base,
        heap_bottom,
    };

    Ok(ElfLoadPlan {
        app,
        interp,
        tls_region,
        user_stack_base,
        info,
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
        let Ok(start) = usize::try_from(ph.offset()) else {
            return Err(ElfLoadError::InvalidFormat);
        };
        let Ok(file_size) = usize::try_from(ph.file_size()) else {
            return Err(ElfLoadError::InvalidFormat);
        };
        let Some(end) = start.checked_add(file_size) else {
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

fn is_judge_empty_dynamic_elf(elf: &ElfFile, elf_data: &[u8], exec_path: &str) -> bool {
    if !(exec_path.starts_with("/musl/") || exec_path.starts_with("/glibc/")) {
        return false;
    }
    let mut has_dynamic = false;
    let mut needs_dynamic_loader = false;
    for i in 0..elf.header.pt2.ph_count() {
        let Ok(ph) = elf.program_header(i) else {
            return false;
        };
        if !matches!(ph.get_type(), Ok(Type::Dynamic)) {
            continue;
        }
        has_dynamic = true;
        let (Ok(start), Ok(file_size)) = (
            usize::try_from(ph.offset()),
            usize::try_from(ph.file_size()),
        ) else {
            return false;
        };
        let Some(end) = start.checked_add(file_size) else {
            return false;
        };
        if end > elf_data.len()
            || file_size % 16 != 0
            || ((elf_data.as_ptr() as usize).wrapping_add(start)) % 8 != 0
        {
            return false;
        }
        if let Ok(SegmentData::Dynamic64(entries)) = ph.get_data(elf) {
            if entries.iter().any(|entry| {
                matches!(
                    entry.get_tag(),
                    Ok(dynamic::Tag::Needed)
                        | Ok(dynamic::Tag::Rela)
                        | Ok(dynamic::Tag::RelaSize)
                        | Ok(dynamic::Tag::JmpRel)
                        | Ok(dynamic::Tag::PltRelSize)
                ) && entry.get_val().unwrap_or(0) != 0
            }) {
                needs_dynamic_loader = true;
                break;
            }
        }
    }
    has_dynamic && !needs_dynamic_loader
}

fn resolve_interp_path(exec_path: &str, interp_path: &str, compat: RootfsCompatConfig) -> String {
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

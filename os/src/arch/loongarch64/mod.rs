//! LoongArch64 architecture backend.

use core::arch::global_asm;

global_asm!(include_str!("entry.S"));

pub mod platform;
pub mod context;
pub mod pci;
pub mod paging;
pub mod switch;
pub mod trap;
pub mod trap_context;

use core::sync::atomic::{AtomicU8, Ordering};

/// Probe whether the host CPU/emulator suffers from the QEMU 8.x `trans_ll_w`
/// bug where `ll.w rd, rd, 0` clobbers `lladdr` with the loaded value.
fn needs_ll_rd_eq_rj_workaround() -> bool {
    static STATE: AtomicU8 = AtomicU8::new(0);
    match STATE.load(Ordering::Relaxed) {
        1 => return true,
        2 => return false,
        _ => {}
    }
    let mut cell: u32 = 0;
    let ptr = &mut cell as *mut u32;
    let mut succeeded = false;
    for _ in 0..2 {
        let res: usize;
        unsafe {
            // SAFETY: `ptr` points to a 4-byte-aligned live `u32` on the
            // kernel stack. Pinning `ptr` in `$t1` and testing `ll.w $t0, $t0, 0`
            // followed by `sc.w $t0, $t1, 0` checks whether `rd == rj` preserves
            // the reservation address without corrupting any other state.
            core::arch::asm!(
                "move $t0, $t1",
                "ll.w $t0, $t0, 0",
                "addi.w $t0, $t0, 1",
                "sc.w $t0, $t1, 0",
                in("$t1") ptr,
                lateout("$t0") res,
                options(nostack),
            );
        }
        if res != 0 {
            succeeded = true;
            break;
        }
    }
    let affected = !succeeded;
    STATE.store(if affected { 1 } else { 2 }, Ordering::Relaxed);
    affected
}

/// Rewrite semantically equivalent `addi.d rd, rj, si12; ll.{w,d} rd, rd, 0`
/// sequences in newly mapped user executable pages to `ll.{w,d} rd, rj, si12`
/// when running on an affected QEMU 8.x TCG backend.
pub fn patch_user_exec_pages(pages: &mut [&mut [u8]]) {
    if !needs_ll_rd_eq_rj_workaround() {
        return;
    }
    let mut prev_insn = 0u32;
    let mut patched_any = false;
    for page in pages.iter_mut() {
        for chunk in page.chunks_exact_mut(4) {
            let insn = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            let op8 = insn >> 24;
            let si14 = (insn >> 10) & 0x3fff;
            let rj2 = (insn >> 5) & 0x1f;
            let rd2 = insn & 0x1f;
            if (op8 == 0x20 || op8 == 0x22) && si14 == 0 && rd2 != 0 && rd2 == rj2 {
                let prev_op10 = prev_insn >> 22;
                let prev_rd = prev_insn & 0x1f;
                let prev_rj = (prev_insn >> 5) & 0x1f;
                let si12 = ((((prev_insn >> 10) & 0xfff) as i32) << 20) >> 20;
                if prev_op10 == 0x00b && prev_rd == rd2 && prev_rj != prev_rd && (si12 & 3) == 0 {
                    let new_si14 = ((si12 >> 2) as u32) & 0x3fff;
                    let patched = (op8 << 24) | (new_si14 << 10) | (prev_rj << 5) | prev_rd;
                    chunk.copy_from_slice(&patched.to_le_bytes());
                    patched_any = true;
                }
            }
            prev_insn = insn;
        }
    }
    if patched_any {
        unsafe {
            // SAFETY: `ibar 0` synchronizes the instruction fetch pipeline
            // after rewriting newly populated executable pages.
            core::arch::asm!("ibar 0", options(nostack));
        }
    }
}

/// Synchronize data and instruction caches after `exec` populates new user code.
pub fn sync_exec_code() {
    unsafe {
        // SAFETY: `dbar 0` + `ibar 0` ensures newly copied user executable
        // pages are visible to instruction fetch before returning to PLV3.
        core::arch::asm!("dbar 0", "ibar 0", options(nostack));
    }
}

/// Normalize architecture-specific `clone(2)` argument order to
/// `(flags, stack, ptid, tls, ctid)`.
pub const fn syscall_clone_args(args: [usize; 6]) -> (usize, usize, usize, usize, usize) {
    // LoongArch64 musl `__clone` passes `ctid` in `$a3` and `tls` in `$a4`.
    (args[0], args[1], args[2], args[4], args[3])
}

/// Return whether a LoongArch64 ELF with `PT_INTERP` actually needs dynamic
/// interpreter loading (some static PIE binaries carry an empty `PT_DYNAMIC`).
pub fn elf_needs_interp(elf_data: &[u8]) -> bool {
    use xmas_elf::dynamic;
    use xmas_elf::program::Type;
    use xmas_elf::ElfFile;

    let Ok(elf) = ElfFile::new(elf_data) else {
        return true;
    };
    elf.program_iter()
        .filter(|ph| matches!(ph.get_type(), Ok(Type::Dynamic)))
        .flat_map(|ph| match ph.get_data(&elf) {
            Ok(xmas_elf::program::SegmentData::Dynamic64(entries)) => entries.iter(),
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
        })
}

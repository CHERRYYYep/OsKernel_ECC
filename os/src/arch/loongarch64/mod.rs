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

use core::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

/// Explicit compatibility configuration for the QEMU `virt` 8.x TCG
/// `ll.{w,d} rd, rd, 0` workaround.
///
/// This workaround is **not** a general ELF loader guarantee; it exists solely
/// to keep user atomics working on affected QEMU 8.x TCG builds and can be
/// disabled at compile time with `OSKERNEL_DISABLE_QEMU_LA_LL_WORKAROUND=1`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QemuLlWorkaroundConfig {
    /// Whether the QEMU `virt` `ll.{w,d}` workaround is compiled in and enabled.
    pub enabled: bool,
}

impl QemuLlWorkaroundConfig {
    /// Active configuration for the current build.
    pub const fn current() -> Self {
        Self {
            enabled: option_env!("OSKERNEL_DISABLE_QEMU_LA_LL_WORKAROUND").is_none(),
        }
    }
}

/// Runtime observability snapshot for the QEMU `virt` `ll.{w,d}` workaround.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QemuLlWorkaroundStats {
    /// Whether the workaround option is enabled in this build.
    pub enabled: bool,
    /// Whether the runtime probe observed the QEMU 8.x `ll.w rd, rd, 0` bug.
    pub detected_bug: bool,
    /// Number of user executable ELF segments rewritten.
    pub patched_segments: usize,
    /// Total number of `ll.{w,d}` instructions rewritten across those segments.
    pub patched_instructions: usize,
}

static QEMU_LL_PROBE_STATE: AtomicU8 = AtomicU8::new(0);
static QEMU_LL_LOGGED_NOTICE: AtomicBool = AtomicBool::new(false);
static QEMU_LL_PATCHED_SEGMENTS: AtomicUsize = AtomicUsize::new(0);
static QEMU_LL_PATCHED_INSNS: AtomicUsize = AtomicUsize::new(0);

/// Probe whether the host CPU/emulator suffers from the QEMU 8.x `trans_ll_w`
/// bug where `ll.w rd, rd, 0` clobbers `lladdr` with the loaded value.
fn needs_ll_rd_eq_rj_workaround() -> bool {
    if !QemuLlWorkaroundConfig::current().enabled {
        return false;
    }
    match QEMU_LL_PROBE_STATE.load(Ordering::Relaxed) {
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
    QEMU_LL_PROBE_STATE.store(if affected { 1 } else { 2 }, Ordering::Relaxed);
    if affected && !QEMU_LL_LOGGED_NOTICE.swap(true, Ordering::Relaxed) {
        crate::println!(
            "[kernel-la][compat] QEMU 8.x ll.w/ll.d rd==rj bug detected; QEMU virt exec-page workaround active (set OSKERNEL_DISABLE_QEMU_LA_LL_WORKAROUND=1 to disable)"
        );
    }
    affected
}

/// Return current runtime statistics for the QEMU `virt` `ll.{w,d}` workaround.
pub fn qemu_ll_workaround_stats() -> QemuLlWorkaroundStats {
    QemuLlWorkaroundStats {
        enabled: QemuLlWorkaroundConfig::current().enabled,
        detected_bug: QEMU_LL_PROBE_STATE.load(Ordering::Relaxed) == 1,
        patched_segments: QEMU_LL_PATCHED_SEGMENTS.load(Ordering::Relaxed),
        patched_instructions: QEMU_LL_PATCHED_INSNS.load(Ordering::Relaxed),
    }
}

/// Log a one-line summary of active LoongArch64 QEMU `virt` compatibility
/// workarounds before shutdown.
pub fn log_compat_summary() {
    let stats = qemu_ll_workaround_stats();
    if !stats.enabled || stats.detected_bug || stats.patched_instructions > 0 {
        crate::println!(
            "[kernel-la][compat] qemu-virt ll.{{w,d}} workaround: enabled={} detected_bug={} patched_segments={} patched_insns={}",
            stats.enabled,
            stats.detected_bug,
            stats.patched_segments,
            stats.patched_instructions,
        );
    }
}

/// Optional QEMU `virt` 8.x TCG compatibility workaround: rewrite adjacent
/// `addi.d rd, rj, si12; ll.{w,d} rd, rd, 0` pairs in newly mapped user
/// executable pages to `ll.{w,d} rd, rj, si12`.
///
/// Skipped when `OSKERNEL_DISABLE_QEMU_LA_LL_WORKAROUND` is set or when the
/// runtime probe confirms compliant `ll.w`/`sc.w` hardware/emulator behavior.
pub fn patch_user_exec_pages(pages: &mut [&mut [u8]]) {
    if !needs_ll_rd_eq_rj_workaround() {
        return;
    }
    let mut prev_insn = 0u32;
    let mut patched_in_segment = 0usize;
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
                    patched_in_segment += 1;
                }
            }
            prev_insn = insn;
        }
    }
    if patched_in_segment > 0 {
        QEMU_LL_PATCHED_SEGMENTS.fetch_add(1, Ordering::Relaxed);
        QEMU_LL_PATCHED_INSNS.fetch_add(patched_in_segment, Ordering::Relaxed);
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

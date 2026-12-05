//! Architecture-independent kernel constants and platform re-exports.

/// User application stack size.
pub const USER_STACK_SIZE: usize = 256 * 1024;
/// Kernel stack size per task (defined by the active architecture platform).
pub use crate::arch::platform::KERNEL_STACK_SIZE;
/// Kernel heap size.
pub const KERNEL_HEAP_SIZE: usize = 0x400_0000;
/// Page size (4 KiB).
pub use crate::arch::paging::PAGE_SIZE;
/// Page size shift bits.
pub use crate::arch::paging::PAGE_SIZE_BITS;
/// Virtual address of the trap trampoline page.
pub use crate::arch::paging::TRAMPOLINE;
/// Base virtual address of per-task trap contexts.
pub use crate::arch::paging::TRAP_CONTEXT_BASE;
/// End of usable physical memory.
pub use crate::arch::platform::MEMORY_END;
/// Platform clock frequency and MMIO ranges.
pub use crate::arch::platform::{CLOCK_FREQ, MMIO};

/// Explicit compatibility knobs for non-standard competition ext4 rootfs
/// images (`sdcard-rv.img` / `sdcard-la.img`), where shared libraries and
/// BusyBox live under `/musl/` and `/glibc/` instead of `/lib`, `/lib64`, and
/// `/bin`.
///
/// Set `OSKERNEL_STRICT_ROOTFS=1` at compile time to disable all rootfs
/// path rewrites and synthetic applets for a clean standard Linux rootfs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RootfsCompatConfig {
    /// Rewrite `/lib/*` and `/lib64/*` lookups to `/glibc/lib/*` or
    /// `/musl/lib/*` in VFS `open_file` and ELF `PT_INTERP` resolution.
    pub root_lib_aliases: bool,
    /// Synthesize `/bin/<applet>`, `/usr/bin/<applet>`, `/musl/<applet>`, and
    /// `/glibc/<applet>` lookups to the image's BusyBox binary.
    pub synthetic_busybox_applets: bool,
    /// Ignore `PT_INTERP` on static PIE binaries under `/glibc/` or `/musl/`
    /// whose `PT_DYNAMIC` carries no `DT_NEEDED` and no non-zero relocations.
    pub ignore_empty_dynamic_interp: bool,
}

impl RootfsCompatConfig {
    /// Active rootfs compatibility configuration for the current build.
    pub const fn current() -> Self {
        let strict = option_env!("OSKERNEL_STRICT_ROOTFS").is_some();
        let elf_compat = !strict && option_env!("OSKERNEL_DISABLE_JUDGE_ELF_COMPAT").is_none();
        Self {
            root_lib_aliases: elf_compat,
            synthetic_busybox_applets: !strict,
            ignore_empty_dynamic_interp: elf_compat,
        }
    }
}

//! Architecture-specific interfaces.
//!
//! The kernel currently builds and runs on RISC-V 64. This module provides a
//! narrow boundary for platform and architecture hooks while keeping the
//! existing RISC-V implementation in place.

#[cfg(target_arch = "riscv64")]
pub mod riscv64;

#[cfg(target_arch = "loongarch64")]
pub mod loongarch64;

#[cfg(target_arch = "riscv64")]
pub use riscv64::context;

#[cfg(target_arch = "loongarch64")]
pub use loongarch64::context;

#[cfg(target_arch = "riscv64")]
pub use riscv64::platform;

#[cfg(target_arch = "loongarch64")]
pub use loongarch64::platform;

#[cfg(target_arch = "loongarch64")]
pub use loongarch64::pci;

#[cfg(target_arch = "riscv64")]
pub use riscv64::paging;

#[cfg(target_arch = "loongarch64")]
pub use loongarch64::paging;

#[cfg(target_arch = "riscv64")]
pub use riscv64::switch;

#[cfg(target_arch = "loongarch64")]
pub use loongarch64::switch;

#[cfg(target_arch = "riscv64")]
pub use riscv64::trap;

#[cfg(target_arch = "loongarch64")]
pub use loongarch64::trap;

#[cfg(target_arch = "riscv64")]
pub use riscv64::trap_context;

#[cfg(target_arch = "loongarch64")]
pub use loongarch64::trap_context;

/// Optional platform-compatibility hook for newly loaded executable user pages.
///
/// This is a no-op on RISC-V and is **not** a generic ELF loader guarantee.
#[cfg(target_arch = "riscv64")]
pub fn patch_user_exec_pages(_pages: &mut [&mut [u8]]) {}

/// Optional platform-compatibility hook for newly loaded executable user pages
/// (QEMU `virt` 8.x `ll.{w,d}` workaround on LoongArch64; disableable via
/// `OSKERNEL_DISABLE_QEMU_LA_LL_WORKAROUND=1`).
#[cfg(target_arch = "loongarch64")]
pub use loongarch64::patch_user_exec_pages;

/// Log any active architecture/platform compatibility workaround summary before
/// shutdown (no-op on RISC-V).
#[cfg(target_arch = "riscv64")]
pub fn log_compat_summary() {}

/// Log any active architecture/platform compatibility workaround summary before
/// shutdown.
#[cfg(target_arch = "loongarch64")]
pub use loongarch64::log_compat_summary;

/// Synchronize instruction fetch after `exec` replaces user code (RISC-V
/// executes `fence.i` in `jump_to_restore`).
#[cfg(target_arch = "riscv64")]
pub fn sync_exec_code() {}

/// Synchronize instruction fetch after `exec` replaces user code.
#[cfg(target_arch = "loongarch64")]
pub use loongarch64::sync_exec_code;

/// Normalize `clone(2)` syscall registers to `(flags, stack, ptid, tls, ctid)`.
#[cfg(target_arch = "riscv64")]
pub const fn syscall_clone_args(args: [usize; 6]) -> (usize, usize, usize, usize, usize) {
    (args[0], args[1], args[2], args[3], args[4])
}

/// Normalize `clone(2)` syscall registers to `(flags, stack, ptid, tls, ctid)`.
#[cfg(target_arch = "loongarch64")]
pub use loongarch64::syscall_clone_args;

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
pub use riscv64::sbi;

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

/// Apply architecture-specific erratum workarounds to newly loaded executable
/// user pages (no-op on RISC-V).
#[cfg(target_arch = "riscv64")]
pub fn patch_user_exec_pages(_pages: &mut [&mut [u8]]) {}

/// Apply architecture-specific erratum workarounds to newly loaded executable
/// user pages.
#[cfg(target_arch = "loongarch64")]
pub use loongarch64::patch_user_exec_pages;

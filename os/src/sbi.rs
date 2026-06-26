//! Compatibility wrappers for RISC-V SBI helpers.
//!
//! New code should use [`crate::arch::platform`] instead of depending on this
//! module directly.

pub use crate::arch::riscv64::sbi::*;

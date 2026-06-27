//! LoongArch64 architecture backend skeleton.
//!
//! This backend is intentionally minimal at the current stage. It only
//! contains enough platform description for building a real LoongArch64 ELF.

pub mod platform;
pub mod context;
pub mod pci;
pub mod paging;
pub mod switch;
pub mod trap;
pub mod trap_context;

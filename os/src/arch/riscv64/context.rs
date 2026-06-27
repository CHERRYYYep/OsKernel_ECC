//! RISC-V 64 task context layout.

use crate::trap::trap_return;

/// RISC-V kernel task context.
///
/// The layout is matched by `os/src/task/switch.S`: `ra`, `sp`, then
/// callee-saved registers `s0..s11`.
#[repr(C)]
pub struct TaskContext {
    /// Return address after task switching.
    ra: usize,
    /// Kernel stack pointer.
    sp: usize,
    /// RISC-V callee-saved registers `s0..s11`.
    s: [usize; 12],
}

impl TaskContext {
    /// Create an empty task context.
    pub fn zero_init() -> Self {
        Self {
            ra: 0,
            sp: 0,
            s: [0; 12],
        }
    }

    /// Create a task context that enters the RISC-V trap return path.
    pub fn goto_trap_return(kstack_ptr: usize) -> Self {
        Self {
            ra: trap_return as *const () as usize,
            sp: kstack_ptr,
            s: [0; 12],
        }
    }
}

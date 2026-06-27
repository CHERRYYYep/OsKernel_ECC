//! LoongArch64 task context layout for the future scheduler path.

use super::trap::trap_return;

/// LoongArch64 kernel task context.
///
/// The layout is matched by `switch.S`: `ra`, `sp`, `fp`, then callee-saved
/// registers `$r23..$r31`.
#[repr(C)]
pub struct TaskContext {
    /// Return address, `$r1`.
    ra: usize,
    /// Stack pointer, `$r3`.
    sp: usize,
    /// Frame pointer, `$r22`.
    fp: usize,
    /// Callee-saved registers `$r23..$r31`.
    s: [usize; 9],
}

impl TaskContext {
    /// Create an empty LoongArch64 task context.
    pub const fn zero_init() -> Self {
        Self {
            ra: 0,
            sp: 0,
            fp: 0,
            s: [0; 9],
        }
    }

    /// Create a context that starts executing a kernel function on `stack_top`.
    pub const fn new_kernel_thread(entry: usize, stack_top: usize) -> Self {
        Self {
            ra: entry,
            sp: stack_top,
            fp: 0,
            s: [0; 9],
        }
    }

    /// Create a context that enters the LoongArch64 trap return path.
    pub fn goto_trap_return(kstack_ptr: usize) -> Self {
        Self {
            ra: trap_return as *const () as usize,
            sp: kstack_ptr,
            fp: 0,
            s: [0; 9],
        }
    }
}

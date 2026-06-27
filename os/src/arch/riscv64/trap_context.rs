//! RISC-V 64 user trap context layout.

use riscv::register::sstatus::{self, Sstatus, SPP};

/// Offset from the RISC-V thread pointer to the static TLS block base.
pub const TLS_TP_OFFSET: usize = 0x800;

/// Trap context structure containing `sstatus`, `sepc`, and registers.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct TrapContext {
    /// General-Purpose Register x0-31
    pub x: [usize; 32],
    /// Supervisor Status Register
    pub sstatus: Sstatus,
    /// Supervisor Exception Program Counter
    pub sepc: usize,
    /// Token of kernel address space
    pub kernel_satp: usize,
    /// Kernel stack pointer of the current application
    pub kernel_sp: usize,
    /// Virtual address of trap handler entry point in kernel
    pub trap_handler: usize,
    /// Floating-point registers f0-f31.
    pub f: [usize; 32],
    /// Floating-point control/status register.
    pub fcsr: usize,
}

impl TrapContext {
    /// put the sp(stack pointer) into x\[2\] field of TrapContext
    pub fn set_sp(&mut self, sp: usize) {
        self.x[2] = sp;
    }

    /// Store the userspace thread pointer.
    pub fn set_thread_pointer(&mut self, tp: usize) {
        self.x[4] = tp;
    }

    /// Store the userspace return value.
    pub fn set_return_value(&mut self, value: usize) {
        self.x[10] = value;
    }

    /// Store the kernel stack pointer used after trapping into the kernel.
    pub fn set_kernel_sp(&mut self, sp: usize) {
        self.kernel_sp = sp;
    }

    /// init the trap context of an application
    pub fn app_init_context(
        entry: usize,
        sp: usize,
        kernel_satp: usize,
        kernel_sp: usize,
        trap_handler: usize,
    ) -> Self {
        let mut sstatus = sstatus::read();
        // set CPU privilege to User after trapping back
        sstatus.set_spp(SPP::User);
        let mut cx = Self {
            x: [0; 32],
            sstatus,
            sepc: entry,  // entry point of app
            kernel_satp,  // addr of page table
            kernel_sp,    // kernel stack
            trap_handler, // addr of trap_handler function
            f: [0; 32],
            fcsr: 0,
        };
        cx.set_sp(sp); // app's user stack pointer
        cx // return initial Trap Context of app
    }
}

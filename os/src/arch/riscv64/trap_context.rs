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

    /// Advance the userspace program counter after a handled trap.
    pub fn advance_pc(&mut self, bytes: usize) {
        self.sepc = self.sepc.wrapping_add(bytes);
    }

    /// Return the userspace program counter saved in this trap context.
    pub fn pc(&self) -> usize {
        self.sepc
    }

    /// Return the syscall number stored in `a7`.
    pub fn syscall_id(&self) -> usize {
        self.x[17]
    }

    /// Return syscall arguments stored in `a0..a5`.
    pub fn syscall_args(&self) -> [usize; 6] {
        [
            self.x[10], self.x[11], self.x[12], self.x[13], self.x[14], self.x[15],
        ]
    }

    /// Store a syscall return value in `a0`.
    pub fn set_syscall_ret(&mut self, value: isize) {
        self.x[10] = value as usize;
    }

    /// Prepare this context to enter a userspace signal handler.
    pub fn set_signal_handler(&mut self, handler: usize, restorer: usize, signal: usize) {
        let old_pc = self.sepc;
        self.x[1] = if restorer != 0 { restorer } else { old_pc };
        self.x[10] = signal;
        self.sepc = handler;
    }

    /// Return the syscall result register value as an `isize`.
    pub fn return_value(&self) -> isize {
        self.x[10] as isize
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

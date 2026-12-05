//! LoongArch64 user trap context layout.

use core::mem::offset_of;

/// Number of LoongArch64 general-purpose registers saved in a trap frame.
pub const GENERAL_REG_COUNT: usize = 32;

/// Register index used by the LoongArch64 syscall ABI for the syscall number.
pub const SYSCALL_ID_REG: usize = 11;

/// Register indexes used by the LoongArch64 syscall ABI for up to six args.
pub const SYSCALL_ARG_REGS: [usize; 6] = [4, 5, 6, 7, 8, 9];

/// Register index used by the LoongArch64 syscall ABI for return values.
pub const SYSCALL_RET_REG: usize = 4;

/// Register index of the LoongArch64 user stack pointer.
pub const USER_SP_REG: usize = 3;

/// Register index of the LoongArch64 thread pointer.
pub const THREAD_POINTER_REG: usize = 2;

/// Offset from the LoongArch64 thread pointer to the static TLS block base.
pub const TLS_TP_OFFSET: usize = 0;

/// Size reserved by the LoongArch64 trap assembly for one trap frame.
pub const TRAP_FRAME_SIZE: usize = 320;

const PRMD_PPLV_USER: usize = 3;
const PRMD_PIE: usize = 1 << 2;
const PRMD_USER_INIT: usize = PRMD_PPLV_USER | PRMD_PIE;

/// LoongArch64 user trap context.
///
/// The layout is intentionally separate from the RISC-V `TrapContext`. Future
/// LoongArch64 trap assembly saves general registers in `r[0..32]`, then the
/// exception return address, exception status, bad virtual address, and kernel
/// re-entry metadata.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TrapContext {
    /// General-purpose registers `$r0..$r31`.
    pub r: [usize; GENERAL_REG_COUNT],
    /// Exception return address, `CSR.ERA`.
    pub era: usize,
    /// Previous mode state, `CSR.PRMD`.
    pub prmd: usize,
    /// Exception status, `CSR.ESTAT`.
    pub estat: usize,
    /// Bad virtual address, `CSR.BADV`.
    pub badv: usize,
    /// Kernel address-space token used while handling the trap.
    pub kernel_token: usize,
    /// Kernel stack pointer for the current task.
    pub kernel_sp: usize,
    /// Kernel trap handler entry address.
    pub trap_handler: usize,
}

impl TrapContext {
    /// Build an initial LoongArch64 user trap context.
    pub const fn app_init_context(
        entry: usize,
        sp: usize,
        kernel_token: usize,
        kernel_sp: usize,
        trap_handler: usize,
    ) -> Self {
        let mut context = Self {
            r: [0; GENERAL_REG_COUNT],
            era: entry,
            prmd: PRMD_USER_INIT,
            estat: 0,
            badv: 0,
            kernel_token,
            kernel_sp,
            trap_handler,
        };
        context.r[USER_SP_REG] = sp;
        context
    }

    /// Store the userspace stack pointer.
    pub fn set_sp(&mut self, sp: usize) {
        self.r[USER_SP_REG] = sp;
    }

    /// Store the userspace thread pointer.
    pub fn set_thread_pointer(&mut self, tp: usize) {
        self.r[THREAD_POINTER_REG] = tp;
    }

    /// Store the userspace return value.
    pub fn set_return_value(&mut self, value: usize) {
        self.r[SYSCALL_RET_REG] = value;
    }

    /// Store the kernel stack pointer used after trapping into the kernel.
    pub fn set_kernel_sp(&mut self, sp: usize) {
        self.kernel_sp = sp;
    }

    /// Advance the userspace program counter after a handled trap.
    pub fn advance_pc(&mut self, bytes: usize) {
        self.era = self.era.wrapping_add(bytes);
    }

    /// Return the userspace program counter saved in this trap context.
    pub fn pc(&self) -> usize {
        self.era
    }

    /// Return the syscall number stored in `$a7`.
    pub fn syscall_id(&self) -> usize {
        self.r[SYSCALL_ID_REG]
    }

    /// Return syscall arguments stored in `$a0..$a5`.
    pub fn syscall_args(&self) -> [usize; 6] {
        [
            self.r[SYSCALL_ARG_REGS[0]],
            self.r[SYSCALL_ARG_REGS[1]],
            self.r[SYSCALL_ARG_REGS[2]],
            self.r[SYSCALL_ARG_REGS[3]],
            self.r[SYSCALL_ARG_REGS[4]],
            self.r[SYSCALL_ARG_REGS[5]],
        ]
    }

    /// Store a syscall return value in `$a0`.
    pub fn set_syscall_ret(&mut self, value: isize) {
        self.r[SYSCALL_RET_REG] = value as usize;
    }

    /// Prepare this context to enter a userspace signal handler.
    pub fn set_signal_handler(&mut self, handler: usize, restorer: usize, signal: usize) {
        self.r[1] = if restorer != 0 {
            restorer
        } else {
            super::paging::SIGRETURN_TRAMPOLINE
        };
        self.r[SYSCALL_RET_REG] = signal;
        self.era = handler;
    }

    /// Return the syscall result register value as an `isize`.
    pub fn return_value(&self) -> isize {
        self.r[SYSCALL_RET_REG] as isize
    }
}

/// Report the LoongArch64 trap context layout through the early console.
pub fn report_status() {
    let mut sample = TrapContext::app_init_context(0x1000, 0x2000, 0x3000, 0x4000, 0x5000);
    sample.set_sp(0x2008);
    sample.set_thread_pointer(0x6000);
    sample.advance_pc(4);
    sample.r[SYSCALL_ID_REG] = 0x5d;
    sample.r[SYSCALL_ARG_REGS[0]] = 0x11;
    let sample_arg0 = sample.syscall_args()[0];
    sample.set_return_value(0x22);
    sample.set_syscall_ret(-1);
    sample.set_kernel_sp(0x7000);
    let mut signal_sample = sample;
    signal_sample.set_signal_handler(0x8000, 0x9000, 15);
    super::platform::console_write_fmt(format_args!(
        "[kernel-la] trap-context size={} frame_size={} regs={} era_off={} prmd_off={} estat_off={} badv_off={} kernel_token_off={} kernel_sp_off={} handler_off={} syscall_id_reg={} arg_regs={:?} ret_reg={} sp_reg={} tp_reg={} tls_tp_offset={} sample_sp={:#x} sample_pc={:#x} sample_tp={:#x} sample_kernel_sp={:#x} sample_syscall_id={:#x} sample_arg0={:#x} sample_ret={:#x} signal_pc={:#x} signal_ret={}\n",
        core::mem::size_of::<TrapContext>(),
        TRAP_FRAME_SIZE,
        GENERAL_REG_COUNT,
        offset_of!(TrapContext, era),
        offset_of!(TrapContext, prmd),
        offset_of!(TrapContext, estat),
        offset_of!(TrapContext, badv),
        offset_of!(TrapContext, kernel_token),
        offset_of!(TrapContext, kernel_sp),
        offset_of!(TrapContext, trap_handler),
        SYSCALL_ID_REG,
        SYSCALL_ARG_REGS,
        SYSCALL_RET_REG,
        USER_SP_REG,
        THREAD_POINTER_REG,
        TLS_TP_OFFSET,
        sample.r[USER_SP_REG],
        sample.pc(),
        sample.r[THREAD_POINTER_REG],
        sample.kernel_sp,
        sample.syscall_id(),
        sample_arg0,
        sample.r[SYSCALL_RET_REG],
        signal_sample.pc(),
        signal_sample.return_value(),
    ));
}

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

/// Size reserved by the LoongArch64 trap assembly for one trap frame.
pub const TRAP_FRAME_SIZE: usize = 320;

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
            prmd: 0,
            estat: 0,
            badv: 0,
            kernel_token,
            kernel_sp,
            trap_handler,
        };
        context.r[USER_SP_REG] = sp;
        context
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
}

/// Report the LoongArch64 trap context layout through the early console.
pub fn report_status() {
    let mut sample = TrapContext::app_init_context(0x1000, 0x2000, 0x3000, 0x4000, 0x5000);
    sample.r[SYSCALL_ID_REG] = 0x5d;
    sample.r[SYSCALL_ARG_REGS[0]] = 0x11;
    let sample_arg0 = sample.syscall_args()[0];
    sample.set_syscall_ret(-1);
    super::platform::console_write_fmt(format_args!(
        "[kernel-la] trap-context size={} frame_size={} regs={} era_off={} prmd_off={} estat_off={} badv_off={} kernel_token_off={} kernel_sp_off={} handler_off={} syscall_id_reg={} arg_regs={:?} ret_reg={} sp_reg={} sample_sp={:#x} sample_syscall_id={:#x} sample_arg0={:#x} sample_ret={:#x}\n",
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
        sample.r[USER_SP_REG],
        sample.syscall_id(),
        sample_arg0,
        sample.r[SYSCALL_RET_REG],
    ));
}

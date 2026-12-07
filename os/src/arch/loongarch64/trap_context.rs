//! LoongArch64 user trap context layout.

/// Number of LoongArch64 general-purpose registers saved in a trap frame.
pub const GENERAL_REG_COUNT: usize = 32;

/// Number of LoongArch64 LSX 128-bit vector / floating-point registers saved in a trap frame.
pub const FLOAT_REG_COUNT: usize = 32;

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

/// Size reserved by the LoongArch64 trap assembly for one trap frame (16-byte aligned).
pub const TRAP_FRAME_SIZE: usize = 848;

const PRMD_PPLV_USER: usize = 3;
const PRMD_PIE: usize = 1 << 2;
const PRMD_USER_INIT: usize = PRMD_PPLV_USER | PRMD_PIE;

/// LoongArch64 user trap context.
///
/// Offsets are coupled to `trap.S`:
/// - `0..256`: general-purpose registers `$r0..$r31`
/// - `256..288`: `era`, `prmd`, `estat`, `badv`
/// - `288..312`: `kernel_token`, `kernel_sp`, `trap_handler`
/// - `312..320`: `_pad_lsx` (aligns `v` to 16 bytes)
/// - `320..832`: LSX 128-bit vector registers `$vr0..$vr31` (low 64 bits alias `$f0..$f31`)
/// - `832..848`: `fcsr` (`$fcsr0`) and `fcc` (`$fcc0..$fcc7` in bits `0..7`)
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
    /// Alignment padding so `v` begins at 16-byte aligned offset `320`.
    pub _pad_lsx: usize,
    /// LSX 128-bit vector registers `$vr0..$vr31` (low 64 bits alias scalar `$f0..$f31`).
    pub v: [[u64; 2]; FLOAT_REG_COUNT],
    /// Floating-point control and status register `$fcsr0`.
    pub fcsr: usize,
    /// Floating-point condition flags `$fcc0..$fcc7` packed in bits `0..7`.
    pub fcc: usize,
}

const _: () = {
    assert!(core::mem::offset_of!(TrapContext, era) == 256);
    assert!(core::mem::offset_of!(TrapContext, prmd) == 264);
    assert!(core::mem::offset_of!(TrapContext, estat) == 272);
    assert!(core::mem::offset_of!(TrapContext, badv) == 280);
    assert!(core::mem::offset_of!(TrapContext, kernel_sp) == 296);
    assert!(core::mem::offset_of!(TrapContext, v) == 320);
    assert!(core::mem::offset_of!(TrapContext, fcsr) == 832);
    assert!(core::mem::offset_of!(TrapContext, fcc) == 840);
    assert!(core::mem::size_of::<TrapContext>() == TRAP_FRAME_SIZE);
    assert!(TRAP_FRAME_SIZE % 16 == 0);
};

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
            _pad_lsx: 0,
            v: [[0; 2]; FLOAT_REG_COUNT],
            fcsr: 0,
            fcc: 0,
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

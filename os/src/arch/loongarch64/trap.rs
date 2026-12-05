//! LoongArch64 minimal trap entry setup.

use core::arch::{asm, global_asm};

use super::platform;
pub use super::trap_context::TrapContext;
use super::trap_context::{SYSCALL_ARG_REGS, SYSCALL_ID_REG, TRAP_FRAME_SIZE};

global_asm!(include_str!("trap.S"));

const CSR_PRMD: usize = 0x1;
const CSR_EUEN: usize = 0x2;
const CSR_ECFG: usize = 0x4;
const EUEN_FPE: usize = 1 << 0;
const CSR_BADI: usize = 0x8;
const CSR_EENTRY: usize = 0xc;
const CSR_TLBIDX: usize = 0x10;
const CSR_TLBEHI: usize = 0x11;
const CSR_TLBELO0: usize = 0x12;
const CSR_TLBELO1: usize = 0x13;
const CSR_ASID: usize = 0x18;
const CSR_PGD: usize = 0x1b;
const CSR_TLBRENTRY: usize = 0x88;
const CSR_TLBRELO0: usize = 0x8c;
const CSR_TLBRELO1: usize = 0x8d;
const CSR_TLBREHI: usize = 0x8e;
const DMW_PABITS: usize = 48;
const DMW1_BASE: usize = 0x9000usize << DMW_PABITS;
const PA_MASK: usize = (1usize << DMW_PABITS) - 1;

const ESTAT_IS_MASK: usize = 0x1fff;
const ESTAT_IS_TI: usize = 1 << 11;
const ECFG_LIE_TI: usize = 1 << 11;
const ESTAT_ECODE_SHIFT: usize = 16;
const ESTAT_ECODE_MASK: usize = 0x3f;
const ESTAT_ESUBCODE_SHIFT: usize = 22;
const ESTAT_ESUBCODE_MASK: usize = 0x1ff;
const ECODE_SYS: usize = 0xb;
const ECODE_BRK: usize = 0xc;
const ECODE_INE: usize = 0xd;
const ECODE_ADEF: usize = 0x8;
const ECODE_PIL: usize = 0x1;
const ECODE_PIS: usize = 0x2;
const ECODE_PIF: usize = 0x3;
const ECODE_PME: usize = 0x4;
const ECODE_PNR: usize = 0x5;
const ECODE_PNX: usize = 0x6;
const PRMD_PPLV_MASK: usize = 0x3;
const SYSCALL_INSN_SIZE: usize = 4;
const BREAK_INSN_SIZE: usize = 4;
const SYSCALL_WRITE: usize = 64;
const SYSCALL_EXIT: usize = 93;
const STDOUT_FILENO: usize = 1;
const EFAULT: isize = -14;
const EINVAL: isize = -22;
const ENOSYS: isize = -38;

extern "C" {
    fn loongarch_trap_entry();
    fn loongarch_tlb_refill_entry();
    fn loongarch_break_probe();
    fn loongarch_syscall_probe() -> isize;
    fn loongarch_user_probe_enter() -> isize;
    fn loongarch_user_probe_resume();
    fn loongarch_restore_from_trap_context(context: *const TrapContext) -> !;
    fn loongarch_trap_return_probe_user_entry();
    fn loongarch_trap_return_probe_resume();
    static loongarch_user_probe_message: u8;
    static loongarch_user_probe_message_end: u8;
    static loongarch_trap_return_probe_message: u8;
    static loongarch_trap_return_probe_message_end: u8;
    static loongarch_trap_return_probe_stack_end: u8;
    static mut LOONGARCH_USER_PROBE_EXIT_CODE: usize;
}

/// LoongArch64 exception causes normalized for the generic trap layer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Exception {
    /// User syscall.
    UserEnvCall,
    /// Store access fault.
    StoreFault,
    /// Store page fault.
    StorePageFault,
    /// Instruction access fault.
    InstructionFault,
    /// Instruction page fault.
    InstructionPageFault,
    /// Load access fault.
    LoadFault,
    /// Load page fault.
    LoadPageFault,
    /// Illegal instruction.
    IllegalInstruction,
    /// Breakpoint.
    Breakpoint,
}

/// LoongArch64 interrupt causes normalized for the generic trap layer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Interrupt {
    /// Local timer interrupt.
    SupervisorTimer,
}

/// LoongArch64 trap cause normalized for the generic trap layer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Trap {
    /// Synchronous exception.
    Exception(Exception),
    /// Asynchronous interrupt.
    Interrupt(Interrupt),
    /// Unsupported raw cause.
    Unsupported(usize),
}

/// Snapshot of the current LoongArch64 trap cause.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scause {
    cause: Trap,
}

impl Scause {
    /// Return the normalized trap cause.
    pub fn cause(&self) -> Trap {
        self.cause
    }
}

static mut USER_PROBE_ACTIVE: bool = false;
static mut TRAP_RETURN_PROBE_ACTIVE: bool = false;
static mut TRAP_RETURN_PROBE_CONTEXT: TrapContext = TrapContext::app_init_context(0, 0, 0, 0, 0);
static mut TRAP_RETURN_PROBE_EXIT_CODE: usize = usize::MAX;

/// Install the LoongArch64 exception entry and enable the basic FPU.
pub fn init() {
    enable_fpu();
    set_kernel_trap_entry();
}

fn enable_fpu() {
    let euen = read_csr::<CSR_EUEN>() | EUEN_FPE;
    unsafe {
        // SAFETY: Setting `CSR.EUEN.FPE` enables the architectural scalar FPU
        // so userspace binaries built for `lp64d` can execute floating-point
        // instructions without trapping with `FPD` (`ecode = 0xf`).
        asm!("csrwr {val}, 0x2", val = inout(reg) euen => _, options(nomem, nostack));
    }
}

/// Set the trap entry used while executing in kernel mode.
pub fn set_kernel_trap_entry() {
    let entry = loongarch_trap_entry as *const () as usize;
    let refill_entry = loongarch_tlb_refill_entry as *const () as usize;
    let refill_alias = DMW1_BASE | (refill_entry & PA_MASK);
    unsafe {
        // SAFETY: This writes CSR.EENTRY to the address of the assembly trap
        // entry linked in the current kernel image. The early LoongArch64 path
        // runs without paging, so the linked address is the execution address.
        asm!("csrwr {entry}, 0xc", entry = inout(reg) entry => _);
        // SAFETY: TLB refill uses its own exception vector. Store the cached
        // direct-map alias of the refill entry so missing translated mappings
        // can be repaired without depending on the missing translation.
        asm!("csrwr {entry}, 0x88", entry = inout(reg) refill_alias => _);
    }
}

/// Set the trap entry used before returning to user mode.
pub fn set_user_trap_entry(_trampoline: usize) {
    set_kernel_trap_entry();
}

/// Enable local timer interrupts (`ECFG.LIE[11]`) for LoongArch64.
pub fn enable_timer_interrupt() {
    let ecfg = read_csr::<CSR_ECFG>() | ECFG_LIE_TI;
    unsafe {
        // SAFETY: Writing `CSR.ECFG` enables local timer interrupt delivery
        // once `CRMD.IE` is set (for example when `ertn` enters PLV3 with
        // `PRMD.PIE = 1`).
        asm!("csrwr {val}, 0x4", val = inout(reg) ecfg => _, options(nomem, nostack));
    }
}

/// Read the current normalized trap cause.
pub fn read_scause() -> Scause {
    let estat = read_csr::<0x5>();
    let ecode = estat_field(estat, ESTAT_ECODE_SHIFT, ESTAT_ECODE_MASK);
    let is_interrupt = ecode == 0 && (estat & ESTAT_IS_MASK) != 0;
    let cause = if is_interrupt {
        Trap::Interrupt(Interrupt::SupervisorTimer)
    } else {
        match ecode {
            ECODE_SYS => Trap::Exception(Exception::UserEnvCall),
            ECODE_BRK => Trap::Exception(Exception::Breakpoint),
            ECODE_INE => Trap::Exception(Exception::IllegalInstruction),
            ECODE_ADEF => Trap::Exception(Exception::InstructionFault),
            ECODE_PIL => Trap::Exception(Exception::LoadPageFault),
            ECODE_PIS | ECODE_PME => Trap::Exception(Exception::StorePageFault),
            ECODE_PIF => Trap::Exception(Exception::InstructionPageFault),
            ECODE_PNR => Trap::Exception(Exception::LoadFault),
            ECODE_PNX => Trap::Exception(Exception::StoreFault),
            _ => Trap::Unsupported(ecode),
        }
    };
    Scause { cause }
}

/// Read the bad virtual address for the current trap.
pub fn read_stval() -> usize {
    read_csr::<0x7>()
}

/// Read the current exception program counter.
pub fn read_epc() -> usize {
    read_csr::<0x6>()
}

/// Return the LoongArch64 restore entry address.
pub fn restore_va(_trampoline: usize) -> usize {
    loongarch_restore_from_trap_context as *const () as usize
}

/// Jump to the LoongArch64 trap restore path.
pub fn jump_to_restore(_restore_va: usize, trap_cx_user_va: usize, user_token: usize) -> ! {
    crate::arch::paging::activate_token_and_enable_paging(user_token);
    let context = trap_cx_user_va as *const TrapContext;
    unsafe {
        // SAFETY: The generic scheduler passes the current task's trap-context
        // user virtual address from the active user address space. The
        // LoongArch64 restore assembly reads the fixed `TrapContext` layout and
        // returns with `ertn`.
        loongarch_restore_from_trap_context(context);
    }
}

/// Trigger a test exception to verify the early trap path.
pub fn trigger_test_exception() -> ! {
    unsafe {
        // SAFETY: This is an intentional bring-up exception used only after
        // `init()` installs `loongarch_trap_entry`. The trap handler is fatal.
        asm!("break 0");
    }
    platform::halt();
}

#[no_mangle]
extern "C" fn loongarch_trap_handler(context: &mut TrapContext) {
    let estat = context.estat;
    let era = context.era;
    let badv = context.badv;
    let ecode = estat_field(estat, ESTAT_ECODE_SHIFT, ESTAT_ECODE_MASK);
    let from_user = previous_plv(context.prmd) == 3;
    let in_early_probe = user_probe_active() || trap_return_probe_active();

    if ecode == 0 && (estat & ESTAT_IS_TI) != 0 {
        if from_user && !in_early_probe {
            handle_scheduled_user_trap(context, ecode, badv, true);
        }
        crate::timer::set_next_trigger();
        return;
    }

    if from_user && !in_early_probe {
        handle_scheduled_user_trap(context, ecode, badv, false);
    }

    match ecode {
        ECODE_BRK => {
            context.era = era.wrapping_add(BREAK_INSN_SIZE);
            platform::console_write_fmt(format_args!(
                "[kernel-la] trap recover breakpoint era={era:#x} next={:#x}\n",
                context.era
            ));
        }
        ECODE_SYS => {
            let syscall_id = context.syscall_id();
            let args = context.syscall_args();
            if user_probe_active() && from_user {
                handle_user_probe_syscall(context, syscall_id, args);
            } else if trap_return_probe_active() && from_user {
                handle_trap_return_probe_syscall(context, syscall_id, args);
            } else {
                context.era = era.wrapping_add(SYSCALL_INSN_SIZE);
                context.set_syscall_ret(ENOSYS);
                platform::console_write_fmt(format_args!(
                    "[kernel-la] trap recover syscall id={syscall_id} args={args:?} ret={ENOSYS}\n"
                ));
            }
        }
        _ => fatal_trap(estat, era, badv),
    }
}

fn save_user_trap_context(context: &TrapContext) {
    let task_context = crate::task::current_trap_cx();
    task_context.r = context.r;
    task_context.era = context.era;
    task_context.prmd = context.prmd;
    task_context.estat = context.estat;
    task_context.badv = context.badv;
}

fn handle_scheduled_user_trap(
    context: &mut TrapContext,
    ecode: usize,
    badv: usize,
    is_timer_irq: bool,
) -> ! {
    save_user_trap_context(context);
    crate::arch::paging::activate_token(crate::mm::kernel_token());

    if is_timer_irq {
        crate::timer::set_next_trigger();
        crate::task::check_process_alarms(crate::timer::get_time_us());
        crate::timer::check_timer();
        crate::task::suspend_current_and_run_next();
    } else {
        match ecode {
            ECODE_SYS => {
                let (syscall_id, args) = {
                    let cx = crate::task::current_trap_cx();
                    cx.advance_pc(SYSCALL_INSN_SIZE);
                    (cx.syscall_id(), cx.syscall_args())
                };
                let result = crate::syscall::syscall(syscall_id, args);
                let cx = crate::task::current_trap_cx();
                if syscall_id != crate::syscall::SYSCALL_EXEC || result < 0 {
                    cx.set_syscall_ret(result);
                }
            }
            ECODE_PIL | ECODE_PIS | ECODE_PME | ECODE_PIF => {
                let store = matches!(ecode, ECODE_PIS | ECODE_PME);
                let instruction = ecode == ECODE_PIF;
                let handled = crate::task::current_process()
                    .inner_exclusive_access()
                    .memory_set
                    .handle_lazy_page_fault(badv.into(), store, instruction);
                if handled {
                    crate::trap::trap_return();
                }
                error!(
                    "[kernel] trap_handler: ecode={:#x} in application, bad addr = {:#x}, bad instruction = {:#x}, kernel killed it.",
                    ecode,
                    badv,
                    crate::task::current_trap_cx().pc(),
                );
                crate::task::current_add_signal(crate::task::SignalFlags::SIGSEGV);
            }
            ECODE_ADEF | ECODE_PNR | ECODE_PNX => {
                error!(
                    "[kernel] trap_handler: fault ecode={:#x} in application, bad addr = {:#x}, bad instruction = {:#x}, kernel killed it.",
                    ecode,
                    badv,
                    crate::task::current_trap_cx().pc(),
                );
                crate::task::current_add_signal(crate::task::SignalFlags::SIGSEGV);
            }
            ECODE_INE => {
                crate::task::current_add_signal(crate::task::SignalFlags::SIGILL);
            }
            ECODE_BRK => {
                crate::task::current_add_signal(crate::task::SignalFlags::SIGABRT);
            }
            _ => fatal_trap(context.estat, context.era, badv),
        }
    }

    if let Some((errno, msg)) = crate::task::check_signals_of_current() {
        trace!("[kernel] trap_handler: .. check signals {}", msg);
        crate::task::exit_current_and_run_next(errno);
    }
    crate::trap::trap_return();
}

/// Run recoverable kernel-mode trap probes for the LoongArch64 trap frame.
pub fn run_recoverable_probe() {
    assert_eq!(core::mem::size_of::<TrapContext>(), 312);
    assert_eq!(TRAP_FRAME_SIZE, 320);
    unsafe {
        // SAFETY: `loongarch_break_probe` intentionally executes `break 0`
        // after `init()` has installed `loongarch_trap_entry`. The handler
        // recognizes the breakpoint ecode, advances `CSR.ERA`, restores the
        // saved kernel register frame, and returns with `ertn`.
        loongarch_break_probe();
    }
    let syscall_ret = unsafe {
        // SAFETY: This probe executes `syscall 0` in kernel privilege only to
        // verify trap-frame save/restore and LoongArch syscall ABI extraction.
        // The handler does not dispatch it as a real syscall; it returns
        // `-ENOSYS` and advances `CSR.ERA`.
        loongarch_syscall_probe()
    };
    platform::console_write_fmt(format_args!(
        "[kernel-la] trap recover probe syscall_ret={syscall_ret}\n"
    ));
    assert_eq!(syscall_ret, ENOSYS);
}

/// Run an early PLV3 `ertn` and syscall probe.
pub fn run_user_probe() {
    unsafe {
        // SAFETY: The early LoongArch64 binary is single-core at this point.
        // This flag is only used to route traps from the immediately following
        // static probe code; no scheduler or interrupt path can race with it.
        USER_PROBE_ACTIVE = true;
        LOONGARCH_USER_PROBE_EXIT_CODE = usize::MAX;
    }
    let exit_code = unsafe {
        // SAFETY: `loongarch_user_probe_enter` saves the current kernel
        // `sp/ra`, switches to a private static probe stack, sets `PRMD.PPLV`
        // to PLV3, and returns through `ertn` to static code in this kernel
        // image. The probe performs only controlled `write` and `exit`
        // syscalls, and `exit` rewrites the trap return to the PLV0 resume
        // stub before restoring the saved kernel state.
        loongarch_user_probe_enter()
    };
    platform::console_write_fmt(format_args!(
        "[kernel-la] user probe returned exit_code={exit_code}\n"
    ));
    assert_eq!(exit_code, 7);
}

/// Return from a scheduled kernel task to LoongArch64 user mode.
///
/// The controlled early probe can restore a static `TrapContext` and execute
/// `ertn` into PLV3. The full `task::run_tasks` path is still not wired to real
/// process address spaces, so non-probe callers report unsupported and halt.
pub fn trap_return() -> ! {
    if trap_return_probe_active() {
        let context = core::ptr::addr_of!(TRAP_RETURN_PROBE_CONTEXT);
        unsafe {
            // SAFETY: The probe context points at static kernel-owned storage
            // initialized immediately before switching here. The restore
            // assembly only reads the fixed `TrapContext` layout and returns to
            // static PLV3 probe code in this kernel image.
            loongarch_restore_from_trap_context(context);
        }
    }
    platform::console_write_str("[kernel-la] trap_return unsupported; halt\n");
    platform::halt();
}

/// Return the LoongArch64 kernel trap handler entry address.
pub fn trap_handler_addr() -> usize {
    loongarch_trap_handler as *const () as usize
}

fn handle_user_probe_syscall(context: &mut TrapContext, syscall_id: usize, args: [usize; 6]) {
    match syscall_id {
        SYSCALL_WRITE => {
            let ret = write_user_probe_message(args[0], args[1], args[2]);
            context.era = context.era.wrapping_add(SYSCALL_INSN_SIZE);
            context.set_syscall_ret(ret);
            platform::console_write_fmt(format_args!(
                "[kernel-la] user probe syscall write fd={} buf={:#x} len={} ret={ret}\n",
                args[0], args[1], args[2]
            ));
        }
        SYSCALL_EXIT => {
            let code = args[0];
            unsafe {
                // SAFETY: The probe runs in the single-core early boot path.
                // The assembly resume stub reads this slot immediately after
                // trap return to report the probe exit code to Rust.
                LOONGARCH_USER_PROBE_EXIT_CODE = code;
                USER_PROBE_ACTIVE = false;
            }
            context.era = loongarch_user_probe_resume as *const () as usize;
            context.prmd &= !PRMD_PPLV_MASK;
            platform::console_write_fmt(format_args!(
                "[kernel-la] user probe syscall exit code={code}\n"
            ));
        }
        _ => {
            context.era = context.era.wrapping_add(SYSCALL_INSN_SIZE);
            context.set_syscall_ret(ENOSYS);
            platform::console_write_fmt(format_args!(
                "[kernel-la] user probe syscall id={syscall_id} args={args:?} ret={ENOSYS}\n"
            ));
        }
    }
}

fn write_user_probe_message(fd: usize, ptr: usize, len: usize) -> isize {
    if fd != STDOUT_FILENO {
        return EINVAL;
    }
    let message_start = core::ptr::addr_of!(loongarch_user_probe_message) as usize;
    let message_end = core::ptr::addr_of!(loongarch_user_probe_message_end) as usize;
    let Some(message_len) = message_end.checked_sub(message_start) else {
        return EFAULT;
    };
    if ptr != message_start || len != message_len {
        return EFAULT;
    }
    let bytes = unsafe {
        // SAFETY: `ptr` and `len` were checked against the exact static probe
        // message bounds. This is not a general user-pointer copy path.
        core::slice::from_raw_parts(ptr as *const u8, len)
    };
    for byte in bytes {
        platform::console_putchar(*byte as usize);
    }
    len as isize
}

/// Run a controlled `TaskContext::goto_trap_return()` user restore probe.
pub fn begin_trap_return_probe(kstack_top: usize) {
    let message_start = core::ptr::addr_of!(loongarch_trap_return_probe_message) as usize;
    let message_end = core::ptr::addr_of!(loongarch_trap_return_probe_message_end) as usize;
    let message_len = message_end - message_start;
    unsafe {
        // SAFETY: This probe runs in the single-core early boot path before
        // general scheduling or interrupts. The static context is private to
        // the final trap-return probe and is consumed immediately by
        // `trap_return`.
        TRAP_RETURN_PROBE_CONTEXT = TrapContext::app_init_context(
            loongarch_trap_return_probe_user_entry as *const () as usize,
            core::ptr::addr_of!(loongarch_trap_return_probe_stack_end) as usize,
            0,
            kstack_top,
            loongarch_trap_handler as *const () as usize,
        );
        TRAP_RETURN_PROBE_CONTEXT.r[SYSCALL_ARG_REGS[0]] = STDOUT_FILENO;
        TRAP_RETURN_PROBE_CONTEXT.r[SYSCALL_ARG_REGS[1]] = message_start;
        TRAP_RETURN_PROBE_CONTEXT.r[SYSCALL_ARG_REGS[2]] = message_len;
        TRAP_RETURN_PROBE_CONTEXT.r[SYSCALL_ID_REG] = SYSCALL_WRITE;
        TRAP_RETURN_PROBE_EXIT_CODE = usize::MAX;
        TRAP_RETURN_PROBE_ACTIVE = true;
    }
}

/// Finish the controlled trap-return probe after it resumes in kernel mode.
#[no_mangle]
pub extern "C" fn loongarch_finish_trap_return_probe() -> ! {
    let exit_code = unsafe {
        // SAFETY: The probe has resumed to PLV0 after the exit syscall wrote
        // this static slot and cleared `TRAP_RETURN_PROBE_ACTIVE`.
        TRAP_RETURN_PROBE_EXIT_CODE
    };
    platform::console_write_fmt(format_args!(
        "[kernel-la] trap-return context probe returned exit_code={exit_code}\n"
    ));
    assert_eq!(exit_code, 9);
    platform::halt();
}

fn handle_trap_return_probe_syscall(
    context: &mut TrapContext,
    syscall_id: usize,
    args: [usize; 6],
) {
    match syscall_id {
        SYSCALL_WRITE => {
            let ret = write_trap_return_probe_message(args[0], args[1], args[2]);
            context.advance_pc(SYSCALL_INSN_SIZE);
            context.set_syscall_ret(ret);
            platform::console_write_fmt(format_args!(
                "[kernel-la] trap-return probe syscall write fd={} buf={:#x} len={} ret={ret}\n",
                args[0], args[1], args[2]
            ));
        }
        SYSCALL_EXIT => {
            let code = args[0];
            unsafe {
                // SAFETY: This static slot is only used by the single-core
                // controlled trap-return probe.
                TRAP_RETURN_PROBE_EXIT_CODE = code;
                TRAP_RETURN_PROBE_ACTIVE = false;
            }
            context.era = loongarch_trap_return_probe_resume as *const () as usize;
            context.prmd &= !PRMD_PPLV_MASK;
            platform::console_write_fmt(format_args!(
                "[kernel-la] trap-return probe syscall exit code={code}\n"
            ));
        }
        _ => {
            context.advance_pc(SYSCALL_INSN_SIZE);
            context.set_syscall_ret(ENOSYS);
            platform::console_write_fmt(format_args!(
                "[kernel-la] trap-return probe syscall id={syscall_id} args={args:?} ret={ENOSYS}\n"
            ));
        }
    }
}

fn write_trap_return_probe_message(fd: usize, ptr: usize, len: usize) -> isize {
    if fd != STDOUT_FILENO {
        return EINVAL;
    }
    let message_start = core::ptr::addr_of!(loongarch_trap_return_probe_message) as usize;
    let message_end = core::ptr::addr_of!(loongarch_trap_return_probe_message_end) as usize;
    let Some(message_len) = message_end.checked_sub(message_start) else {
        return EFAULT;
    };
    if ptr != message_start || len != message_len {
        return EFAULT;
    }
    let bytes = unsafe {
        // SAFETY: `ptr` and `len` were checked against the exact static probe
        // message bounds. This is not a general user-pointer copy path.
        core::slice::from_raw_parts(ptr as *const u8, len)
    };
    for byte in bytes {
        platform::console_putchar(*byte as usize);
    }
    len as isize
}

fn previous_plv(prmd: usize) -> usize {
    prmd & PRMD_PPLV_MASK
}

fn user_probe_active() -> bool {
    unsafe {
        // SAFETY: The flag is mutated only in the single-core early probe
        // path before interrupts and scheduling are enabled.
        USER_PROBE_ACTIVE
    }
}

fn trap_return_probe_active() -> bool {
    unsafe {
        // SAFETY: The flag is mutated only in the single-core early probe
        // path before interrupts and scheduling are enabled.
        TRAP_RETURN_PROBE_ACTIVE
    }
}

fn fatal_trap(estat: usize, era: usize, badv: usize) -> ! {
    let snapshot = TrapSnapshot::read();
    let ecode = estat_field(estat, ESTAT_ECODE_SHIFT, ESTAT_ECODE_MASK);
    let esubcode = estat_field(estat, ESTAT_ESUBCODE_SHIFT, ESTAT_ESUBCODE_MASK);
    platform::console_write_fmt(format_args!(
        "[kernel-la] trap estat={estat:#x} ecode={ecode:#x} esubcode={esubcode:#x} era={era:#x} badv={badv:#x}\n"
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] trap csr eentry={:#x} tlbrentry={:#x} prmd={:#x} badi={:#x} pgd={:#x} asid={:#x}\n",
        snapshot.eentry,
        snapshot.tlbrentry,
        snapshot.prmd,
        snapshot.badi,
        snapshot.pgd,
        snapshot.asid
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] trap tlb tlbidx={:#x} tlbehi={:#x} tlbelo0={:#x} tlbelo1={:#x}\n",
        snapshot.tlbidx, snapshot.tlbehi, snapshot.tlbelo0, snapshot.tlbelo1
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] trap tlbr ehi={:#x} elo0={:#x} elo1={:#x}\n",
        snapshot.tlbrehi, snapshot.tlbrelo0, snapshot.tlbrelo1
    ));
    platform::halt();
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TrapSnapshot {
    eentry: usize,
    tlbrentry: usize,
    prmd: usize,
    badi: usize,
    pgd: usize,
    asid: usize,
    tlbidx: usize,
    tlbehi: usize,
    tlbelo0: usize,
    tlbelo1: usize,
    tlbrehi: usize,
    tlbrelo0: usize,
    tlbrelo1: usize,
}

impl TrapSnapshot {
    fn read() -> Self {
        Self {
            eentry: read_csr::<CSR_EENTRY>(),
            tlbrentry: read_csr::<CSR_TLBRENTRY>(),
            prmd: read_csr::<CSR_PRMD>(),
            badi: read_csr::<CSR_BADI>(),
            pgd: read_csr::<CSR_PGD>(),
            asid: read_csr::<CSR_ASID>(),
            tlbidx: read_csr::<CSR_TLBIDX>(),
            tlbehi: read_csr::<CSR_TLBEHI>(),
            tlbelo0: read_csr::<CSR_TLBELO0>(),
            tlbelo1: read_csr::<CSR_TLBELO1>(),
            tlbrehi: read_csr::<CSR_TLBREHI>(),
            tlbrelo0: read_csr::<CSR_TLBRELO0>(),
            tlbrelo1: read_csr::<CSR_TLBRELO1>(),
        }
    }
}

fn estat_field(estat: usize, shift: usize, mask: usize) -> usize {
    (estat >> shift) & mask
}

fn read_csr<const CSR: usize>() -> usize {
    let value: usize;
    unsafe {
        // SAFETY: The selected LoongArch64 CSR is readable at kernel
        // privilege in the fatal early trap path. `csrrd` does not access
        // Rust-managed memory and only snapshots processor state.
        core::arch::asm!("csrrd {value}, {csr}", value = out(reg) value, csr = const CSR, options(nomem, nostack));
    }
    value
}

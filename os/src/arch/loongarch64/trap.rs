//! LoongArch64 trap entry, interrupt dispatch, and user trap handling.

use core::arch::{asm, global_asm};

use super::platform;
pub use super::trap_context::TrapContext;

global_asm!(include_str!("trap.S"));

const CSR_PRMD: usize = 0x1;
const CSR_EUEN: usize = 0x2;
const CSR_ECFG: usize = 0x4;
const EUEN_FPE: usize = 1 << 0;
const EUEN_SXE: usize = 1 << 1;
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

const ESTAT_IS_MASK: usize = 0x1fff;
const ESTAT_IS_TI: usize = 1 << 11;
const ECFG_LIE_TI: usize = 1 << 11;
const ESTAT_ECODE_SHIFT: usize = 16;
const ESTAT_ECODE_MASK: usize = 0x3f;
const ESTAT_ESUBCODE_SHIFT: usize = 22;
const ESTAT_ESUBCODE_MASK: usize = 0x1ff;
const ECODE_PIL: usize = 0x1;
const ECODE_PIS: usize = 0x2;
const ECODE_PIF: usize = 0x3;
const ECODE_PME: usize = 0x4;
const ECODE_PNR: usize = 0x5;
const ECODE_PNX: usize = 0x6;
const ECODE_ADEF: usize = 0x8;
const ECODE_SYS: usize = 0xb;
const ECODE_BRK: usize = 0xc;
const ECODE_INE: usize = 0xd;
const PRMD_PPLV_MASK: usize = 0x3;
const SYSCALL_INSN_SIZE: usize = 4;

extern "C" {
    fn loongarch_trap_entry();
    fn loongarch_tlb_refill_entry();
    fn loongarch_restore_from_trap_context(context: *const TrapContext) -> !;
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

/// Install the LoongArch64 exception entry and enable the scalar FPU.
pub fn init() {
    enable_fpu();
    set_kernel_trap_entry();
}

fn enable_fpu() {
    let euen = read_csr::<CSR_EUEN>() | EUEN_FPE | EUEN_SXE;
    unsafe {
        // SAFETY: Setting `CSR.EUEN.{FPE,SXE}` enables scalar FPU and 128-bit
        // LSX SIMD so standard LoongArch64 Linux userspace binaries (e.g.
        // Alpine musl `memcpy`/`memset`) execute without trapping with `FPD`
        // (`0xf`) or `SXD` (`0x10`).
        asm!("csrwr {val}, 0x2", val = inout(reg) euen => _, options(nomem, nostack));
    }
}

/// Set the trap entry and TLB refill vector used while executing in kernel mode.
///
/// `CSR.EENTRY` points directly at `loongarch_trap_entry` inside hardware
/// `DMW1` (`0x9000_0000_9000_xxxx`), so trap entry never uses page tables or
/// TLB. `CSR.TLBRENTRY` uses the physical address of `loongarch_tlb_refill_entry`
/// because TLB refill exceptions execute in `DA = 1` direct physical mode.
pub fn set_kernel_trap_entry() {
    let entry = loongarch_trap_entry as *const () as usize;
    let refill_entry = super::paging::kernel_to_phys_addr(
        loongarch_tlb_refill_entry as *const () as usize,
    );
    unsafe {
        // SAFETY: `loongarch_trap_entry` is in `DMW1` kernel `.text`, and
        // `refill_entry` is the 64-byte-aligned physical entry of
        // `loongarch_tlb_refill_entry`.
        asm!("csrwr {entry}, 0xc", entry = inout(reg) entry => _);
        asm!("csrwr {entry}, 0x88", entry = inout(reg) refill_entry => _);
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
pub fn jump_to_restore(_restore_va: usize, trap_cx_ptr: usize, user_token: usize) -> ! {
    crate::arch::paging::activate_user_token_if_needed(user_token);
    let context = trap_cx_ptr as *const TrapContext;
    unsafe {
        // SAFETY: `trap_cx_ptr` is the `DMW1` direct-mapped kernel address of
        // the current task's `TrapContext`, so restoring never faults or misses
        // in the TLB before `ertn` returns to PLV3.
        loongarch_restore_from_trap_context(context);
    }
}

#[no_mangle]
extern "C" fn loongarch_trap_handler(context: &mut TrapContext) {
    let estat = context.estat;
    let era = context.era;
    let badv = context.badv;
    let ecode = estat_field(estat, ESTAT_ECODE_SHIFT, ESTAT_ECODE_MASK);
    let from_user = previous_plv(context.prmd) == 3;

    if ecode == 0 && (estat & ESTAT_IS_TI) != 0 {
        if from_user {
            handle_scheduled_user_trap(context, ecode, badv, true);
        }
        crate::timer::set_next_trigger();
        return;
    }

    if from_user {
        handle_scheduled_user_trap(context, ecode, badv, false);
    }

    fatal_trap(estat, era, badv);
}

fn save_user_trap_context(context: &TrapContext) {
    let task_context = crate::task::current_trap_cx();
    task_context.r = context.r;
    task_context.era = context.era;
    task_context.prmd = context.prmd;
    task_context.estat = context.estat;
    task_context.badv = context.badv;
    task_context.v = context.v;
    task_context.fcsr = context.fcsr;
    task_context.fcc = context.fcc;
}

fn handle_scheduled_user_trap(
    context: &mut TrapContext,
    ecode: usize,
    badv: usize,
    is_timer_irq: bool,
) -> ! {
    // Kernel code, data, heap, and stacks run directly in hardware `DMW1`, and
    // MMIO runs in `DMW0`, so `CSR.PGDL` stays intact across traps without any
    // page-table switch or TLB flush.
    save_user_trap_context(context);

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
                    .handle_user_page_fault(badv.into(), store, instruction);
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

fn previous_plv(prmd: usize) -> usize {
    prmd & PRMD_PPLV_MASK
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
        // SAFETY: The selected LoongArch64 CSR is readable at kernel privilege.
        // `csrrd` does not access Rust-managed memory.
        core::arch::asm!("csrrd {value}, {csr}", value = out(reg) value, csr = const CSR, options(nomem, nostack));
    }
    value
}

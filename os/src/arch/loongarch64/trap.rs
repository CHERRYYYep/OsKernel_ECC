//! LoongArch64 minimal trap entry setup.

use core::arch::{asm, global_asm};

use super::platform;
use super::trap_context::{TrapContext, TRAP_FRAME_SIZE};

global_asm!(include_str!("trap.S"));

const CSR_PRMD: usize = 0x1;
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

const ESTAT_ECODE_SHIFT: usize = 16;
const ESTAT_ECODE_MASK: usize = 0x3f;
const ESTAT_ESUBCODE_SHIFT: usize = 22;
const ESTAT_ESUBCODE_MASK: usize = 0x1ff;
const ECODE_SYS: usize = 0xb;
const ECODE_BRK: usize = 0xc;
const SYSCALL_INSN_SIZE: usize = 4;
const BREAK_INSN_SIZE: usize = 4;
const ENOSYS: isize = -38;

extern "C" {
    fn loongarch_trap_entry();
    fn loongarch_tlb_refill_entry();
    fn loongarch_break_probe();
    fn loongarch_syscall_probe() -> isize;
}

/// Install the LoongArch64 exception entry.
pub fn init() {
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
            context.era = era.wrapping_add(SYSCALL_INSN_SIZE);
            context.set_syscall_ret(ENOSYS);
            platform::console_write_fmt(format_args!(
                "[kernel-la] trap recover syscall id={syscall_id} args={args:?} ret={ENOSYS}\n"
            ));
        }
        _ => fatal_trap(estat, era, badv),
    }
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

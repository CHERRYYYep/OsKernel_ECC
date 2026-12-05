//! RISC-V 64 trap entry and CSR helpers.

use core::arch::{asm, global_asm};

use riscv::register::{
    mtvec::TrapMode,
    scause::{self, Scause},
    sepc, sie, stval, stvec,
};

pub use riscv::register::scause::{Exception, Interrupt, Trap};

global_asm!(include_str!("trap.S"));

/// Initialize RISC-V 64 trap handling.
pub fn init() {
    set_kernel_trap_entry();
}

/// Set the trap entry used while executing in supervisor mode.
pub fn set_kernel_trap_entry() {
    extern "C" {
        fn __trap_from_kernel();
    }
    unsafe {
        stvec::write(__trap_from_kernel as *const () as usize, TrapMode::Direct);
    }
}

/// Set the trap entry used before returning to user mode.
pub fn set_user_trap_entry(trampoline: usize) {
    unsafe {
        stvec::write(trampoline, TrapMode::Direct);
    }
}

/// Enable supervisor timer interrupts.
pub fn enable_timer_interrupt() {
    unsafe {
        sie::set_stimer();
    }
}

/// Read the current supervisor trap cause.
pub fn read_scause() -> Scause {
    scause::read()
}

/// Read the current supervisor trap value.
pub fn read_stval() -> usize {
    stval::read()
}

/// Read the current supervisor exception program counter.
pub fn read_sepc() -> usize {
    sepc::read()
}

/// Read the current exception program counter.
pub fn read_epc() -> usize {
    read_sepc()
}

/// Return the user-space virtual address of `__restore` in the trampoline page.
pub fn restore_va(trampoline: usize) -> usize {
    extern "C" {
        fn __alltraps();
        fn __restore();
    }
    __restore as *const () as usize - __alltraps as *const () as usize + trampoline
}

/// Jump to the RISC-V trap restore path.
pub fn jump_to_restore(restore_va: usize, trap_cx_user_va: usize, user_satp: usize) -> ! {
    // SAFETY: `restore_va` is the trampoline mapping of `__restore`, `a0`
    // carries the user virtual address of the current `TrapContext`, and `a1`
    // carries the user address-space token expected by `trap.S`. The assembly
    // path switches `satp`, restores registers according to the fixed
    // `TrapContext` layout, and returns with `sret`.
    unsafe {
        asm!(
            "fence.i",
            "jr {restore_va}",
            restore_va = in(reg) restore_va,
            in("a0") trap_cx_user_va,
            in("a1") user_satp,
            options(noreturn)
        );
    }
}

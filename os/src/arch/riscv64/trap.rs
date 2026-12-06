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
///
/// With a higher-half kernel sharing `L2[256..512]` in every user page table,
/// `stvec` points directly to `__alltraps` in kernel `.text`.
pub fn set_user_trap_entry(_trampoline: usize) {
    extern "C" {
        fn __alltraps();
    }
    unsafe {
        stvec::write(__alltraps as *const () as usize, TrapMode::Direct);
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

/// Return the higher-half kernel virtual address of `__restore`.
pub fn restore_va(_trampoline: usize) -> usize {
    extern "C" {
        fn __restore();
    }
    __restore as *const () as usize
}

/// Jump to the RISC-V trap restore path.
pub fn jump_to_restore(restore_va: usize, trap_cx_ptr: usize, user_satp: usize) -> ! {
    // SAFETY: `restore_va` is `__restore` in shared higher-half kernel `.text`,
    // `a0` carries the higher-half kernel VA of the current `TrapContext`, and
    // `a1` carries the user address-space token sharing `L2[256..512]`.
    unsafe {
        asm!(
            "fence.i",
            "jr {restore_va}",
            restore_va = in(reg) restore_va,
            in("a0") trap_cx_ptr,
            in("a1") user_satp,
            options(noreturn)
        );
    }
}

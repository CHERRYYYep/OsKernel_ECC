//! Trap handling functionality
//!
//! For rCore, we have a single trap entry point, namely `__alltraps`. At
//! initialization in [`init()`], we set the `stvec` CSR to point to it.
//!
//! All traps go through `__alltraps`, which is defined in `trap.S`. The
//! assembly language code does just enough work restore the kernel space
//! context, ensuring that Rust code safely runs, and transfers control to
//! [`trap_handler()`].
//!
//! It then calls different functionality based on what exactly the exception
//! was. For example, timer interrupts trigger task preemption, and syscalls go
//! to [`syscall()`].

mod context;

use crate::config::TRAMPOLINE;
use crate::arch::riscv64::trap as arch_trap;
use crate::syscall::{syscall, SYSCALL_EXEC};
use crate::task::{
    check_process_alarms, check_signals_of_current, current_add_signal, current_process,
    current_trap_cx, current_trap_cx_user_va, current_user_token, exit_current_and_run_next,
    suspend_current_and_run_next, SignalFlags,
};
use crate::timer::{check_timer, get_time_us, set_next_trigger};
use riscv::register::scause::{Exception, Interrupt, Trap};

/// Initialize trap handling
pub fn init() {
    set_kernel_trap_entry();
}
/// set trap entry for traps happen in kernel(supervisor) mode
fn set_kernel_trap_entry() {
    arch_trap::set_kernel_trap_entry();
}
/// set trap entry for traps happen in user mode
fn set_user_trap_entry() {
    arch_trap::set_user_trap_entry(TRAMPOLINE);
}

/// enable timer interrupt in supervisor mode
pub fn enable_timer_interrupt() {
    arch_trap::enable_timer_interrupt();
}

/// trap handler
#[no_mangle]
pub fn trap_handler() -> ! {
    set_kernel_trap_entry();
    let scause = arch_trap::read_scause();
    let stval = arch_trap::read_stval();
    // trace!("into {:?}", scause.cause());
    match scause.cause() {
        Trap::Exception(Exception::UserEnvCall) => {
            // jump to next instruction anyway
            let mut cx = current_trap_cx();
            cx.sepc += 4;
            let syscall_id = cx.x[17];
            // get system call return value
            let result = syscall(
                syscall_id,
                [cx.x[10], cx.x[11], cx.x[12], cx.x[13], cx.x[14], cx.x[15]],
            );
            // cx is changed during sys_exec, so we have to call it again
            cx = current_trap_cx();
            if syscall_id != SYSCALL_EXEC || result < 0 {
                cx.x[10] = result as usize;
            }
        }
        Trap::Exception(Exception::StoreFault)
        | Trap::Exception(Exception::StorePageFault)
        | Trap::Exception(Exception::InstructionFault)
        | Trap::Exception(Exception::InstructionPageFault)
        | Trap::Exception(Exception::LoadFault)
        | Trap::Exception(Exception::LoadPageFault) => {
            let handled = match scause.cause() {
                Trap::Exception(Exception::StorePageFault) => current_process()
                    .inner_exclusive_access()
                    .memory_set
                    .handle_lazy_page_fault(stval.into(), true, false),
                Trap::Exception(Exception::LoadPageFault) => current_process()
                    .inner_exclusive_access()
                    .memory_set
                    .handle_lazy_page_fault(stval.into(), false, false),
                Trap::Exception(Exception::InstructionPageFault) => current_process()
                    .inner_exclusive_access()
                    .memory_set
                    .handle_lazy_page_fault(stval.into(), false, true),
                _ => false,
            };
            if handled {
                trap_return();
            }
            error!(
                "[kernel] trap_handler: {:?} in application, bad addr = {:#x}, bad instruction = {:#x}, kernel killed it.",
                scause.cause(),
                stval,
                current_trap_cx().sepc,
            );
            current_add_signal(SignalFlags::SIGSEGV);
        }
        Trap::Exception(Exception::IllegalInstruction) => {
            current_add_signal(SignalFlags::SIGILL);
        }
        Trap::Exception(Exception::Breakpoint) => {
            current_add_signal(SignalFlags::SIGABRT);
        }
        Trap::Interrupt(Interrupt::SupervisorTimer) => {
            set_next_trigger();
            check_process_alarms(get_time_us());
            check_timer();
            suspend_current_and_run_next();
        }
        _ => {
            panic!(
                "Unsupported trap {:?}, stval = {:#x}!",
                scause.cause(),
                stval
            );
        }
    }
    // check signals
    if let Some((errno, msg)) = check_signals_of_current() {
        trace!("[kernel] trap_handler: .. check signals {}", msg);
        exit_current_and_run_next(errno);
    }
    trap_return();
}

/// return to user space
#[no_mangle]
pub fn trap_return() -> ! {
    //disable_supervisor_interrupt();
    set_user_trap_entry();
    let trap_cx_user_va = current_trap_cx_user_va();
    let user_satp = current_user_token();
    let restore_va = arch_trap::restore_va(TRAMPOLINE);
    // trace!("[kernel] trap_return: ..before return");
    arch_trap::jump_to_restore(restore_va, trap_cx_user_va, user_satp);
}

/// handle trap from kernel
#[no_mangle]
pub fn trap_from_kernel() -> ! {
    panic!(
        "a trap {:?} from kernel! stval={:#x} sepc={:#x}",
        arch_trap::read_scause().cause(),
        arch_trap::read_stval(),
        arch_trap::read_sepc(),
    );
}

pub use context::TrapContext;

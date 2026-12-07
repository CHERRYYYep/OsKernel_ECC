//! Implementation of process [`ProcessControlBlock`] and task(thread) [`TaskControlBlock`] management mechanism
//!
//! Here is the entry for task scheduling required by other modules
//! (such as syscall or clock interrupt).
//! By suspending or exiting the current task, you can
//! modify the task state, manage the task queue through TASK_MANAGER (in task/manager.rs) ,
//! and switch the control flow through PROCESSOR (in task/processor.rs) .
//!
//! Be careful when you see [`__switch`]. Control flow around this function
//! might not be what you expect.

pub mod elf_loader;
mod id;
mod initproc;
mod manager;
mod process;
mod processor;
mod signal;
mod switch;
#[allow(clippy::module_inception)]
mod task;
mod test_runner;

use self::id::TaskUserRes;
use crate::mm::{PageTable, VirtAddr};
use crate::syscall::wake_futex_waiters;
use crate::task::manager::{add_stopping_task, PID2PCB};
use crate::timer::remove_timer;
use alloc::{sync::Arc, vec::Vec};
use manager::fetch_task;
use switch::__switch;

pub use crate::arch::context::TaskContext;
pub use id::{
    init_idle_pid, kstack_alloc, pid_alloc, reserve_init_pid, KernelStack, PidHandle, IDLE_PID,
};
pub use manager::{add_task, pid2process, remove_from_pid2process, remove_task, wakeup_task};
pub use process::{MmapFileRegion, ProcessControlBlock, MAX_FD};
pub use processor::{
    current_kstack_top, current_process, current_task, current_trap_cx, current_user_token,
    run_tasks, schedule, take_current_task,
};
pub use signal::SignalFlags;
pub use task::{TaskControlBlock, TaskStatus};

/// Return a stable snapshot of all live processes known to the pid table.
pub fn all_processes() -> Vec<Arc<ProcessControlBlock>> {
    let map = PID2PCB.exclusive_access();
    map.values().cloned().collect()
}

/// Deliver expired process alarms scheduled by ITIMER_REAL.
pub fn check_process_alarms(now_us: usize) {
    let processes: Vec<_> = {
        let map = PID2PCB.exclusive_access();
        map.values().cloned().collect()
    };
    for process in processes {
        let mut inner = process.inner_exclusive_access();
        let Some(deadline) = inner.alarm_deadline_us else {
            continue;
        };
        if deadline > now_us {
            continue;
        }
        inner.alarm_deadline_us = None;
        if let Some(flag) = SignalFlags::from_signal(14) {
            inner.signals |= flag;
        }
        for task in inner.tasks.iter().flatten() {
            let mut task_inner = task.inner_exclusive_access();
            if task_inner.task_status == TaskStatus::Blocked {
                task_inner.task_status = TaskStatus::Ready;
                drop(task_inner);
                add_task(Arc::clone(task));
            }
        }
    }
}

fn wake_blocked_tasks(process: &Arc<ProcessControlBlock>) {
    let tasks: Vec<_> = process
        .inner_exclusive_access()
        .tasks
        .iter()
        .flatten()
        .cloned()
        .collect();
    for task in tasks {
        wakeup_task(task);
    }
}

/// Make current task suspended and switch to the next task
pub fn suspend_current_and_run_next() {
    // There must be an application running.
    let task = take_current_task().unwrap();

    // ---- access current TCB exclusively
    let mut task_inner = task.inner_exclusive_access();
    let task_cx_ptr = &mut task_inner.task_cx as *mut TaskContext;
    // Change status to Ready
    task_inner.task_status = TaskStatus::Ready;
    drop(task_inner);
    // ---- release current TCB

    // push back to ready queue.
    add_task(task);
    // jump to scheduling cycle
    schedule(task_cx_ptr);
    exit_current_if_sigkill_pending();
}

/// Make current task blocked and switch to the next task.
pub fn block_current_and_run_next() {
    let task = take_current_task().unwrap();
    let mut task_inner = task.inner_exclusive_access();
    let task_cx_ptr = &mut task_inner.task_cx as *mut TaskContext;
    task_inner.task_status = TaskStatus::Blocked;
    drop(task_inner);
    schedule(task_cx_ptr);
    exit_current_if_sigkill_pending();
}

/// Exit the current 'Running' task and run the next task in task list.
pub fn exit_current_and_run_next(exit_code: i32) {
    trace!(
        "kernel: pid[{}] exit_current_and_run_next",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    // take from Processor
    let task = take_current_task().unwrap();
    let mut task_inner = task.inner_exclusive_access();
    let process = task.process.upgrade().unwrap();
    let tid = task_inner.res.as_ref().unwrap().tid;
    let clear_child_tid = task_inner.clear_child_tid;
    if clear_child_tid != 0 {
        let token = process.inner_exclusive_access().memory_set.token();
        if let Some(pa) = PageTable::from_token(token).translate_va(VirtAddr::from(clear_child_tid))
        {
            *pa.get_mut::<i32>() = 0;
            wake_futex_waiters(clear_child_tid, 1);
        }
    }
    // record exit code
    task_inner.exit_code = Some(exit_code);
    task_inner.res = None;
    // here we do not remove the thread since we are still using the kstack
    // it will be deallocated when sys_waittid is called
    drop(task_inner);

    // Move the task to stop-wait status, to avoid kernel stack from being freed
    // while still executing on it (for both main and non-main threads).
    add_stopping_task(task);
    // however, if this is the main thread of current process
    // the process should terminate at once
    if tid == 0 {
        let pid = process.getpid();
        let is_managed_root = test_runner::is_managed_root(&process);
        {
            let mut process_inner = process.inner_exclusive_access();
            // Make the exit visible to the parent before any further teardown.
            process_inner.is_zombie = true;
            process_inner.exit_code = exit_code;
            if let Some(parent) = process_inner.parent.as_ref().and_then(|parent| parent.upgrade())
            {
                wake_blocked_tasks(&parent);
            }
        }
        if pid == IDLE_PID {
            println!(
                "[kernel] Idle process exit with exit_code {} ...",
                exit_code
            );
            if exit_code != 0 {
                // non-zero idle exit means failure for the QEMU judge harness
                crate::arch::platform::exit_failure();
            } else {
                // zero idle exit means success for the QEMU judge harness
                crate::arch::platform::exit_success();
            }
        }
        if is_managed_root {
            test_runner::on_managed_exit(pid, exit_code);
        }
        remove_from_pid2process(pid);
        let process_inner = process.inner_exclusive_access();
        {
            // orphan child processes if their top-level test exits first
            for child in process_inner.children.iter() {
                child.inner_exclusive_access().parent = None;
            }
        }

        // deallocate user res (including tid/trap_cx/ustack) of all threads
        // it has to be done before we dealloc the whole memory_set
        // otherwise they will be deallocated twice
        let mut recycle_res = Vec::<TaskUserRes>::new();
        for task in process_inner.tasks.iter().filter(|t| t.is_some()) {
            let task = task.as_ref().unwrap();
            // if other tasks are Ready in TaskManager or waiting for a timer to be
            // expired, we should remove them.
            //
            // Mention that we do not need to consider Mutex/Semaphore since they
            // are limited in a single process. Therefore, the blocked tasks are
            // removed when the PCB is deallocated.
            trace!("kernel: exit_current_and_run_next .. remove_inactive_task");
            remove_inactive_task(Arc::clone(&task));
            let mut task_inner = task.inner_exclusive_access();
            if let Some(res) = task_inner.res.take() {
                recycle_res.push(res);
            }
        }
        // dealloc_tid and dealloc_user_res require access to PCB inner, so we
        // need to collect those user res first, then release process_inner
        // for now to avoid deadlock/double borrow problem.
        drop(process_inner);
        recycle_res.clear();

        // Ensure hardware page-table root CSR is off the dying process's root
        // page table before recycling its frames and dropping `process`.
        #[cfg(target_arch = "riscv64")]
        crate::arch::paging::activate_token(crate::mm::kernel_token());
        #[cfg(target_arch = "loongarch64")]
        crate::arch::paging::clear_active_user_token();
        let mut process_inner = process.inner_exclusive_access();
        process_inner.children.clear();
        // deallocate other data in user space i.e. program code/data section
        process_inner.memory_set.recycle_data_pages();
        // drop file descriptors
        process_inner.fd_table.clear();
        process_inner.fd_flags.clear();
        // remove all tasks
        process_inner.tasks.clear();
        drop(process_inner);
        if is_managed_root {
            if !test_runner::spawn_next_managed() {
                let succeeded = test_runner::managed_run_succeeded(exit_code);
                crate::arch::log_compat_summary();
                if succeeded {
                    crate::arch::platform::exit_success();
                } else {
                    crate::arch::platform::exit_failure();
                }
            }
        }
    }
    drop(process);
    // we do not have to save task context
    let mut _unused = TaskContext::zero_init();
    schedule(&mut _unused as *mut _);
}

/// Start the fast dual-architecture smoke test suite (`OSKERNEL_RUN_TESTS=smoke`).
pub fn add_smoke_test_runner() {
    test_runner::add_smoke_test_runner();
}

/// Start the built-in automated regression test suite (`OSKERNEL_RUN_TESTS=1`).
pub fn add_test_runner() {
    test_runner::add_test_runner();
}

/// Add a single script-backed workload as the initial user process.
pub fn add_script_initproc(script_path: &str) {
    test_runner::add_script_initproc(script_path);
}

/// Start the default user-space `init` process (`/sbin/init`, `/bin/sh`, or
/// compat BusyBox shell fallback).
pub fn add_default_initproc() {
    initproc::add_default_initproc();
}

/// Start an explicit user ELF binary as the initial user process.
pub fn add_init_binary(user_path: &str) {
    initproc::add_init_binary(user_path);
}

/// Check if the current task has any signal to handle
pub fn check_signals_of_current() -> Option<(i32, &'static str)> {
    const SIGKILL: usize = 9;
    const SIGKILL_MASK: u32 = 1u32 << SIGKILL;
    let process = current_process();
    let mut process_inner = process.inner_exclusive_access();
    if process_inner
        .signals
        .contains(SignalFlags::from_bits_truncate(SIGKILL_MASK))
    {
        process_inner
            .signals
            .remove(SignalFlags::from_bits_truncate(SIGKILL_MASK));
        return Some((-(SIGKILL as i32), "Killed by SIGKILL"));
    }
    let mut bits = process_inner.signals.bits();
    while bits != 0 {
        let signal = bits.trailing_zeros() as usize;
        let signal_mask = 1u32 << signal;
        let sigset_mask = 1usize << (signal - 1);
        bits &= !signal_mask;
        if (process_inner.sigmask & sigset_mask) != 0 {
            continue;
        }
        let handler = process_inner.sigactions[signal][0];
        if handler == 1 {
            process_inner
                .signals
                .remove(SignalFlags::from_bits_truncate(signal_mask));
            continue;
        }
        if handler > 1 {
            let restorer = process_inner.sigactions[signal][2];
            process_inner
                .signals
                .remove(SignalFlags::from_bits_truncate(signal_mask));
            drop(process_inner);
            let task = current_task().unwrap();
            let trap_cx = current_trap_cx();
            task.inner_exclusive_access().signal_trap_cx = Some(*trap_cx);
            trap_cx.set_signal_handler(handler, restorer, signal);
            return None;
        }
        return process_inner.signals.check_error();
    }
    None
}

/// Terminate the current process if a pending SIGKILL woke it from a kernel wait path.
pub fn exit_current_if_sigkill_pending() {
    const SIGKILL: usize = 9;
    const SIGKILL_MASK: u32 = 1u32 << SIGKILL;
    let process = current_process();
    let mut process_inner = process.inner_exclusive_access();
    if !process_inner
        .signals
        .contains(SignalFlags::from_bits_truncate(SIGKILL_MASK))
    {
        return;
    }
    process_inner
        .signals
        .remove(SignalFlags::from_bits_truncate(SIGKILL_MASK));
    drop(process_inner);
    exit_current_and_run_next(-(SIGKILL as i32));
}

/// Add signal to the current task
pub fn current_add_signal(signal: SignalFlags) {
    let process = current_process();
    let mut process_inner = process.inner_exclusive_access();
    process_inner.signals |= signal;
}

/// the inactive(blocked) tasks are removed when the PCB is deallocated.(called by exit_current_and_run_next)
pub fn remove_inactive_task(task: Arc<TaskControlBlock>) {
    remove_task(Arc::clone(&task));
    trace!("kernel: remove_inactive_task .. remove_timer");
    remove_timer(Arc::clone(&task));
}

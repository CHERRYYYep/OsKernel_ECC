//! LoongArch64 task context switch entry.

use super::context::TaskContext;
use super::platform;
use core::arch::global_asm;

global_asm!(include_str!("switch.S"));

extern "C" {
    /// Switch to `next_task_cx_ptr`, saving the current context in
    /// `current_task_cx_ptr`.
    pub fn __switch(current_task_cx_ptr: *mut TaskContext, next_task_cx_ptr: *const TaskContext);
}

/// Report the LoongArch64 switch skeleton without invoking it.
pub fn report_status() {
    let _unused = TaskContext::zero_init();
    let switch_addr = __switch as *const () as usize;
    platform::console_write_fmt(format_args!(
        "[kernel-la] switch skeleton context_size={} switch={switch_addr:#x}\n",
        core::mem::size_of::<TaskContext>()
    ));
}

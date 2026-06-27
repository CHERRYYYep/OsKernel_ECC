//! LoongArch64 task context switch entry.

use super::context::TaskContext;
use super::platform;
use core::arch::global_asm;
use core::mem;

global_asm!(include_str!("switch.S"));

extern "C" {
    /// Switch to `next_task_cx_ptr`, saving the current context in
    /// `current_task_cx_ptr`.
    pub fn __switch(current_task_cx_ptr: *mut TaskContext, next_task_cx_ptr: *const TaskContext);
}

#[repr(align(16))]
struct SwitchProbeStack {
    _bytes: [u8; 4096],
}

static mut SWITCH_PROBE_STACK: SwitchProbeStack = SwitchProbeStack { _bytes: [0; 4096] };
static mut SWITCH_PROBE_CURRENT: *mut TaskContext = core::ptr::null_mut();
static mut SWITCH_PROBE_IDLE: *mut TaskContext = core::ptr::null_mut();
static mut SWITCH_PROBE_STAGE: usize = 0;

/// Report the LoongArch64 switch implementation.
pub fn report_status() {
    let _unused = TaskContext::zero_init();
    let switch_addr = __switch as *const () as usize;
    platform::console_write_fmt(format_args!(
        "[kernel-la] switch status context_size={} switch={switch_addr:#x}\n",
        core::mem::size_of::<TaskContext>()
    ));
}

/// Run an early LoongArch64 context switch probe.
pub fn run_switch_probe() {
    let mut idle_context = TaskContext::zero_init();
    let stack_top = switch_probe_stack_top();
    let mut probe_context =
        TaskContext::new_kernel_thread(switch_probe_entry as *const () as usize, stack_top);
    unsafe {
        // SAFETY: The early LoongArch64 binary is still single-core and has no
        // scheduler. These raw pointers refer to stack-local contexts that stay
        // alive across the immediately following switch into `switch_probe_entry`.
        SWITCH_PROBE_IDLE = &mut idle_context;
        SWITCH_PROBE_CURRENT = &mut probe_context;
        SWITCH_PROBE_STAGE = 1;
        __switch(&mut idle_context, &probe_context);
    }
    let stage = unsafe {
        // SAFETY: The probe is single-core and the switched context has already
        // returned to this stack before the stage value is read.
        SWITCH_PROBE_STAGE
    };
    platform::console_write_fmt(format_args!(
        "[kernel-la] switch probe returned stage={stage}\n"
    ));
    assert_eq!(stage, 2);
}

extern "C" fn switch_probe_entry() {
    platform::console_write_str("[kernel-la] switch probe entered\n");
    unsafe {
        // SAFETY: `run_switch_probe` initializes both pointers immediately
        // before switching here, and the pointed contexts outlive this switch.
        SWITCH_PROBE_STAGE = 2;
        __switch(SWITCH_PROBE_CURRENT, SWITCH_PROBE_IDLE);
    }
    platform::console_write_str("[kernel-la] switch probe unexpected resume\n");
    platform::halt();
}

fn switch_probe_stack_top() -> usize {
    let start = core::ptr::addr_of_mut!(SWITCH_PROBE_STACK) as usize;
    (start + mem::size_of::<SwitchProbeStack>()) & !0xf
}

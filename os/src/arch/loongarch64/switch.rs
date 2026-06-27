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
static mut SCHED_PROBE_STACK_0: SwitchProbeStack = SwitchProbeStack { _bytes: [0; 4096] };
static mut SCHED_PROBE_STACK_1: SwitchProbeStack = SwitchProbeStack { _bytes: [0; 4096] };
static mut TRAP_RETURN_PROBE_STACK: SwitchProbeStack = SwitchProbeStack { _bytes: [0; 4096] };
static mut SCHED_PROBE_TASKS: [TaskContext; 2] =
    [TaskContext::zero_init(), TaskContext::zero_init()];
static mut SCHED_PROBE_IDLE: *mut TaskContext = core::ptr::null_mut();
static mut SCHED_PROBE_CURRENT: usize = usize::MAX;
static mut SCHED_PROBE_TRACE: usize = 0;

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

/// Run an early two-task LoongArch64 scheduler probe.
pub fn run_scheduler_probe() {
    let mut idle_context = TaskContext::zero_init();
    unsafe {
        // SAFETY: This is a single-core early boot probe with no interrupts or
        // scheduler. All global slots are private to this controlled probe.
        SCHED_PROBE_IDLE = &mut idle_context;
        SCHED_PROBE_CURRENT = usize::MAX;
        SCHED_PROBE_TRACE = 0;
        SCHED_PROBE_TASKS[0] = TaskContext::new_kernel_thread(
            scheduler_probe_task0 as *const () as usize,
            scheduler_probe_stack_top(core::ptr::addr_of_mut!(SCHED_PROBE_STACK_0)),
        );
        SCHED_PROBE_TASKS[1] = TaskContext::new_kernel_thread(
            scheduler_probe_task1 as *const () as usize,
            scheduler_probe_stack_top(core::ptr::addr_of_mut!(SCHED_PROBE_STACK_1)),
        );
    }

    scheduler_probe_run_next(&mut idle_context, 0, 0x1);
    scheduler_probe_run_next(&mut idle_context, 1, 0x12);
    scheduler_probe_run_next(&mut idle_context, 0, 0x123);
    scheduler_probe_run_next(&mut idle_context, 1, 0x1234);

    let trace = unsafe {
        // SAFETY: All probe tasks have yielded back to this idle context, so no
        // switched context can mutate the trace while it is read.
        SCHED_PROBE_TRACE
    };
    platform::console_write_fmt(format_args!(
        "[kernel-la] scheduler probe complete trace={trace:#x}\n"
    ));
    assert_eq!(trace, 0x1234);
}

/// Switch into a context built through `TaskContext::goto_trap_return()`.
///
/// This is still an early controlled probe. The target LoongArch64
/// `trap_return` entry currently reports that full user restore is unsupported
/// and halts instead of pretending to return to a real user address space.
pub fn run_trap_return_context_probe() -> ! {
    let mut idle_context = TaskContext::zero_init();
    let stack_top = scheduler_probe_stack_top(core::ptr::addr_of_mut!(TRAP_RETURN_PROBE_STACK));
    let trap_return_context = TaskContext::goto_trap_return(stack_top);
    super::trap::begin_trap_return_probe(stack_top);
    platform::console_write_str("[kernel-la] trap-return context probe enter\n");
    unsafe {
        // SAFETY: This is the final single-core early probe and no locks are
        // held across the switch. `trap_return_context` lives until the switch
        // target halts, so the raw pointer remains valid for the transition.
        __switch(&mut idle_context, &trap_return_context);
    }
    platform::console_write_str("[kernel-la] trap-return context probe unexpected resume\n");
    platform::halt();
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

fn scheduler_probe_run_next(
    idle_context: &mut TaskContext,
    task_id: usize,
    expected_trace: usize,
) {
    unsafe {
        // SAFETY: The selected task context and the idle context are private to
        // this early scheduler probe. No locks are held across this switch.
        SCHED_PROBE_CURRENT = task_id;
        let next = core::ptr::addr_of!(SCHED_PROBE_TASKS[task_id]);
        __switch(idle_context, next);
    }
    let trace = unsafe {
        // SAFETY: The selected task has yielded back to idle before this read.
        SCHED_PROBE_TRACE
    };
    platform::console_write_fmt(format_args!(
        "[kernel-la] scheduler probe idle task={task_id} trace={trace:#x}\n"
    ));
    assert_eq!(trace, expected_trace);
}

extern "C" fn scheduler_probe_task0() {
    platform::console_write_str("[kernel-la] scheduler probe task0 step=1\n");
    scheduler_probe_push_trace(0x1);
    scheduler_probe_yield();
    platform::console_write_str("[kernel-la] scheduler probe task0 step=2\n");
    scheduler_probe_push_trace(0x3);
    scheduler_probe_yield();
    scheduler_probe_unexpected_resume(0);
}

extern "C" fn scheduler_probe_task1() {
    platform::console_write_str("[kernel-la] scheduler probe task1 step=1\n");
    scheduler_probe_push_trace(0x2);
    scheduler_probe_yield();
    platform::console_write_str("[kernel-la] scheduler probe task1 step=2\n");
    scheduler_probe_push_trace(0x4);
    scheduler_probe_yield();
    scheduler_probe_unexpected_resume(1);
}

fn scheduler_probe_yield() {
    unsafe {
        // SAFETY: `SCHED_PROBE_CURRENT` is set by the idle scheduler before
        // entering the task. Both contexts live for the whole probe.
        let current = SCHED_PROBE_CURRENT;
        let current_context = core::ptr::addr_of_mut!(SCHED_PROBE_TASKS[current]);
        __switch(current_context, SCHED_PROBE_IDLE);
    }
}

fn scheduler_probe_push_trace(value: usize) {
    unsafe {
        // SAFETY: Only the currently running probe task mutates the trace, and
        // execution is cooperatively serialized by explicit `__switch` calls.
        SCHED_PROBE_TRACE = (SCHED_PROBE_TRACE << 4) | value;
    }
}

fn scheduler_probe_unexpected_resume(task_id: usize) -> ! {
    platform::console_write_fmt(format_args!(
        "[kernel-la] scheduler probe task{task_id} unexpected resume\n"
    ));
    platform::halt();
}

fn scheduler_probe_stack_top(stack: *mut SwitchProbeStack) -> usize {
    (stack as usize + mem::size_of::<SwitchProbeStack>()) & !0xf
}

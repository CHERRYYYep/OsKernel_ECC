//! Minimal LoongArch64 kernel entry used while bringing up the backend.

#![deny(missing_docs)]
#![deny(warnings)]
#![no_std]
#![no_main]
#![feature(alloc_error_handler)]

extern crate alloc;

#[macro_use]
extern crate bitflags;
#[macro_use]
extern crate log;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use core::arch::global_asm;
use core::panic::PanicInfo;

macro_rules! println {
    ($fmt: literal $(, $($arg: tt)+)?) => {
        $crate::arch::platform::console_write_fmt(format_args!(concat!($fmt, "\n") $(, $($arg)+)?))
    };
}

macro_rules! info {
    ($fmt: literal $(, $($arg: tt)+)?) => {
        $crate::arch::platform::console_write_fmt(format_args!(concat!("[kernel-la] ", $fmt, "\n") $(, $($arg)+)?))
    };
}

#[path = "../arch/mod.rs"]
pub mod arch;
#[path = "../config.rs"]
mod config;
#[path = "../drivers/mod.rs"]
pub mod drivers;
#[path = "../fs/mod.rs"]
pub mod fs;
#[path = "../mm/mod.rs"]
pub mod mm;
#[path = "../sync/mod.rs"]
pub mod sync;
#[path = "../syscall/mod.rs"]
pub mod syscall;
#[path = "../task/mod.rs"]
pub mod task;
#[path = "../timer.rs"]
mod timer;
#[path = "../trap/mod.rs"]
pub mod trap;

use arch::{context, paging, pci, platform, switch, trap as la_trap, trap_context};
use mm::{
    frame_alloc, init_frame_allocator, kernel_token, MemorySet, PTEFlags, PageTableEntry, PhysAddr,
    PhysPageNum, VirtAddr,
};

global_asm!(include_str!("../arch/loongarch64/entry.S"));

/// Early LoongArch64 Rust entry.
#[no_mangle]
pub extern "C" fn rust_main_la() -> ! {
    let _ = (
        core::mem::size_of::<context::TaskContext>(),
        platform::KERNEL_BASE,
        platform::UART_BASE,
        platform::UART_SIZE,
        platform::UART_CLOCK_FREQ,
        platform::CLOCK_FREQ,
        platform::MMIO.len(),
        platform::LOW_MEMORY_BASE,
        platform::LOW_MEMORY_SIZE,
        platform::HIGH_MEMORY_BASE,
        platform::HIGH_MEMORY_SIZE,
        platform::MEMORY_END,
        config::PAGE_SIZE,
        config::PAGE_SIZE_BITS,
        config::TRAMPOLINE,
        config::TRAP_CONTEXT_BASE,
        config::MEMORY_END,
        config::CLOCK_FREQ,
        config::MMIO.len(),
        config::KERNEL_STACK_SIZE,
        config::KERNEL_HEAP_SIZE,
    );
    platform::console_write_str("[kernel-la] Hello from LoongArch64\n");
    let _shutdown_hook: fn() -> ! = platform::shutdown;
    let _exit_hooks: (fn() -> !, fn() -> !) = (platform::exit_success, platform::exit_failure);
    platform::console_write_str("[kernel-la] clear_bss begin\n");
    clear_bss();
    platform::console_write_str("[kernel-la] clear_bss done\n");
    platform::console_write_str("[kernel-la] heap init begin\n");
    init_heap();
    platform::console_write_str("[kernel-la] heap init done\n");
    heap_smoke_test();
    report_platform_plan();
    report_frame_allocator_plan();
    run_frame_allocator_probe();
    run_kernel_memory_set_probe();
    report_address_plan();
    report_pte_plan();
    platform::console_write_str("[kernel-la] trap init begin\n");
    la_trap::init();
    let _trap_smoke_entry: fn() -> ! = la_trap::trigger_test_exception;
    platform::console_write_str("[kernel-la] trap init done\n");
    trap_context::report_status();
    la_trap::run_recoverable_probe();
    la_trap::run_user_probe();
    paging::report_status();
    pci::report_status();
    switch::report_status();
    switch::run_switch_probe();
    switch::run_scheduler_probe();
    run_generic_timer_probe();
    run_basic_exit_process();
}

fn clear_bss() {
    extern "C" {
        fn sbss();
        fn ebss();
    }
    unsafe {
        // SAFETY: `sbss` and `ebss` are provided by the LoongArch64 linker
        // script and delimit writable `.bss` after the boot stack. This runs
        // before heap initialization and before any `.bss` state is relied on.
        let start = sbss as *const () as usize;
        let end = ebss as *const () as usize;
        core::slice::from_raw_parts_mut(start as *mut u8, end - start).fill(0);
    }
}

fn init_heap() {
    mm::init_heap();
}

fn heap_smoke_test() {
    let value = Box::new(0x4c41usize);
    platform::console_write_fmt(format_args!("[kernel-la] heap smoke value={:#x}\n", *value));
}

fn report_platform_plan() {
    platform::console_write_fmt(format_args!(
        "[kernel-la] platform plan clock_freq={} mmio_ranges={} uart={:#x}+{:#x} trampoline={:#x} trap_context_base={:#x} kernel_stack={} kernel_heap={}\n",
        platform::CLOCK_FREQ,
        platform::MMIO.len(),
        platform::UART_BASE,
        platform::UART_SIZE,
        config::TRAMPOLINE,
        config::TRAP_CONTEXT_BASE,
        config::KERNEL_STACK_SIZE,
        config::KERNEL_HEAP_SIZE
    ));
}

fn report_frame_allocator_plan() {
    extern "C" {
        fn ekernel();
    }
    let start = align_up(ekernel as *const () as usize, 4096);
    let end = platform::MEMORY_END & !(4096 - 1);
    let bytes = end.saturating_sub(start);
    let pages = bytes / 4096;
    platform::console_write_fmt(format_args!(
        "[kernel-la] frame allocator plan start={start:#x} end={end:#x} pages={pages} memory_end={:#x}\n",
        platform::MEMORY_END
    ));
}

fn run_frame_allocator_probe() {
    platform::console_write_str("[kernel-la] frame allocator init begin\n");
    init_frame_allocator();
    let Some(first_frame) = frame_alloc() else {
        platform::console_write_str("[kernel-la] frame allocator probe alloc failed\n");
        return;
    };
    let first_ppn = usize::from(first_frame.ppn);
    drop(first_frame);
    let Some(recycled_frame) = frame_alloc() else {
        platform::console_write_str("[kernel-la] frame allocator probe recycled alloc failed\n");
        return;
    };
    let recycled_ppn = usize::from(recycled_frame.ppn);
    drop(recycled_frame);
    platform::console_write_fmt(format_args!(
        "[kernel-la] frame allocator probe first_ppn={first_ppn:#x} recycled_ppn={recycled_ppn:#x} recycled_match={}\n",
        first_ppn == recycled_ppn
    ));
}

fn run_kernel_memory_set_probe() {
    platform::console_write_str("[kernel-la] kernel memory set probe begin\n");
    let memory_set = MemorySet::new_kernel();
    let token = memory_set.token();
    let kernel_space_token = kernel_token();
    let area_count = memory_set.areas.len();
    let shared_count = memory_set.areas.iter().filter(|area| area.shared).count();
    let trampoline_mapped = memory_set
        .translate(VirtAddr::from(config::TRAMPOLINE).floor())
        .is_some();
    let kernel_mapped = memory_set
        .translate(VirtAddr::from(platform::KERNEL_BASE).floor())
        .is_some();
    let uart_mapped = memory_set
        .translate(VirtAddr::from(platform::UART_BASE).floor())
        .is_some();
    platform::console_write_fmt(format_args!(
        "[kernel-la] kernel memory set probe token={token:#x} kernel_space_token={kernel_space_token:#x} areas={area_count} shared={shared_count} trampoline={} kernel={} uart={}\n",
        trampoline_mapped,
        kernel_mapped,
        uart_mapped
    ));
    drop(memory_set);
}

fn run_generic_timer_probe() {
    let ticks = timer::get_time();
    let millis = timer::get_time_ms();
    let micros = timer::get_time_us();
    platform::console_write_fmt(format_args!(
        "[kernel-la] generic timer ticks={ticks} ms={millis} us={micros}\n"
    ));
    timer::set_next_trigger();
}

fn run_basic_exit_process() -> ! {
    const USER_PATH: &str = match option_env!("LA_USER_PATH") {
        Some(path) => path,
        None => "/musl/basic/exit",
    };
    platform::console_write_fmt(format_args!(
        "[kernel-la] process launch begin path={USER_PATH}\n"
    ));
    task::init_idle_pid();
    if USER_PATH.ends_with(".sh") {
        task::add_script_initproc(USER_PATH);
        task::run_tasks();
        platform::halt();
    }
    let Some(image) = pci::load_user_image(USER_PATH) else {
        platform::console_write_str("[kernel-la] process launch load failed\n");
        platform::halt();
    };
    platform::console_write_fmt(format_args!(
        "[kernel-la] process launch image app_len={} interp_len={}\n",
        image.app.len(),
        image.interp.len()
    ));
    let process = task::ProcessControlBlock::spawn_root(
        &image.app,
        vec![String::from(image.path)],
        String::from(user_cwd(image.path)),
    );
    platform::console_write_fmt(format_args!(
        "[kernel-la] process launch pcb pid={} queued=true\n",
        process.getpid()
    ));
    drop(process);
    task::run_tasks();
    platform::halt();
}

fn user_cwd(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(index) => &path[..index],
    }
}

fn report_address_plan() {
    let kernel_va = VirtAddr::from(platform::KERNEL_BASE);
    let kernel_vpn = kernel_va.floor();
    let kernel_indexes = kernel_vpn.indexes();
    let uart_pa = PhysAddr::from(platform::UART_BASE);
    let user_stack_va = VirtAddr::from(0x410f_6e40usize);
    let user_stack_vpn = user_stack_va.floor();
    let user_stack_indexes = user_stack_vpn.indexes();
    let roundtrip_va = usize::from(VirtAddr::from(
        usize::from(kernel_vpn) << paging::PAGE_SIZE_BITS,
    ));
    platform::console_write_fmt(format_args!(
        "[kernel-la] address plan kernel_vpn={:#x} kernel_off={:#x} kernel_idx={:?} uart_ppn={:#x} uart_off={:#x} user_stack_vpn={:#x} user_stack_off={:#x} user_stack_idx={:?} roundtrip={:#x}\n",
        usize::from(kernel_vpn),
        kernel_va.page_offset(),
        kernel_indexes,
        usize::from(uart_pa.floor()),
        uart_pa.page_offset(),
        usize::from(user_stack_vpn),
        user_stack_va.page_offset(),
        user_stack_indexes,
        roundtrip_va
    ));
}

fn report_pte_plan() {
    let ppn = PhysPageNum::from(platform::KERNEL_BASE >> paging::PAGE_SIZE_BITS);
    let flags = PTEFlags::V | PTEFlags::R | PTEFlags::W | PTEFlags::X;
    let pte = PageTableEntry::new(ppn, flags);
    let empty = PageTableEntry::empty();
    platform::console_write_fmt(format_args!(
        "[kernel-la] pte plan ppn={:#x} bits={:#x} flags={:#x} valid={} readable={} writable={} executable={} empty_valid={}\n",
        usize::from(pte.ppn()),
        pte.bits,
        pte.flags().bits(),
        pte.is_valid(),
        pte.readable(),
        pte.writable(),
        pte.executable(),
        empty.is_valid()
    ));
}

fn align_up(value: usize, align: usize) -> usize {
    (value + align - 1) & !(align - 1)
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    platform::console_write_fmt(format_args!("[kernel-la] panic: {info}\n"));
    platform::halt();
}

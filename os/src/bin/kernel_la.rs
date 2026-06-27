//! Minimal LoongArch64 kernel entry used while bringing up the backend.

#![deny(missing_docs)]
#![deny(warnings)]
#![no_std]
#![no_main]
#![feature(alloc_error_handler)]

extern crate alloc;

#[macro_use]
extern crate bitflags;

use alloc::boxed::Box;
use buddy_system_allocator::LockedHeap;
use core::alloc::Layout;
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

#[path = "../mm/address.rs"]
pub mod address;
#[path = "../arch/mod.rs"]
mod arch;
#[path = "../config.rs"]
mod config;
#[path = "../mm/frame_allocator.rs"]
mod frame_allocator;
#[path = "../mm/memory_set.rs"]
mod memory_set;
#[path = "../mm/memory_set_user.rs"]
mod memory_set_user;
#[path = "../mm/page_table.rs"]
mod page_table;
#[path = "../mm/pte.rs"]
pub mod pte;
#[path = "../sync/up.rs"]
mod sync;
#[path = "../timer.rs"]
mod timer;

use address::{PhysAddr, PhysPageNum, StepByOne, VPNRange, VirtAddr, VirtPageNum};
use arch::{context, paging, pci, platform, switch, trap, trap_context};
use frame_allocator::{frame_alloc, init_frame_allocator, FrameTracker};
use memory_set::MemorySet;
use page_table::PageTable;
use pte::{PTEFlags, PageTableEntry};

global_asm!(include_str!("../arch/loongarch64/entry.S"));

const EARLY_HEAP_SIZE: usize = 4 * 1024 * 1024;

#[global_allocator]
static HEAP_ALLOCATOR: LockedHeap = LockedHeap::empty();

#[link_section = ".bss.heap"]
static mut EARLY_HEAP: [u8; EARLY_HEAP_SIZE] = [0; EARLY_HEAP_SIZE];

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
    trap::init();
    let _trap_smoke_entry: fn() -> ! = trap::trigger_test_exception;
    platform::console_write_str("[kernel-la] trap init done\n");
    trap_context::report_status();
    trap::run_recoverable_probe();
    trap::run_user_probe();
    paging::report_status();
    pci::report_status();
    switch::report_status();
    switch::run_switch_probe();
    switch::run_scheduler_probe();
    run_generic_timer_probe();
    switch::run_trap_return_context_probe();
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
    unsafe {
        // SAFETY: `EARLY_HEAP` is a private `.bss.heap` buffer and heap
        // initialization runs once during the single-core early boot path.
        let heap_start = core::ptr::addr_of_mut!(EARLY_HEAP) as *mut u8 as usize;
        HEAP_ALLOCATOR.lock().init(heap_start, EARLY_HEAP_SIZE);
    }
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
    let kernel_space_token = memory_set::kernel_token();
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

#[alloc_error_handler]
fn handle_alloc_error(layout: Layout) -> ! {
    platform::console_write_fmt(format_args!(
        "[kernel-la] heap allocation error: {layout:?}\n"
    ));
    platform::halt();
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    platform::console_write_fmt(format_args!("[kernel-la] panic: {info}\n"));
    platform::halt();
}

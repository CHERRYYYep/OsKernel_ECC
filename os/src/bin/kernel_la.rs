//! Minimal LoongArch64 kernel entry used while bringing up the backend.

#![deny(missing_docs)]
#![deny(warnings)]
#![no_std]
#![no_main]
#![feature(alloc_error_handler)]

extern crate alloc;

use alloc::boxed::Box;
use buddy_system_allocator::LockedHeap;
use core::alloc::Layout;
use core::arch::global_asm;
use core::panic::PanicInfo;

#[path = "../arch/loongarch64/mod.rs"]
mod loongarch64;

global_asm!(include_str!("../arch/loongarch64/entry.S"));

const EARLY_HEAP_SIZE: usize = 64 * 1024;

#[global_allocator]
static HEAP_ALLOCATOR: LockedHeap = LockedHeap::empty();

#[link_section = ".bss.heap"]
static mut EARLY_HEAP: [u8; EARLY_HEAP_SIZE] = [0; EARLY_HEAP_SIZE];

/// Early LoongArch64 Rust entry.
#[no_mangle]
pub extern "C" fn rust_main_la() -> ! {
    let _ = (
        loongarch64::platform::KERNEL_BASE,
        loongarch64::platform::UART_BASE,
        loongarch64::platform::UART_SIZE,
        loongarch64::platform::UART_CLOCK_FREQ,
        loongarch64::platform::LOW_MEMORY_BASE,
        loongarch64::platform::LOW_MEMORY_SIZE,
        loongarch64::platform::HIGH_MEMORY_BASE,
        loongarch64::platform::HIGH_MEMORY_SIZE,
    );
    loongarch64::platform::console_write_str("[kernel-la] Hello from LoongArch64\n");
    let _exit_hooks: (fn() -> !, fn() -> !) = (
        loongarch64::platform::exit_success,
        loongarch64::platform::exit_failure,
    );
    loongarch64::platform::console_write_str("[kernel-la] clear_bss begin\n");
    clear_bss();
    loongarch64::platform::console_write_str("[kernel-la] clear_bss done\n");
    loongarch64::platform::console_write_str("[kernel-la] heap init begin\n");
    init_heap();
    loongarch64::platform::console_write_str("[kernel-la] heap init done\n");
    heap_smoke_test();
    loongarch64::platform::console_write_str("[kernel-la] trap init begin\n");
    loongarch64::trap::init();
    let _trap_smoke_entry: fn() -> ! = loongarch64::trap::trigger_test_exception;
    loongarch64::platform::console_write_str("[kernel-la] trap init done\n");
    loongarch64::trap_context::report_status();
    loongarch64::trap::run_recoverable_probe();
    loongarch64::trap::run_user_probe();
    loongarch64::paging::report_status();
    loongarch64::switch::report_status();
    loongarch64::switch::run_switch_probe();
    loongarch64::switch::run_scheduler_probe();
    let ticks = loongarch64::platform::read_timer();
    loongarch64::platform::console_write_fmt(format_args!("[kernel-la] timer ticks={ticks}\n"));
    loongarch64::platform::set_timer(ticks + 1);
    loongarch64::platform::shutdown();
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
    loongarch64::platform::console_write_fmt(format_args!(
        "[kernel-la] heap smoke value={:#x}\n",
        *value
    ));
}

#[alloc_error_handler]
fn handle_alloc_error(layout: Layout) -> ! {
    loongarch64::platform::console_write_fmt(format_args!(
        "[kernel-la] heap allocation error: {layout:?}\n"
    ));
    loongarch64::platform::halt();
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    loongarch64::platform::console_write_fmt(format_args!("[kernel-la] panic: {info}\n"));
    loongarch64::platform::halt();
}

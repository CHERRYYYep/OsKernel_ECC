//! The main module and unified dual-architecture kernel entrypoint.
//!
//! Architecture-specific startup assembly (`entry.S`) and linker scripts live
//! symmetrically under `src/arch/<target_arch>/`, and transfer control to
//! [`rust_main()`].

#![deny(missing_docs)]
#![deny(warnings)]
#![no_std]
#![no_main]
#![feature(alloc_error_handler)]

#[macro_use]
extern crate log;

extern crate alloc;

#[macro_use]
extern crate bitflags;

pub mod arch;
#[macro_use]
mod console;
pub mod config;
pub mod drivers;
pub mod fs;
pub mod lang_items;
pub mod logging;
pub mod mm;
pub mod sync;
pub mod syscall;
pub mod task;
pub mod timer;
pub mod trap;

fn clear_bss() {
    extern "C" {
        fn sbss();
        fn ebss();
    }
    unsafe {
        // SAFETY: `sbss` and `ebss` are defined by the active architecture
        // linker script and delimit `.bss` after `.bss.stack`.
        let start = sbss as *const () as usize;
        let end = ebss as *const () as usize;
        core::slice::from_raw_parts_mut(start as *mut u8, end - start).fill(0);
    }
}

fn run_init_tasks() -> ! {
    task::init_idle_pid();
    match option_env!("OSKERNEL_RUN_TESTS") {
        Some("smoke") => {
            task::reserve_init_pid();
            task::add_smoke_test_runner();
        }
        Some(v) if !v.is_empty() && v != "0" => {
            task::reserve_init_pid();
            task::add_test_runner();
        }
        _ => {
            if let Some(user_path) = option_env!("OSKERNEL_INIT").filter(|path| !path.is_empty()) {
                if user_path.ends_with(".sh") {
                    task::add_script_initproc(user_path);
                } else {
                    task::add_init_binary(user_path);
                }
            } else {
                task::add_default_initproc();
            }
        }
    }
    task::run_tasks();
    arch::platform::exit_success();
}

/// The unified Rust kernel entrypoint invoked by `arch/<target_arch>/entry.S`.
#[no_mangle]
pub extern "C" fn rust_main() -> ! {
    clear_bss();
    println!("[kernel] Hello, world!");
    logging::init();
    mm::init();
    mm::remap_test();
    drivers::gpu::init();
    trap::init();
    trap::enable_timer_interrupt();
    timer::set_next_trigger();
    run_init_tasks();
}

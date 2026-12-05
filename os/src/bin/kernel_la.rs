//! LoongArch64 kernel entrypoint.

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

use alloc::string::String;
use alloc::vec;
use core::arch::global_asm;
use core::panic::PanicInfo;

macro_rules! println {
    ($fmt: literal $(, $($arg: tt)+)?) => {
        $crate::arch::platform::console_write_fmt(format_args!(concat!($fmt, "\n") $(, $($arg)+)?))
    };
}

#[path = "../arch/mod.rs"]
pub mod arch;
#[path = "../config.rs"]
pub mod config;
#[path = "../drivers/mod.rs"]
pub mod drivers;
#[path = "../fs/mod.rs"]
pub mod fs;
#[path = "../logging.rs"]
pub mod logging;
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

use arch::{platform, trap as la_trap};

global_asm!(include_str!("../arch/loongarch64/entry.S"));

/// LoongArch64 Rust kernel entrypoint.
#[no_mangle]
pub extern "C" fn rust_main_la() -> ! {
    clear_bss();
    println!("[kernel-la] Hello from LoongArch64");
    logging::init();
    mm::init_heap();
    mm::init_frame_allocator();
    let _ = mm::kernel_token();
    la_trap::init();
    trap::enable_timer_interrupt();
    timer::set_next_trigger();
    run_init_tasks();
}

fn clear_bss() {
    extern "C" {
        fn sbss();
        fn ebss();
    }
    unsafe {
        // SAFETY: `sbss` and `ebss` are defined by the LoongArch64 linker
        // script and delimit `.bss` after `.bss.stack`.
        let start = sbss as *const () as usize;
        let end = ebss as *const () as usize;
        core::slice::from_raw_parts_mut(start as *mut u8, end - start).fill(0);
    }
}

fn run_init_tasks() -> ! {
    task::init_idle_pid();
    if option_env!("OSKERNEL_RUN_SHELL").is_some() {
        task::add_shell_initproc();
        task::run_tasks();
        platform::exit_success();
    }
    if let Some(user_path) = option_env!("LA_USER_PATH").filter(|path| !path.is_empty()) {
        if user_path.ends_with(".sh") {
            task::add_script_initproc(user_path);
            task::run_tasks();
            platform::exit_success();
        }
        let Some(inode) = fs::open_file(user_path, fs::OpenFlags::RDONLY) else {
            platform::console_write_str("[kernel-la] process launch load failed\n");
            platform::exit_failure();
        };
        let image = inode.read_all();
        let args = vec![String::from(user_path)];
        let cwd = String::from(user_cwd(user_path));
        let process =
            if let Some(interp) = task::read_elf_interp_for_exec(user_path, image.as_slice()) {
                task::ProcessControlBlock::spawn_root_with_interp(
                    image.as_slice(),
                    interp.as_slice(),
                    args,
                    cwd,
                )
            } else {
                task::ProcessControlBlock::spawn_root(image.as_slice(), args, cwd)
            };
        process.inner_exclusive_access().exe_path = String::from(user_path);
        drop(process);
        task::run_tasks();
        platform::exit_success();
    }
    task::add_initproc();
    task::run_tasks();
    platform::exit_success();
}

fn user_cwd(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(index) => &path[..index],
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    platform::console_write_fmt(format_args!("[kernel-la] panic: {info}\n"));
    platform::halt();
}

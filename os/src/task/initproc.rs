//! Default user-space `init` launcher, kept separate from the automated test runner.
//!
//! Normal boot probes standard Linux init paths first:
//! 1. `/sbin/init`
//! 2. `/bin/sh` (when present as a real file, not a synthetic compat applet)
//! 3. Only when competition-rootfs compatibility is enabled (i.e. without
//!    `OSKERNEL_STRICT_ROOTFS=1`), falls back to `/musl/busybox sh -i`.

use crate::arch::platform::exit_failure;
use crate::config::RootfsCompatConfig;
use crate::fs::{is_busybox_applet_path, open_file, OpenFlags};
use crate::task::elf_loader::load_elf_from_path;
use crate::task::process::ProcessControlBlock;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

fn parent_dir(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(index) => &path[..index],
    }
}

fn spawn_init_process(path: &str, args: Vec<String>, cwd: &str, label: &str) -> bool {
    let loaded = match load_elf_from_path(path) {
        Ok(loaded) => loaded,
        Err(err) => {
            println!("[kernel] failed to load init {}: {:?}", path, err);
            return false;
        }
    };
    let process = match ProcessControlBlock::try_spawn_root(&loaded, args, String::from(cwd)) {
        Ok(process) => process,
        Err(err) => {
            println!("[kernel] failed to spawn init {}: {:?}", path, err);
            return false;
        }
    };
    process.inner_exclusive_access().exe_path = String::from(path);
    println!("[kernel] started {} ({}) as pid {}", label, path, process.getpid());
    true
}

/// Spawn a single explicit user ELF binary (`OSKERNEL_INIT=/path/to/elf`).
pub fn add_init_binary(user_path: &str) {
    let args = vec![String::from(user_path)];
    let cwd = parent_dir(user_path);
    if !spawn_init_process(user_path, args, cwd, "init binary") {
        exit_failure();
    }
}

/// Start the default user-space `init` process for normal interactive/demo boot.
pub fn add_default_initproc() {
    if open_file("/sbin/init", OpenFlags::RDONLY).is_some() {
        if spawn_init_process("/sbin/init", vec![String::from("/sbin/init")], "/", "/sbin/init") {
            return;
        }
        exit_failure();
    }

    if !is_busybox_applet_path("/bin/sh") && open_file("/bin/sh", OpenFlags::RDONLY).is_some() {
        if spawn_init_process(
            "/bin/sh",
            vec![String::from("/bin/sh"), String::from("-i")],
            "/",
            "/bin/sh",
        ) {
            return;
        }
        exit_failure();
    }

    let compat = RootfsCompatConfig::current();
    if (compat.synthetic_busybox_applets || compat.root_lib_aliases)
        && open_file("/musl/busybox", OpenFlags::RDONLY).is_some()
    {
        if spawn_init_process(
            "/musl/busybox",
            vec![String::from("busybox"), String::from("sh"), String::from("-i")],
            "/musl",
            "compat busybox sh",
        ) {
            return;
        }
        exit_failure();
    }

    println!("[kernel] no usable init found (checked /sbin/init, /bin/sh)");
    exit_failure();
}

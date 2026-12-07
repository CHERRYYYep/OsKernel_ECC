use crate::{
    config::PAGE_SIZE,
    fs::{open_file, OpenFlags},
    mm::{
        ensure_current_user_range_writable, frame_alloc, translated_byte_buffer, translated_ref,
        translated_refmut, translated_str, translated_writable_byte_buffer, FrameTracker,
        MapPermission, PageTable, UserBuffer, VirtAddr,
    },
    sync::UPSafeCell,
    task::{
        add_task, all_processes, block_current_and_run_next, current_process, current_task, current_trap_cx,
        current_user_token, exit_current_and_run_next, pid2process, suspend_current_and_run_next,
        MmapFileRegion, SignalFlags, TaskControlBlock, TaskStatus, ProcessControlBlock, IDLE_PID,
        MAX_FD,
    },
    timer::get_time_us,
};
use alloc::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    sync::Arc,
    vec::Vec,
};
use core::mem::size_of;
use lazy_static::*;

lazy_static! {
    static ref SHARED_MMAP_PAGES: UPSafeCell<BTreeMap<(String, usize), Arc<FrameTracker>>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
}

const SIGKILL: u32 = 9;
const SIGSTOP: usize = 19;
const SIGKILL_SIGSET_BIT: usize = 1usize << (SIGKILL as usize - 1);
const SIGSTOP_SIGSET_BIT: usize = 1usize << (SIGSTOP - 1);
const UNBLOCKABLE_SIGNAL_MASK: usize = SIGKILL_SIGSET_BIT | SIGSTOP_SIGSET_BIT;

#[repr(C)]
struct RLimit {
    cur: usize,
    max: usize,
}

#[repr(C)]
pub struct SysInfo {
    uptime: isize,
    loads: [usize; 3],
    totalram: usize,
    freeram: usize,
    sharedram: usize,
    bufferram: usize,
    totalswap: usize,
    freeswap: usize,
    procs: u16,
    pad: u16,
    totalhigh: usize,
    freehigh: usize,
    mem_unit: u32,
    _f: [u8; 0],
}

fn normalize_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    if parts.is_empty() {
        String::from("/")
    } else {
        let mut out = String::new();
        for part in parts {
            out.push('/');
            out.push_str(part);
        }
        out
    }
}

fn resolve_exec_path(raw_path: &str) -> String {
    let normalized = if raw_path.starts_with('/') {
        normalize_path(raw_path)
    } else {
        let cwd = current_process().inner_exclusive_access().cwd.clone();
        if cwd == "/" {
            normalize_path(&format!("/{}", raw_path))
        } else {
            normalize_path(&format!("{}/{}", cwd, raw_path))
        }
    };
    crate::fs::resolve_symlink_path(normalized.as_str()).unwrap_or(normalized)
}

fn resolve_interpreter_path(raw_path: &str, script_path: &str) -> String {
    let resolved = if (raw_path == "/bin/busybox" || raw_path == "/busybox")
        && open_file(raw_path, OpenFlags::RDONLY).is_none()
    {
        script_path
            .rsplit_once('/')
            .map(|(parent, _)| {
                if parent.is_empty() {
                    String::from("/busybox")
                } else {
                    format!("{}/busybox", parent)
                }
            })
            .unwrap_or_else(|| String::from("/busybox"))
    } else {
        raw_path.to_string()
    };
    resolve_exec_path(resolved.as_str())
}

fn read_exec_file(path: &str) -> Option<Arc<Vec<u8>>> {
    open_file(path, OpenFlags::RDONLY).map(|inode| inode.read_all_arc())
}

#[repr(C)]
#[derive(Debug)]
pub struct TimeVal {
    pub sec: usize,
    pub usec: usize,
}

#[repr(C)]
pub struct TimeSpec {
    pub sec: usize,
    pub nsec: usize,
}

#[repr(C)]
struct ItimerVal {
    interval: TimeVal,
    value: TimeVal,
}

#[repr(C)]
pub struct Tms {
    pub tms_utime: isize,
    pub tms_stime: isize,
    pub tms_cutime: isize,
    pub tms_cstime: isize,
}

fn read_user_bytes(ptr: usize, len: usize) -> Option<Vec<u8>> {
    if !user_range_readable(ptr, len) {
        return None;
    }
    let token = current_user_token();
    let buffers = translated_byte_buffer(token, ptr as *mut u8, len);
    if buffers.iter().map(|slice| slice.len()).sum::<usize>() < len {
        return None;
    }
    let mut raw = Vec::new();
    for slice in buffers {
        let n = (len - raw.len()).min(slice.len());
        raw.extend_from_slice(&slice[..n]);
        if raw.len() == len {
            break;
        }
    }
    Some(raw)
}

fn write_user_bytes(ptr: usize, raw: &[u8]) -> isize {
    if !user_range_writable(ptr, raw.len()) {
        return -14;
    }
    let token = current_user_token();
    let buffers = translated_writable_byte_buffer(token, ptr as *mut u8, raw.len());
    if buffers.iter().map(|slice| slice.len()).sum::<usize>() < raw.len() {
        return -14;
    }
    let mut pos = 0usize;
    for slice in buffers {
        let n = (raw.len() - pos).min(slice.len());
        unsafe {
            core::ptr::copy_nonoverlapping(raw[pos..].as_ptr(), slice.as_ptr() as *mut u8, n);
        }
        pos += n;
        if pos == raw.len() {
            break;
        }
    }
    if pos == raw.len() {
        0
    } else {
        -14
    }
}

fn user_range_accessible(ptr: usize, len: usize, write: bool) -> bool {
    if ptr == 0 {
        return false;
    }
    if len == 0 {
        return true;
    }
    let Some(end) = ptr.checked_add(len - 1) else {
        return false;
    };
    let token = current_user_token();
    if write && !ensure_current_user_range_writable(token, ptr, len) {
        return false;
    }
    let page_table = PageTable::from_token(token);
    let mut addr = ptr;
    loop {
        let virt = VirtAddr::from(addr);
        let Some(pte) = page_table.translate(virt.floor()) else {
            return false;
        };
        if !pte.readable() || (write && !pte.writable()) {
            return false;
        }
        if page_table.translate_va(virt).is_none() {
            return false;
        }
        if addr / PAGE_SIZE == end / PAGE_SIZE {
            break;
        }
        addr = (addr / PAGE_SIZE + 1) * PAGE_SIZE;
    }
    true
}

fn user_range_readable(ptr: usize, len: usize) -> bool {
    user_range_accessible(ptr, len, false)
}

fn user_range_writable(ptr: usize, len: usize) -> bool {
    user_range_accessible(ptr, len, true)
}

fn write_timespec(ts: *mut TimeSpec, value: TimeSpec) -> isize {
    let mut raw = [0u8; size_of::<TimeSpec>()];
    unsafe {
        core::ptr::copy_nonoverlapping(
            (&value as *const TimeSpec).cast::<u8>(),
            raw.as_mut_ptr(),
            raw.len(),
        );
    }
    write_user_bytes(ts as usize, &raw)
}

fn read_timespec(ts: *const TimeSpec) -> Result<TimeSpec, isize> {
    if ts.is_null() {
        return Err(-14);
    }
    let raw = read_user_bytes(ts as usize, size_of::<TimeSpec>()).ok_or(-14isize)?;
    let mut value = TimeSpec { sec: 0, nsec: 0 };
    unsafe {
        core::ptr::copy_nonoverlapping(
            raw.as_ptr(),
            (&mut value as *mut TimeSpec).cast::<u8>(),
            raw.len(),
        );
    }
    Ok(value)
}

fn write_itimerval(ptr: usize, value: ItimerVal) -> isize {
    let mut raw = [0u8; size_of::<ItimerVal>()];
    unsafe {
        core::ptr::copy_nonoverlapping(
            (&value as *const ItimerVal).cast::<u8>(),
            raw.as_mut_ptr(),
            raw.len(),
        );
    }
    write_user_bytes(ptr, &raw)
}

fn read_itimerval(ptr: usize) -> Option<ItimerVal> {
    let raw = read_user_bytes(ptr, size_of::<ItimerVal>())?;
    let mut value = ItimerVal {
        interval: TimeVal { sec: 0, usec: 0 },
        value: TimeVal { sec: 0, usec: 0 },
    };
    unsafe {
        core::ptr::copy_nonoverlapping(
            raw.as_ptr(),
            (&mut value as *mut ItimerVal).cast::<u8>(),
            raw.len(),
        );
    }
    Some(value)
}

fn supported_clock_id(clock_id: usize) -> bool {
    clock_id <= 9
}

fn sleep_supported_clock_id(clock_id: usize) -> bool {
    matches!(clock_id, 0 | 1 | 5 | 6 | 7)
}

fn time_namespace_offset_us(clock_id: usize) -> isize {
    let process = current_process();
    let inner = process.inner_exclusive_access();
    let offset_sec = match clock_id {
        1 | 4 | 6 => inner.time_namespace.monotonic_offset_sec,
        7 | 9 => inner.time_namespace.boottime_offset_sec,
        _ => 0,
    };
    offset_sec.saturating_mul(1_000_000)
}

fn namespaced_time_us(clock_id: usize) -> usize {
    let raw = get_time_us() as isize;
    raw.saturating_add(time_namespace_offset_us(clock_id)).max(0) as usize
}

fn raw_deadline_from_namespaced(clock_id: usize, deadline_us: usize) -> usize {
    let raw = (deadline_us as isize).saturating_sub(time_namespace_offset_us(clock_id));
    raw.max(0) as usize
}

fn timespec_user_writable(ts: *mut TimeSpec) -> bool {
    user_range_writable(ts as usize, size_of::<TimeSpec>())
}

fn has_unblocked_pending_signal() -> bool {
    let process = current_process();
    let inner = process.inner_exclusive_access();
    let mut bits = inner.signals.bits();
    while bits != 0 {
        let signal = bits.trailing_zeros() as usize;
        bits &= !(1u32 << signal);
        if signal == 0 {
            continue;
        }
        let sigset_mask = 1usize << (signal - 1);
        if signal == SIGKILL as usize || (inner.sigmask & sigset_mask) == 0 {
            return true;
        }
    }
    false
}

fn write_remaining_timespec(rem: *mut TimeSpec, deadline_us: usize) -> isize {
    if rem.is_null() {
        return 0;
    }
    let now = get_time_us();
    let remaining_us = deadline_us.saturating_sub(now);
    write_timespec(
        rem,
        TimeSpec {
            sec: remaining_us / 1_000_000,
            nsec: (remaining_us % 1_000_000) * 1_000,
        },
    )
}

/// exit syscall
///
/// exit the current task and run the next task in task list
pub fn sys_exit(exit_code: i32) -> ! {
    trace!(
        "kernel:pid[{}] sys_exit",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    crate::syscall::fs::release_process_file_locks(current_process().getpid() as i32);
    exit_current_and_run_next(exit_code & 0xff);
    panic!("Unreachable in sys_exit!");
}
/// yield syscall
pub fn sys_yield() -> isize {
    //trace!("kernel: sys_yield");
    suspend_current_and_run_next();
    0
}
/// getpid syscall
pub fn sys_getpid() -> isize {
    trace!(
        "kernel: sys_getpid pid:{}",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    current_task().unwrap().process.upgrade().unwrap().getpid() as isize
}
pub fn sys_getppid() -> isize {
    let proc = current_process();
    let inner = proc.inner_exclusive_access();
    if let Some(parent) = &inner.parent {
        if let Some(p) = parent.upgrade() {
            let pid = p.getpid();
            return if pid == 0 { 1 } else { pid as isize };
        }
    }
    1
}

/// setsid syscall.
pub fn sys_setsid() -> isize {
    let process = current_process();
    let pid = process.getpid();
    process.inner_exclusive_access().pgid = pid;
    pid as isize
}

pub fn sys_setpgid(pid: usize, pgid: usize) -> isize {
    let current = current_process();
    let current_pid = current.getpid();
    let target_pid = if pid == 0 { current_pid } else { pid };
    let new_pgid = if pgid == 0 { target_pid } else { pgid };
    let target = if target_pid == current_pid {
        current
    } else {
        let inner = current.inner_exclusive_access();
        let Some(child) = inner
            .children
            .iter()
            .find(|child| child.getpid() == target_pid)
            .cloned()
        else {
            return -1;
        };
        child
    };
    target.inner_exclusive_access().pgid = new_pgid;
    0
}

pub fn sys_getpgid(pid: usize) -> isize {
    let current = current_process();
    let target_pid = if pid == 0 { current.getpid() } else { pid };
    if target_pid == 1 {
        return 1;
    }
    if target_pid == current.getpid() {
        return current.inner_exclusive_access().pgid as isize;
    }
    if let Some(process) = pid2process(target_pid) {
        return process.inner_exclusive_access().pgid as isize;
    }
    -3
}

pub fn sys_getsid(pid: usize) -> isize {
    let current = current_process();
    let target_pid = if pid == 0 { current.getpid() } else { pid };
    if target_pid == 1 {
        return 1;
    }
    if target_pid == current.getpid() || pid2process(target_pid).is_some() {
        return sys_getpgid(target_pid);
    }
    -3
}

/// fork child process syscall
#[allow(dead_code)]
pub fn sys_fork() -> isize {
    trace!(
        "kernel:pid[{}] sys_fork",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    let current_process = current_process();
    let new_process = current_process.fork();
    let new_pid = new_process.getpid();
    // modify trap context of new_task, because it returns immediately after switching
    let new_process_inner = new_process.inner_exclusive_access();
    let task = new_process_inner.tasks[0].as_ref().unwrap();
    let trap_cx = task.inner_exclusive_access().get_trap_cx();
    // we do not have to move to next instruction since we have done it before
    // for child process, fork returns 0
    trap_cx.set_return_value(0);
    new_pid as isize
}

pub fn sys_clone(
    flags: usize,
    user_stack: usize,
    parent_tid: usize,
    tls: usize,
    child_tid: usize,
) -> isize {
    const CLONE_VM: usize = 0x0000_0100;
    const CLONE_THREAD: usize = 0x0001_0000;
    const CLONE_PARENT_SETTID: usize = 0x0010_0000;
    const CLONE_CHILD_SETTID: usize = 0x0100_0000;
    const CLONE_CHILD_CLEARTID: usize = 0x0020_0000;
    if (flags & (CLONE_VM | CLONE_THREAD)) == (CLONE_VM | CLONE_THREAD) {
        let current_task = current_task().unwrap();
        let process = current_task.process.upgrade().unwrap();
        let ustack_base = current_task
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .ustack_base;
        let new_task = Arc::new(TaskControlBlock::new(
            Arc::clone(&process),
            ustack_base,
            true,
        ));
        let new_tid = {
            let new_task_inner = new_task.inner_exclusive_access();
            new_task_inner.res.as_ref().unwrap().tid
        };
        let linux_tid = {
            let new_task_inner = new_task.inner_exclusive_access();
            new_task_inner.res.as_ref().unwrap().linux_tid
        };
        {
            let mut new_task_inner = new_task.inner_exclusive_access();
            if (flags & CLONE_CHILD_CLEARTID) != 0 {
                new_task_inner.clear_child_tid = child_tid;
            }
            let new_task_res = new_task_inner.res.as_ref().unwrap();
            let new_trap_cx = new_task_inner.get_trap_cx();
            *new_trap_cx = *current_trap_cx();
            new_trap_cx.set_return_value(0);
            if user_stack != 0 {
                new_trap_cx.set_sp(user_stack);
            }
            if tls != 0 {
                new_trap_cx.set_thread_pointer(tls);
            }
            new_trap_cx.set_kernel_sp(new_task.kstack.get_top());
            new_trap_cx.set_return_value(0);
            if (flags & CLONE_CHILD_SETTID) != 0 && child_tid != 0 {
                *translated_refmut(current_user_token(), child_tid as *mut i32) = linux_tid as i32;
            }
            let _ = new_task_res.tid;
        }
        if (flags & CLONE_PARENT_SETTID) != 0 && parent_tid != 0 {
            *translated_refmut(current_user_token(), parent_tid as *mut i32) = linux_tid as i32;
        }
        {
            let mut inner = process.inner_exclusive_access();
            while inner.tasks.len() <= new_tid {
                inner.tasks.push(None);
            }
            inner.tasks[new_tid] = Some(Arc::clone(&new_task));
        }
        add_task(new_task);
        return linux_tid as isize;
    }
    let current_process = current_process();
    let new_process = current_process.fork();
    let new_pid = new_process.getpid();
    let new_process_inner = new_process.inner_exclusive_access();
    let task = new_process_inner.tasks[0].as_ref().unwrap();
    let trap_cx = task.inner_exclusive_access().get_trap_cx();
    trap_cx.set_return_value(0);
    if user_stack != 0 {
        trap_cx.set_sp(user_stack);
    }
    new_pid as isize
}

/// membarrier syscall.
pub fn sys_membarrier(command: i32, flags: u32) -> isize {
    const MEMBARRIER_CMD_QUERY: i32 = 0;
    const MEMBARRIER_CMD_GLOBAL: i32 = 1 << 0;
    const MEMBARRIER_CMD_GLOBAL_EXPEDITED: i32 = 1 << 1;
    const MEMBARRIER_CMD_REGISTER_GLOBAL_EXPEDITED: i32 = 1 << 2;
    const MEMBARRIER_CMD_PRIVATE_EXPEDITED: i32 = 1 << 3;
    const MEMBARRIER_CMD_REGISTER_PRIVATE_EXPEDITED: i32 = 1 << 4;
    const EINVAL: isize = -22;
    const SUPPORTED: i32 = MEMBARRIER_CMD_GLOBAL
        | MEMBARRIER_CMD_GLOBAL_EXPEDITED
        | MEMBARRIER_CMD_REGISTER_GLOBAL_EXPEDITED
        | MEMBARRIER_CMD_PRIVATE_EXPEDITED
        | MEMBARRIER_CMD_REGISTER_PRIVATE_EXPEDITED;
    if flags != 0 {
        return EINVAL;
    }
    if command == MEMBARRIER_CMD_QUERY {
        return SUPPORTED as isize;
    }
    if (command & !SUPPORTED) != 0 || command == 0 {
        return EINVAL;
    }
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    0
}
/// exec syscall
pub fn sys_exec(path: *const u8, mut args: *const usize, mut envp: *const usize) -> isize {
    trace!(
        "kernel:pid[{}] sys_exec",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    if path.is_null() {
        return -14;
    }
    let token = current_user_token();
    if PageTable::from_token(token)
        .translate_va(VirtAddr::from(path as usize))
        .is_none()
    {
        return -14;
    }
    let raw_path = translated_str(token, path);
    let mut path = resolve_exec_path(raw_path.as_str());
    let mut args_vec: Vec<String> = Vec::new();
    if !args.is_null() {
        loop {
            let arg_str_ptr = *translated_ref(token, args);
            if arg_str_ptr == 0 {
                break;
            }
            args_vec.push(translated_str(token, arg_str_ptr as *const u8));
            unsafe {
                args = args.add(1);
            }
        }
    }
    if args_vec.is_empty() {
        let fallback = raw_path
            .rsplit('/')
            .next()
            .unwrap_or(raw_path.as_str())
            .to_string();
        args_vec.push(fallback);
    }
    let mut envs_vec: Vec<String> = Vec::new();
    if !envp.is_null() {
        loop {
            let env_str_ptr = *translated_ref(token, envp);
            if env_str_ptr == 0 {
                break;
            }
            envs_vec.push(translated_str(token, env_str_ptr as *const u8));
            unsafe {
                envp = envp.add(1);
            }
        }
    }
    let mut all_data = if let Some(data) = read_exec_file(path.as_str()) {
        data
    } else {
        let basename = raw_path.rsplit('/').next().unwrap_or(raw_path.as_str());
        let fallback = {
            let process = current_process();
            let inner = process.inner_exclusive_access();
            inner.exe_path.rsplit_once('/').map(|(parent, _)| {
                if parent.is_empty() {
                    format!("/{}", basename)
                } else {
                    format!("{}/{}", parent, basename)
                }
            })
        };
        let Some(fallback) = fallback else {
            return -2;
        };
        let Some(data) = read_exec_file(fallback.as_str()) else {
            return -2;
        };
        path = fallback;
        data
    };
    if all_data.is_empty() {
        return -8;
    }
    if all_data.len() >= 2 && &all_data[..2] == b"#!" {
        let Some(line_end) = all_data.iter().position(|byte| *byte == b'\n') else {
            return -1;
        };
        let line = core::str::from_utf8(&all_data[2..line_end])
            .unwrap_or("")
            .trim();
        let mut parts = line.split_whitespace();
        let Some(interpreter) = parts.next().map(|part| part.to_string()) else {
            return -1;
        };
        let interp_args: Vec<String> = parts.map(|arg| arg.to_string()).collect();
        let old_path = path.clone();
        let old_args = args_vec;
        path = resolve_interpreter_path(interpreter.as_str(), old_path.as_str());
        let Some(interp_data) = read_exec_file(path.as_str()) else {
            return -2;
        };
        all_data = interp_data;
        if all_data.len() < 4 || &all_data[..4] != b"\x7fELF" {
            return -8;
        }
        args_vec = Vec::new();
        // Match Linux `binfmt_script`: keep the un-resolved `#!` interpreter
        // path as `argv[0]` so multi-call binaries like BusyBox (`/bin/sh ->
        // busybox`) dispatch the right applet.
        args_vec.push(interpreter);
        for arg in interp_args {
            args_vec.push(arg);
        }
        args_vec.push(old_path);
        for arg in old_args.into_iter().skip(1) {
            args_vec.push(arg);
        }
    } else if all_data.len() < 4 || &all_data[..4] != b"\x7fELF" {
        return -8;
    }
    let loaded = match crate::task::elf_loader::load_elf_from_bytes(path.as_str(), all_data) {
        Ok(loaded) => loaded,
        Err(err) => return err.to_errno(),
    };
    let process = current_process();
    let envs = if envs_vec.is_empty() {
        None
    } else {
        Some(envs_vec)
    };
    if let Err(err) = process.try_exec(&loaded, args_vec, envs, path) {
        return err.to_errno();
    }
    // Linux ELF entry receives argc/argv on the user stack. Keep a0 zero so
    // glibc does not treat argc as the rtld_fini callback at process exit.
    0
}

/// waitpid syscall
///
/// Return `-1` if there is no matching child.
/// Otherwise block until the matching child becomes zombie, then reap it.
pub fn sys_waitpid(pid: isize, exit_code_ptr: *mut i32, options: usize) -> isize {
    const WNOHANG: usize = 1;
    loop {
        let process = current_process();
        let mut inner = process.inner_exclusive_access();
        let current_pgid = inner.pgid;
        let zombie_idx = inner
            .children
            .iter()
            .enumerate()
            .find(|(_, child)| {
                waitpid_child_matches(pid, current_pgid, child)
                    && child.inner_exclusive_access().is_zombie
            })
            .map(|(idx, _)| idx);
        if let Some(idx) = zombie_idx {
            let child = inner.children.remove(idx);
            let found_pid = child.getpid();
            let mut child_inner = child.inner_exclusive_access();
            let exit_code = child_inner.exit_code;
            child_inner.parent = None;
            drop(child_inner);
            let token = inner.memory_set.token();
            drop(inner);
            if !exit_code_ptr.is_null() {
                *translated_refmut(token, exit_code_ptr) = wait_status_from_exit_code(exit_code);
            }
            return found_pid as isize;
        }
        let has_match = inner
            .children
            .iter()
            .any(|child| waitpid_child_matches(pid, current_pgid, child));
        if !has_match {
            return -10;
        }
        if (options & WNOHANG) != 0 {
            return 0;
        }
        drop(inner);
        block_current_and_run_next();
    }
}

fn waitpid_child_matches(pid: isize, current_pgid: usize, child: &Arc<ProcessControlBlock>) -> bool {
    match pid {
        -1 => true,
        0 => child.inner_exclusive_access().pgid == current_pgid,
        pid if pid < -1 => child.inner_exclusive_access().pgid == (-pid) as usize,
        pid => child.getpid() == pid as usize,
    }
}

fn signal_has_core_dump(signal: i32) -> bool {
    matches!(signal, 3 | 4 | 5 | 6 | 7 | 8 | 11 | 24 | 25 | 31)
}

fn wait_status_from_exit_code(exit_code: i32) -> i32 {
    if exit_code < 0 {
        let signal = -exit_code;
        signal
            | if signal_has_core_dump(signal) {
                0x80
            } else {
                0
            }
    } else {
        (exit_code & 0xff) << 8
    }
}

fn send_signal_to_process(pid: usize, signal: u32) -> isize {
    if signal == 0 {
        return if pid2process(pid).is_some() { 0 } else { -3 };
    }
    if matches!(signal, 17 | 18 | 19 | 20 | 21 | 22 | 23 | 28) {
        return if pid2process(pid).is_some() { 0 } else { -3 };
    }
    let Some(flag) = SignalFlags::from_signal(signal) else {
        return -22;
    };
    if let Some(process) = pid2process(pid) {
        let mut inner = process.inner_exclusive_access();
        inner.signals |= flag;
        for task in inner.tasks.iter().flatten() {
            let mut task_inner = task.inner_exclusive_access();
            if task_inner.task_status == TaskStatus::Blocked {
                task_inner.task_status = TaskStatus::Ready;
                drop(task_inner);
                add_task(Arc::clone(task));
            }
        }
        0
    } else {
        -3
    }
}

fn send_signal_to_process_group(pgid: usize, signal: u32) -> isize {
    let mut found = false;
    for process in all_processes() {
        if process.getpid() == IDLE_PID || process.inner_exclusive_access().pgid != pgid {
            continue;
        }
        found = true;
        if signal != 0 {
            let _ = send_signal_to_process(process.getpid(), signal);
        }
    }
    if found {
        0
    } else {
        -3
    }
}

/// kill syscall
pub fn sys_kill(pid: isize, signal: u32) -> isize {
    trace!(
        "kernel:pid[{}] sys_kill",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    if pid > 0 {
        send_signal_to_process(pid as usize, signal)
    } else if pid == 0 {
        let pgid = current_process().inner_exclusive_access().pgid;
        send_signal_to_process_group(pgid, signal)
    } else if pid == -1 {
        let mut found = false;
        for process in all_processes() {
            let target_pid = process.getpid();
            if target_pid == IDLE_PID || target_pid == current_process().getpid() {
                continue;
            }
            found = true;
            if signal != 0 {
                let _ = send_signal_to_process(target_pid, signal);
            }
        }
        if found {
            0
        } else {
            -3
        }
    } else {
        send_signal_to_process_group((-pid) as usize, signal)
    }
}

/// tkill syscall
pub fn sys_tkill(tid: usize, signal: u32) -> isize {
    let target = if tid == 0 {
        current_process().getpid()
    } else {
        tid
    };
    send_signal_to_process(target, signal)
}

/// tgkill syscall
pub fn sys_tgkill(tgid: usize, tid: usize, signal: u32) -> isize {
    let current_pid = current_process().getpid();
    let target = if tid == 0 { current_pid } else { tid };
    if tgid != 0 && tgid != current_pid && tgid != target {
        return -3;
    }
    send_signal_to_process(target, signal)
}

/// get_time syscall
///
/// YOUR JOB: get time with second and microsecond
/// HINT: You might reimplement it with virtual memory management.
/// HINT: What if [`TimeVal`] is splitted by two pages ?
pub fn sys_get_time(_ts: *mut TimeVal, _tz: usize) -> isize {
    if _ts.is_null() {
        return -1;
    }
    let us = get_time_us();
    let tv = TimeVal {
        sec: us / 1_000_000,
        usec: us % 1_000_000,
    };
    let mut raw = [0u8; size_of::<TimeVal>()];
    unsafe {
        core::ptr::copy_nonoverlapping(
            (&tv as *const TimeVal).cast::<u8>(),
            raw.as_mut_ptr(),
            raw.len(),
        );
    }
    let token = current_user_token();
    let user_buf = translated_writable_byte_buffer(token, _ts as *mut u8, raw.len());
    let mut pos = 0usize;
    for slice in user_buf.iter() {
        if pos >= raw.len() {
            break;
        }
        let n = (raw.len() - pos).min(slice.len());
        unsafe {
            core::ptr::copy_nonoverlapping(raw[pos..].as_ptr(), slice.as_ptr() as *mut u8, n)
        };
        pos += n;
    }
    0
}

/// clock_gettime syscall.
pub fn sys_clock_gettime(clock_id: usize, ts: *mut TimeSpec) -> isize {
    if ts.is_null() {
        return -14;
    }
    if !supported_clock_id(clock_id) {
        return -22;
    }
    if !timespec_user_writable(ts) {
        return -14;
    }
    let us = namespaced_time_us(clock_id);
    let tv = TimeSpec {
        sec: us / 1_000_000,
        nsec: (us % 1_000_000) * 1_000,
    };
    write_timespec(ts, tv)
}

/// clock_getres syscall.
pub fn sys_clock_getres(clock_id: usize, ts: *mut TimeSpec) -> isize {
    if !supported_clock_id(clock_id) {
        return -22;
    }
    if ts.is_null() {
        return 0;
    }
    write_timespec(ts, TimeSpec { sec: 0, nsec: 1000 })
}

fn remaining_alarm_seconds(deadline: Option<usize>, now: usize) -> usize {
    let Some(deadline) = deadline else {
        return 0;
    };
    if deadline <= now {
        0
    } else {
        (deadline - now + 500_000) / 1_000_000
    }
}

/// setitimer syscall.
pub fn sys_setitimer(which: usize, new_value: usize, old_value: usize) -> isize {
    const ITIMER_REAL: usize = 0;
    if which != ITIMER_REAL {
        return -22;
    }
    let now = get_time_us();
    let process = current_process();
    let old_deadline = process.inner_exclusive_access().alarm_deadline_us;
    if old_value != 0 {
        let remaining = remaining_alarm_seconds(old_deadline, now);
        let old = ItimerVal {
            interval: TimeVal { sec: 0, usec: 0 },
            value: TimeVal {
                sec: remaining,
                usec: 0,
            },
        };
        let ret = write_itimerval(old_value, old);
        if ret < 0 {
            return ret;
        }
    }
    if new_value != 0 {
        let Some(new_timer) = read_itimerval(new_value) else {
            return -14;
        };
        let mut inner = process.inner_exclusive_access();
        if new_timer.value.sec == 0 && new_timer.value.usec == 0 {
            inner.alarm_deadline_us = None;
        } else {
            let delay = new_timer
                .value
                .sec
                .saturating_mul(1_000_000)
                .saturating_add(new_timer.value.usec);
            inner.alarm_deadline_us = Some(now.saturating_add(delay));
        }
    }
    0
}

/// mmap syscall
fn shared_mmap_frames(
    path: &str,
    file_data: &[u8],
    offset: usize,
    len: usize,
) -> Option<Vec<Arc<FrameTracker>>> {
    if offset & (PAGE_SIZE - 1) != 0 {
        return None;
    }
    let page_count = (len + PAGE_SIZE - 1) / PAGE_SIZE;
    let mut frames = Vec::new();
    let mut cache = SHARED_MMAP_PAGES.exclusive_access();
    for page_idx in 0..page_count {
        let file_page = offset / PAGE_SIZE + page_idx;
        let key = (path.to_string(), file_page);
        if let Some(frame) = cache.get(&key) {
            frames.push(Arc::clone(frame));
            continue;
        }
        let frame = Arc::new(frame_alloc()?);
        let page = frame.ppn.get_bytes_array();
        let data_start = offset + page_idx * PAGE_SIZE;
        let copy_len = file_data.len().saturating_sub(data_start).min(PAGE_SIZE);
        if copy_len > 0 {
            page[..copy_len].copy_from_slice(&file_data[data_start..data_start + copy_len]);
        }
        cache.insert(key, Arc::clone(&frame));
        frames.push(frame);
    }
    Some(frames)
}

pub fn sys_mmap(
    _start: usize,
    _len: usize,
    _port: usize,
    _flags: usize,
    fd: usize,
    _off: usize,
) -> isize {
    const MAP_SHARED: usize = 0x01;
    const MAP_FIXED: usize = 0x10;
    const MAP_ANONYMOUS: usize = 0x20;
    const MAP_FIXED_NOREPLACE: usize = 0x100000;
    const MAX_MMAP_ALLOC: usize = 32 * 1024 * 1024;
    if _len == 0 {
        return -1;
    }
    if _len > MAX_MMAP_ALLOC {
        return -12;
    }
    let Some(map_len) = _len
        .checked_add(PAGE_SIZE - 1)
        .map(|len| len & !(PAGE_SIZE - 1))
    else {
        return -12;
    };
    let mut perm = MapPermission::U;
    if (_port & 0x1) != 0 {
        perm |= MapPermission::R;
    }
    if (_port & 0x2) != 0 {
        perm |= MapPermission::W;
    }
    if (_port & 0x4) != 0 {
        perm |= MapPermission::X;
    }
    let process = current_process();
    let mut mapped_file = None;
    let mut mapped_path = None;
    let mut device_frames = None;
    let file_data = {
        let inner = process.inner_exclusive_access();
        if (_flags & MAP_ANONYMOUS) != 0 || fd == usize::MAX {
            None
        } else if fd < inner.fd_table.len() {
            let Some(f) = inner.fd_table[fd].as_ref() else {
                return -9;
            };
            if !f.readable() {
                None
            } else if (_flags & MAP_SHARED) != 0 {
                if let Some(frames) = f.mmap_frames(_off, map_len / PAGE_SIZE) {
                    if (_port & 0x2) != 0 && !f.writable() {
                        return -13;
                    }
                    device_frames = Some(frames);
                    None
                } else {
                    if f.writable() {
                        mapped_path = f.path();
                        mapped_file = Some(f.clone());
                    }
                    Some(f.snapshot_arc())
                }
            } else {
                Some(f.snapshot_arc())
            }
        } else {
            None
        }
    };
    let (start, end) = {
        let mut inner = process.inner_exclusive_access();
        let fixed = (_flags & (MAP_FIXED | MAP_FIXED_NOREPLACE)) != 0;
        let start = if fixed {
            _start & !(PAGE_SIZE - 1)
        } else {
            loop {
                let Some(base) = inner
                    .next_mmap
                    .checked_add(PAGE_SIZE - 1)
                    .map(|addr| addr & !(PAGE_SIZE - 1))
                else {
                    return -12;
                };
                let Some(candidate_end) = base.checked_add(map_len) else {
                    return -12;
                };
                if let Some((reserved_start, reserved_end)) =
                    crate::arch::paging::reserved_user_va_range()
                {
                    if base < reserved_end && candidate_end > reserved_start {
                        inner.next_mmap = reserved_end;
                        continue;
                    }
                }
                inner.next_mmap = candidate_end;
                if !inner
                    .memory_set
                    .range_overlaps(VirtAddr::from(base), VirtAddr::from(candidate_end))
                {
                    break base;
                }
            }
        };
        let Some(end) = start.checked_add(map_len) else {
            return -12;
        };
        if crate::arch::paging::overlaps_reserved_kernel_va(start, end) {
            return -12;
        }
        if fixed
            && (_flags & MAP_FIXED_NOREPLACE) != 0
            && inner
                .memory_set
                .range_overlaps(VirtAddr::from(start), VirtAddr::from(end))
        {
            return -17;
        }
        if fixed && (_flags & MAP_FIXED_NOREPLACE) == 0 {
            inner
                .memory_set
                .remove_overlapping_area(VirtAddr::from(start), VirtAddr::from(end));
        }
        (start, end)
    };
    let shared = (_flags & MAP_SHARED) != 0;
    let shared_frames = if device_frames.is_some() {
        None
    } else if shared {
        match (mapped_path.as_ref(), file_data.as_ref()) {
            (Some(path), Some(data)) => shared_mmap_frames(path, data, _off, end - start),
            _ => None,
        }
    } else {
        None
    };
    {
        let mut inner = process.inner_exclusive_access();
        if let Some(frames) = device_frames.as_ref().or(shared_frames.as_ref()) {
            if !inner.memory_set.insert_shared_frames_area(
                VirtAddr::from(start),
                VirtAddr::from(end),
                perm,
                frames,
            ) {
                return -12;
            }
        } else if file_data.is_none() && (_flags & MAP_ANONYMOUS) != 0 && !shared {
            inner.memory_set.insert_lazy_mmap_area(
                VirtAddr::from(start),
                VirtAddr::from(end),
                perm,
            );
        } else {
            inner.memory_set.insert_mmap_area_with_shared(
                VirtAddr::from(start),
                VirtAddr::from(end),
                perm,
                shared,
            );
        }
        if let Some(file) = mapped_file {
            inner.mmap_files.push(MmapFileRegion {
                start,
                len: _len,
                offset: _off,
                file,
            });
        }
    }
    if device_frames.is_none() && shared_frames.is_none() {
        if let Some(data) = file_data {
            let token = current_user_token();
            let user_buf = translated_byte_buffer(token, start as *mut u8, map_len);
            let mut pos = 0usize;
            for slice in user_buf.iter() {
                if pos >= map_len {
                    break;
                }
                let remaining = map_len - pos;
                let n = remaining.min(slice.len());
                let data_pos = _off + pos;
                let filled = (data.len().saturating_sub(data_pos)).min(n);
                if filled > 0 {
                    unsafe {
                        core::ptr::copy_nonoverlapping(
                            data[data_pos..data_pos + filled].as_ptr(),
                            slice.as_ptr() as *mut u8,
                            filled,
                        );
                    }
                }
                if filled < n {
                    unsafe {
                        core::ptr::write_bytes(
                            (slice.as_ptr() as *mut u8).add(filled),
                            0,
                            n - filled,
                        );
                    }
                }
                pos += n;
            }
            if perm.contains(MapPermission::X) {
                let mut exec_slices = user_buf;
                crate::arch::patch_user_exec_pages(&mut exec_slices);
            }
        }
    }
    start as isize
}

fn writeback_shared_mmap(start: usize, len: usize) {
    let process = current_process();
    let token = current_user_token();
    let records = {
        let mut inner = process.inner_exclusive_access();
        let mut records = Vec::new();
        let end = start.saturating_add(len);
        let mut idx = 0usize;
        while idx < inner.mmap_files.len() {
            let record = &inner.mmap_files[idx];
            let record_end = record.start.saturating_add(record.len);
            if start < record_end && end > record.start {
                records.push(inner.mmap_files.remove(idx));
            } else {
                idx += 1;
            }
        }
        records
    };
    for record in records {
        let flush_start = start.max(record.start);
        let flush_end = start
            .saturating_add(len)
            .min(record.start.saturating_add(record.len));
        if flush_end <= flush_start {
            continue;
        }
        let file_offset = record.offset + (flush_start - record.start);
        let flush_len = flush_end - flush_start;
        let old_offset = record.file.seek(0, 1);
        if record.file.seek(file_offset as isize, 0).is_none() {
            continue;
        }
        let user_buf = translated_byte_buffer(token, flush_start as *mut u8, flush_len);
        let _ = record.file.write(UserBuffer::new(user_buf));
        if let Some(old_offset) = old_offset {
            let _ = record.file.seek(old_offset as isize, 0);
        }
    }
}

/// mprotect syscall
pub fn sys_mprotect(_start: usize, _len: usize, _prot: usize) -> isize {
    if _start & 0xfff != 0 || _len == 0 {
        return -1;
    }
    let Some(end) = _start
        .checked_add(_len)
        .and_then(|v| v.checked_add(0xfff))
        .map(|v| v & !0xfff)
    else {
        return -12;
    };
    if crate::arch::paging::overlaps_reserved_kernel_va(_start, end) {
        return -12;
    }
    let mut perm = MapPermission::U;
    if (_prot & 0x1) != 0 {
        perm |= MapPermission::R;
    }
    if (_prot & 0x2) != 0 {
        perm |= MapPermission::W;
    }
    if (_prot & 0x4) != 0 {
        perm |= MapPermission::X;
    }
    current_process()
        .inner_exclusive_access()
        .memory_set
        .add_permissions(VirtAddr::from(_start), VirtAddr::from(end), perm);
    if (_prot & 0x4) != 0 {
        crate::arch::sync_exec_code();
    }
    0
}

/// Standard Linux RISC-V `riscv_flush_icache(2)` syscall (nr 259).
///
/// Synchronizes instruction and data streams for self-modifying code / JIT
/// compilers (such as TinyCC `-run` and libgcc `__clear_cache`). Returns
/// `-ENOSYS` on non-RISC-V architectures.
pub fn sys_riscv_flush_icache(_start: usize, _end: usize, flags: usize) -> isize {
    #[cfg(target_arch = "riscv64")]
    {
        const SYS_RISCV_FLUSH_ICACHE_LOCAL: usize = 1;
        const EINVAL: isize = -22;
        if (flags & !SYS_RISCV_FLUSH_ICACHE_LOCAL) != 0 {
            return EINVAL;
        }
        // SAFETY: `fence.i` is a valid RISC-V Zifencei instruction in S-mode
        // that orders prior stores to instruction memory before subsequent
        // instruction fetches on this hart (kernel runs single-hart).
        unsafe {
            core::arch::asm!("fence.i", options(nomem, nostack));
        }
        0
    }
    #[cfg(not(target_arch = "riscv64"))]
    {
        let _ = flags;
        -38
    }
}

/// munmap syscall
///
/// YOUR JOB: Implement munmap.
pub fn sys_munmap(_start: usize, _len: usize) -> isize {
    if _start & 0xfff != 0 || _len == 0 {
        return -1;
    }
    let Some(end) = _start
        .checked_add(_len)
        .and_then(|v| v.checked_add(0xfff))
        .map(|v| v & !0xfff)
    else {
        return -22;
    };
    if crate::arch::paging::overlaps_reserved_kernel_va(_start, end) {
        return -22;
    }
    writeback_shared_mmap(_start, _len);
    let process = current_process();
    process
        .inner_exclusive_access()
        .memory_set
        .remove_area_with_start_vpn(VirtAddr::from(_start).floor());
    0
}

/// Linux `brk`-like syscall used by the competition tests.
pub fn sys_sbrk(addr: usize) -> isize {
    const MAX_HEAP_SIZE: usize = 32 * 1024 * 1024;
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let old_brk = inner.program_brk;
    let heap_bottom = inner.heap_bottom;
    if addr == 0 {
        return old_brk as isize;
    }
    let new_brk = addr;
    if new_brk < heap_bottom {
        return -1;
    }
    if new_brk.saturating_sub(heap_bottom) > MAX_HEAP_SIZE {
        return old_brk as isize;
    }
    if new_brk == old_brk {
        return old_brk as isize;
    }
    if new_brk > old_brk {
        if !inner.memory_set.extend_brk_lazy(
            VirtAddr::from(heap_bottom),
            VirtAddr::from(old_brk),
            VirtAddr::from(new_brk),
        ) {
            return old_brk as isize;
        }
        inner.program_brk = new_brk;
        new_brk as isize
    } else {
        let old_end = VirtAddr::from(old_brk).ceil();
        let new_end = VirtAddr::from(new_brk).ceil();
        if new_end < old_end {
            inner
                .memory_set
                .remove_overlapping_area(new_end.into(), old_end.into());
        }
        inner.program_brk = new_brk;
        new_brk as isize
    }
}

/// Spawn a child process directly from `path` using the shared ELF loader.
///
/// Validates the user path, executable ELF, and any required `PT_INTERP`
/// before allocating a child PCB or scheduling a task, and builds the child's
/// address space directly without cloning the parent's user memory.
pub fn sys_spawn(path_ptr: *const u8) -> isize {
    if path_ptr.is_null() {
        return -14;
    }
    let token = current_user_token();
    if PageTable::from_token(token)
        .translate_va(VirtAddr::from(path_ptr as usize))
        .is_none()
    {
        return -14;
    }
    let raw_path = translated_str(token, path_ptr);
    if raw_path.is_empty() {
        return -2;
    }
    let path = resolve_exec_path(raw_path.as_str());
    let loaded = match crate::task::elf_loader::load_elf_from_path(path.as_str()) {
        Ok(loaded) => loaded,
        Err(err) => return err.to_errno(),
    };
    let current = current_process();
    let child = match current.try_spawn_child(&loaded, alloc::vec![path.clone()], path) {
        Ok(child) => child,
        Err(err) => return err.to_errno(),
    };
    child.getpid() as isize
}

const ID_KEEP: u32 = u32::MAX;

/// getuid syscall
pub fn sys_getuid() -> isize {
    current_process().inner_exclusive_access().uid as isize
}

/// geteuid syscall
pub fn sys_geteuid() -> isize {
    current_process().inner_exclusive_access().euid as isize
}

/// getgid syscall
pub fn sys_getgid() -> isize {
    current_process().inner_exclusive_access().gid as isize
}

/// getegid syscall
pub fn sys_getegid() -> isize {
    current_process().inner_exclusive_access().egid as isize
}

/// setuid syscall
pub fn sys_setuid(uid: u32) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    inner.uid = uid;
    inner.euid = uid;
    inner.suid = uid;
    0
}

/// setgid syscall
pub fn sys_setgid(gid: u32) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    inner.gid = gid;
    inner.egid = gid;
    inner.sgid = gid;
    0
}

/// setreuid syscall
pub fn sys_setreuid(ruid: u32, euid: u32) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if ruid != ID_KEEP {
        inner.uid = ruid;
    }
    if euid != ID_KEEP {
        inner.euid = euid;
    }
    if ruid != ID_KEEP || euid != ID_KEEP {
        inner.suid = inner.euid;
    }
    0
}

/// setregid syscall
pub fn sys_setregid(rgid: u32, egid: u32) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if rgid != ID_KEEP {
        inner.gid = rgid;
    }
    if egid != ID_KEEP {
        inner.egid = egid;
    }
    if rgid != ID_KEEP || egid != ID_KEEP {
        inner.sgid = inner.egid;
    }
    0
}

/// setresuid syscall
pub fn sys_setresuid(ruid: u32, euid: u32, suid: u32) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if ruid != ID_KEEP {
        inner.uid = ruid;
    }
    if euid != ID_KEEP {
        inner.euid = euid;
    }
    if suid != ID_KEEP {
        inner.suid = suid;
    }
    0
}

/// setresgid syscall
pub fn sys_setresgid(rgid: u32, egid: u32, sgid: u32) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if rgid != ID_KEEP {
        inner.gid = rgid;
    }
    if egid != ID_KEEP {
        inner.egid = egid;
    }
    if sgid != ID_KEEP {
        inner.sgid = sgid;
    }
    0
}

/// getresuid syscall
pub fn sys_getresuid(ruid: *mut u32, euid: *mut u32, suid: *mut u32) -> isize {
    if ruid.is_null() || euid.is_null() || suid.is_null() {
        return -1;
    }
    let token = current_user_token();
    let (uid, euid_val, suid_val) = {
        let process = current_process();
        let inner = process.inner_exclusive_access();
        (inner.uid, inner.euid, inner.suid)
    };
    *translated_refmut(token, ruid) = uid;
    *translated_refmut(token, euid) = euid_val;
    *translated_refmut(token, suid) = suid_val;
    0
}

/// getresgid syscall
pub fn sys_getresgid(rgid: *mut u32, egid: *mut u32, sgid: *mut u32) -> isize {
    if rgid.is_null() || egid.is_null() || sgid.is_null() {
        return -1;
    }
    let token = current_user_token();
    let (gid, egid_val, sgid_val) = {
        let process = current_process();
        let inner = process.inner_exclusive_access();
        (inner.gid, inner.egid, inner.sgid)
    };
    *translated_refmut(token, rgid) = gid;
    *translated_refmut(token, egid) = egid_val;
    *translated_refmut(token, sgid) = sgid_val;
    0
}

/// prlimit64 syscall
pub fn sys_prlimit64(_pid: usize, _resource: usize, _new_limit: usize, old_limit: usize) -> isize {
    const RLIMIT_STACK: usize = 3;
    const RLIMIT_NOFILE: usize = 7;
    let process = current_process();
    if old_limit != 0 {
        let cur = match _resource {
            RLIMIT_STACK => 8 * 1024 * 1024,
            RLIMIT_NOFILE => process.inner_exclusive_access().fd_limit,
            _ => usize::MAX,
        };
        let token = current_user_token();
        *translated_refmut(token, old_limit as *mut RLimit) = RLimit {
            cur,
            max: if _resource == RLIMIT_NOFILE {
                cur
            } else {
                usize::MAX
            },
        };
    }
    if _new_limit != 0 && _resource == RLIMIT_NOFILE {
        let token = current_user_token();
        let limit = translated_ref(token, _new_limit as *const RLimit);
        process.inner_exclusive_access().fd_limit = limit.cur.min(MAX_FD);
    }
    0
}

/// getrandom syscall
pub fn sys_getrandom(buf: *mut u8, len: usize, _flags: usize) -> isize {
    if buf.is_null() {
        return -1;
    }
    let token = current_user_token();
    let user_buf = translated_writable_byte_buffer(token, buf, len);
    let mut seed = get_time_us() as u8;
    for slice in user_buf {
        for byte in slice.iter_mut() {
            seed = seed.wrapping_mul(37).wrapping_add(17);
            *byte = seed;
        }
    }
    len as isize
}

/// syslog/klogctl syscall.
pub fn sys_syslog(_typ: usize, buf: *mut u8, len: usize) -> isize {
    if !buf.is_null() && len > 0 {
        let token = current_user_token();
        let user_buf = translated_writable_byte_buffer(token, buf, len);
        if let Some(slice) = user_buf.first() {
            unsafe { (slice.as_ptr() as *mut u8).write(0) };
        }
    }
    0
}

/// sysinfo syscall.
pub fn sys_sysinfo(info: *mut SysInfo) -> isize {
    if info.is_null() {
        return -1;
    }
    let sysinfo = SysInfo {
        uptime: (get_time_us() / 1_000_000) as isize,
        loads: [0; 3],
        totalram: 1024 * 1024 * 1024,
        freeram: 512 * 1024 * 1024,
        sharedram: 0,
        bufferram: 0,
        totalswap: 0,
        freeswap: 0,
        procs: 1,
        pad: 0,
        totalhigh: 0,
        freehigh: 0,
        mem_unit: 1,
        _f: [],
    };
    let token = current_user_token();
    *translated_refmut(token, info) = sysinfo;
    0
}

/// set_robust_list syscall.
pub fn sys_set_robust_list(head: usize, _len: usize) -> isize {
    current_process().inner_exclusive_access().robust_list = head;
    0
}

/// rt_sigaction syscall.
pub fn sys_rt_sigaction(signum: usize, act: usize, oldact: usize, sigsetsize: usize) -> isize {
    if signum == 0 || signum >= 65 || sigsetsize != size_of::<usize>() {
        return -1;
    }
    let token = current_user_token();
    let process = current_process();
    if oldact != 0 {
        let old = process.inner_exclusive_access().sigactions[signum];
        for (idx, value) in old.iter().enumerate() {
            *translated_refmut(token, (oldact + idx * size_of::<usize>()) as *mut usize) = *value;
        }
    }
    if act != 0 {
        if signum == SIGKILL as usize || signum == SIGSTOP {
            return -22;
        }
        let mut new_action = [0usize; 4];
        for (idx, slot) in new_action.iter_mut().enumerate() {
            *slot = *translated_ref(token, (act + idx * size_of::<usize>()) as *const usize);
        }
        process.inner_exclusive_access().sigactions[signum] = new_action;
    }
    0
}

/// rt_sigprocmask syscall.
pub fn sys_rt_sigprocmask(how: usize, set: usize, oldset: usize, sigsetsize: usize) -> isize {
    if sigsetsize != size_of::<usize>() {
        return -1;
    }
    const SIG_BLOCK: usize = 0;
    const SIG_UNBLOCK: usize = 1;
    const SIG_SETMASK: usize = 2;
    let token = current_user_token();
    let process = current_process();
    if oldset != 0 {
        let old_mask = process.inner_exclusive_access().sigmask;
        *translated_refmut(token, oldset as *mut usize) = old_mask;
    }
    if set != 0 {
        let new_mask = *translated_ref(token, set as *const usize) & !UNBLOCKABLE_SIGNAL_MASK;
        let mut inner = process.inner_exclusive_access();
        match how {
            SIG_BLOCK => inner.sigmask |= new_mask,
            SIG_UNBLOCK => inner.sigmask &= !new_mask,
            SIG_SETMASK => inner.sigmask = new_mask,
            _ => return -1,
        }
        inner.sigmask &= !UNBLOCKABLE_SIGNAL_MASK;
    }
    0
}

/// rt_sigsuspend syscall.
pub fn sys_rt_sigsuspend(mask: usize, sigsetsize: usize) -> isize {
    const EINTR: isize = -4;
    if sigsetsize != size_of::<usize>() || mask == 0 {
        return -1;
    }
    let token = current_user_token();
    let new_mask = *translated_ref(token, mask as *const usize);
    let process = current_process();
    let old_mask = {
        let mut inner = process.inner_exclusive_access();
        let old_mask = inner.sigmask;
        inner.sigmask = new_mask & !UNBLOCKABLE_SIGNAL_MASK;
        old_mask
    };
    loop {
        {
            let mut inner = process.inner_exclusive_access();
            let mut bits = inner.signals.bits();
            while bits != 0 {
                let signal = bits.trailing_zeros() as usize;
                let signal_flag = 1u32 << signal;
                bits &= !signal_flag;
                if signal == 0 {
                    continue;
                }
                let sigset_mask = 1usize << (signal - 1);
                if signal != SIGKILL as usize && (inner.sigmask & sigset_mask) != 0 {
                    continue;
                }
                if signal == SIGKILL as usize {
                    inner.sigmask = old_mask & !UNBLOCKABLE_SIGNAL_MASK;
                    return EINTR;
                }
                inner
                    .signals
                    .remove(SignalFlags::from_bits_truncate(signal_flag));
                inner.sigmask = old_mask;
                return EINTR;
            }
        }
        suspend_current_and_run_next();
    }
}

/// rt_sigtimedwait syscall.
///
/// Minimal signal-wait support for libc-test's runner: it blocks on SIGCHLD
/// after spawning a child and expects this call to return SIGCHLD once a child
/// exits. Other signals are treated as unavailable.
pub fn sys_rt_sigtimedwait(set: usize, _info: usize, timeout: usize, sigsetsize: usize) -> isize {
    const SIGCHLD: usize = 17;
    const EAGAIN: isize = -11;
    if sigsetsize != size_of::<usize>() || set == 0 {
        return -1;
    }
    let token = current_user_token();
    let mask = *translated_ref(token, set as *const usize);
    if (mask & (1usize << (SIGCHLD - 1))) == 0 {
        return EAGAIN;
    }
    let deadline = if timeout == 0 {
        None
    } else {
        let ts = translated_ref(token, timeout as *const TimeSpec);
        Some(get_time_us() + ts.sec.saturating_mul(1_000_000) + ts.nsec / 1_000)
    };
    loop {
        {
            let process = current_process();
            let inner = process.inner_exclusive_access();
            if inner
                .children
                .iter()
                .any(|child| child.inner_exclusive_access().is_zombie)
            {
                return SIGCHLD as isize;
            }
        }
        if let Some(deadline) = deadline {
            if get_time_us() >= deadline {
                return EAGAIN;
            }
        }
        suspend_current_and_run_next();
    }
}

/// rt_sigreturn syscall.
pub fn sys_rt_sigreturn() -> isize {
    let task = current_task().unwrap();
    let mut task_inner = task.inner_exclusive_access();
    let Some(saved_cx) = task_inner.signal_trap_cx.take() else {
        return -22;
    };
    let ret = saved_cx.return_value();
    *task_inner.get_trap_cx() = saved_cx;
    ret
}

fn do_nanosleep_until(deadline_us: usize, rem: *mut TimeSpec) -> isize {
    while get_time_us() < deadline_us {
        if has_unblocked_pending_signal() {
            let ret = write_remaining_timespec(rem, deadline_us);
            return if ret < 0 { ret } else { -4 };
        }
        suspend_current_and_run_next();
    }
    0
}

/// nanosleep syscall.
pub fn sys_nanosleep(req: *const usize, rem: *mut usize) -> isize {
    let req = match read_timespec(req as *const TimeSpec) {
        Ok(req) => req,
        Err(errno) => return errno,
    };
    if req.nsec >= 1_000_000_000 {
        return -22;
    }
    let sleep_us = req
        .sec
        .saturating_mul(1_000_000)
        .saturating_add((req.nsec + 999) / 1000);
    let deadline_us = get_time_us().saturating_add(sleep_us);
    do_nanosleep_until(deadline_us, rem as *mut TimeSpec)
}

/// clock_nanosleep syscall.
pub fn sys_clock_nanosleep(
    clock_id: usize,
    flags: usize,
    req: *const TimeSpec,
    rem: *mut TimeSpec,
) -> isize {
    const TIMER_ABSTIME: usize = 1;
    const CLOCK_THREAD_CPUTIME_ID: usize = 3;
    const ENOTSUP: isize = -95;
    if !req.is_null() && !user_range_readable(req as usize, size_of::<TimeSpec>()) {
        return -14;
    }
    let req = match read_timespec(req) {
        Ok(req) => req,
        Err(errno) => return errno,
    };
    if req.nsec >= 1_000_000_000 {
        return -22;
    }
    if clock_id == CLOCK_THREAD_CPUTIME_ID {
        return ENOTSUP;
    }
    if !sleep_supported_clock_id(clock_id) || (flags & !TIMER_ABSTIME) != 0 {
        return -22;
    }
    let deadline_us = if (flags & TIMER_ABSTIME) != 0 {
        let namespaced_deadline = req
            .sec
            .saturating_mul(1_000_000)
            .saturating_add(req.nsec / 1000);
        raw_deadline_from_namespaced(clock_id, namespaced_deadline)
    } else {
        let sleep_us = req
            .sec
            .saturating_mul(1_000_000)
            .saturating_add((req.nsec + 999) / 1000);
        get_time_us().saturating_add(sleep_us)
    };
    do_nanosleep_until(deadline_us, rem)
}

/// unshare syscall.
pub fn sys_unshare(flags: usize) -> isize {
    const CLONE_NEWTIME: usize = 0x0000_0080;
    if flags == 0 {
        return 0;
    }
    if (flags & !CLONE_NEWTIME) != 0 {
        return -22;
    }
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    inner.time_namespace_for_children = inner.time_namespace;
    0
}

/// setns syscall.
pub fn sys_setns(fd: usize, nstype: usize) -> isize {
    const CLONE_NEWTIME: usize = 0x0000_0080;
    if nstype != 0 && nstype != CLONE_NEWTIME {
        return -22;
    }
    let process = current_process();
    let file = {
        let inner = process.inner_exclusive_access();
        if fd >= inner.fd_table.len() {
            return -9;
        }
        let Some(file) = inner.fd_table[fd].as_ref() else {
            return -9;
        };
        file.clone()
    };
    if file.path().as_deref() != Some("/proc/self/ns/time_for_children") {
        return -22;
    }
    let mut inner = process.inner_exclusive_access();
    inner.time_namespace = Default::default();
    inner.time_namespace_for_children = Default::default();
    0
}

pub fn sys_times(buf: *mut usize) -> isize {
    if buf == 0 as *mut usize {
        return -1;
    }
    let ticks = get_time_us() as isize;
    let t = Tms {
        tms_utime: ticks,
        tms_stime: 0,
        tms_cutime: 0,
        tms_cstime: 0,
    };
    let token = current_user_token();
    let user_buf = translated_writable_byte_buffer(token, buf as *mut u8, size_of::<Tms>());
    let mut raw = [0u8; size_of::<Tms>()];
    unsafe {
        core::ptr::copy_nonoverlapping(
            (&t as *const Tms).cast::<u8>(),
            raw.as_mut_ptr(),
            raw.len(),
        );
    }
    let mut pos = 0usize;
    for slice in user_buf.iter() {
        if pos >= raw.len() {
            break;
        }
        let n = (raw.len() - pos).min(slice.len());
        unsafe {
            core::ptr::copy_nonoverlapping(raw[pos..].as_ptr(), slice.as_ptr() as *mut u8, n)
        };
        pos += n;
    }
    ticks
}

/// Standard Linux `reboot(2)` syscall (poweroff / halt / restart).
pub fn sys_reboot(magic1: usize, magic2: usize, cmd: usize, _arg: usize) -> isize {
    const EINVAL: isize = -22;
    const LINUX_REBOOT_MAGIC1: u32 = 0xfee1_dead;
    const LINUX_REBOOT_MAGIC2: u32 = 672_274_793;
    const LINUX_REBOOT_MAGIC2A: u32 = 85_072_278;
    const LINUX_REBOOT_MAGIC2B: u32 = 369_367_448;
    const LINUX_REBOOT_MAGIC2C: u32 = 537_993_216;
    const LINUX_REBOOT_CMD_RESTART: u32 = 0x0123_4567;
    const LINUX_REBOOT_CMD_HALT: u32 = 0xcdef_0123;
    const LINUX_REBOOT_CMD_CAD_ON: u32 = 0x89ab_cdef;
    const LINUX_REBOOT_CMD_CAD_OFF: u32 = 0x0000_0000;
    const LINUX_REBOOT_CMD_POWER_OFF: u32 = 0x4321_fedc;
    const LINUX_REBOOT_CMD_RESTART2: u32 = 0xa1b2_c3d4;

    if (magic1 as u32) != LINUX_REBOOT_MAGIC1
        || !matches!(
            magic2 as u32,
            LINUX_REBOOT_MAGIC2
                | LINUX_REBOOT_MAGIC2A
                | LINUX_REBOOT_MAGIC2B
                | LINUX_REBOOT_MAGIC2C
        )
    {
        return EINVAL;
    }
    match cmd as u32 {
        LINUX_REBOOT_CMD_CAD_ON | LINUX_REBOOT_CMD_CAD_OFF => 0,
        LINUX_REBOOT_CMD_POWER_OFF
        | LINUX_REBOOT_CMD_HALT
        | LINUX_REBOOT_CMD_RESTART
        | LINUX_REBOOT_CMD_RESTART2 => {
            println!("[kernel] system poweroff (reboot cmd={:#x})", cmd as u32);
            crate::arch::platform::exit_success()
        }
        _ => EINVAL,
    }
}

pub fn sys_uname(buf: *mut u8) -> isize {
    if buf.is_null() {
        return -1;
    }
    // struct utsname: 6 fields x 65 bytes
    let mut out = [0u8; 390];
    let fields: [&[u8]; 6] = [
        b"Linux\0",
        b"ECC\0",
        b"5.10.0\0",
        b"5.10.0\0",
        crate::arch::platform::UTS_MACHINE,
        b"local\0",
    ];
    for (i, field) in fields.iter().enumerate() {
        let start = i * 65;
        let n = field.len().min(65);
        out[start..start + n].copy_from_slice(&field[..n]);
    }
    let token = current_user_token();
    let user_buf = translated_writable_byte_buffer(token, buf, out.len());
    let mut pos = 0usize;
    for slice in user_buf.iter() {
        if pos >= out.len() {
            break;
        }
        let n = (out.len() - pos).min(slice.len());
        unsafe {
            core::ptr::copy_nonoverlapping(out[pos..].as_ptr(), slice.as_ptr() as *mut u8, n)
        };
        pos += n;
    }
    0
}

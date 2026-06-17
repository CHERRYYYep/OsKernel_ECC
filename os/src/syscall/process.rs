use crate::{
    fs::{open_file, OpenFlags},
    mm::{translated_byte_buffer, translated_ref, translated_refmut, translated_str, MapPermission, VirtAddr},
    task::{
        current_process, current_task, current_user_token, exit_current_and_run_next, pid2process,
        suspend_current_and_run_next, SignalFlags, MAX_FD,
    },
    timer::get_time_us,
};
use alloc::{format, string::{String, ToString}, vec::Vec};
use core::mem::size_of;
use super::sync::sys_sleep;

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
    if raw_path.starts_with('/') {
        return normalize_path(raw_path);
    }
    let cwd = current_process().inner_exclusive_access().cwd.clone();
    if cwd == "/" {
        normalize_path(&format!("/{}", raw_path))
    } else {
        normalize_path(&format!("{}/{}", cwd, raw_path))
    }
}

fn resolve_interpreter_path(raw_path: &str, script_path: &str) -> String {
    let resolved = if raw_path == "/bin/busybox" || raw_path == "/busybox" {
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
pub struct Tms {
    pub tms_utime: isize,
    pub tms_stime: isize,
    pub tms_cutime: isize,
    pub tms_cstime: isize,
}

/// exit syscall
///
/// exit the current task and run the next task in task list
pub fn sys_exit(exit_code: i32) -> ! {
    trace!(
        "kernel:pid[{}] sys_exit",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    exit_current_and_run_next(exit_code);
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
///
/// The kernel does not maintain process groups yet. For libc compatibility,
/// make the caller a successful session leader and return its pid.
pub fn sys_setsid() -> isize {
    sys_getpid()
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
    trap_cx.x[10] = 0;
    new_pid as isize
}

pub fn sys_clone(_flags: usize, user_stack: usize) -> isize {
    let current_process = current_process();
    let new_process = current_process.fork();
    let new_pid = new_process.getpid();
    let new_process_inner = new_process.inner_exclusive_access();
    let task = new_process_inner.tasks[0].as_ref().unwrap();
    let trap_cx = task.inner_exclusive_access().get_trap_cx();
    trap_cx.x[10] = 0;
    if user_stack != 0 {
        trap_cx.x[2] = user_stack;
    }
    new_pid as isize
}
/// exec syscall
pub fn sys_exec(path: *const u8, mut args: *const usize, _envp: *const usize) -> isize {
    trace!(
        "kernel:pid[{}] sys_exec",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    let token = current_user_token();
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
    let Some(app_inode) = open_file(path.as_str(), OpenFlags::RDONLY) else {
        return -2;
    };
    let mut all_data = app_inode.read_all();
    if all_data.is_empty() {
        return -8;
    }
    if all_data.len() >= 2 && &all_data[..2] == b"#!" {
        let Some(line_end) = all_data.iter().position(|byte| *byte == b'\n') else {
            return -1;
        };
        let line = core::str::from_utf8(&all_data[2..line_end]).unwrap_or("").trim();
        let mut parts = line.split_whitespace();
        let Some(interpreter) = parts.next().map(|part| part.to_string()) else {
            return -1;
        };
        let interp_args: Vec<String> = parts.map(|arg| arg.to_string()).collect();
        let old_path = path.clone();
        let old_args = args_vec;
        path = resolve_interpreter_path(interpreter.as_str(), old_path.as_str());
        let Some(interp_inode) = open_file(path.as_str(), OpenFlags::RDONLY) else {
            return -2;
        };
        all_data = interp_inode.read_all();
        if all_data.len() < 4 || &all_data[..4] != b"\x7fELF" {
            return -8;
        }
        args_vec = Vec::new();
        args_vec.push(path.clone());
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
    let process = current_process();
    {
        let mut inner = process.inner_exclusive_access();
        inner.exe_path = path.clone();
    }
    process.exec(all_data.as_slice(), args_vec);
    // Linux ELF entry receives argc/argv on the user stack. Keep a0 zero so
    // glibc does not treat argc as the rtld_fini callback at process exit.
    0
}

/// waitpid syscall
///
/// Return `-1` if there is no matching child.
/// Otherwise block until the matching child becomes zombie, then reap it.
pub fn sys_waitpid(pid: isize, exit_code_ptr: *mut i32) -> isize {
    if pid < -1 {
        return -1;
    }
    loop {
        let process = current_process();
        let mut inner = process.inner_exclusive_access();
        let zombie_idx = inner
            .children
            .iter()
            .enumerate()
            .find(|(_, child)| {
                (pid == -1 || pid as usize == child.getpid())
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
                *translated_refmut(token, exit_code_ptr) = exit_code << 8;
            }
            return found_pid as isize;
        }
        let has_match = inner
            .children
            .iter()
            .any(|child| pid == -1 || pid as usize == child.getpid());
        if !has_match {
            return -1;
        }
        drop(inner);
        suspend_current_and_run_next();
    }
}

/// kill syscall
pub fn sys_kill(pid: usize, signal: u32) -> isize {
    trace!(
        "kernel:pid[{}] sys_kill",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    if let Some(process) = pid2process(pid) {
        if signal == 0 {
            return 0;
        }
        let flag = match signal {
            2 => SignalFlags::SIGINT,
            4 => SignalFlags::SIGILL,
            6 => SignalFlags::SIGABRT,
            8 => SignalFlags::SIGFPE,
            9 | 15 => SignalFlags::SIGINT,
            11 => SignalFlags::SIGSEGV,
            _ => return 0,
        };
        process.inner_exclusive_access().signals |= flag;
        0
    } else {
        -1
    }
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
    let user_buf = translated_byte_buffer(token, _ts as *mut u8, raw.len());
    let mut pos = 0usize;
    for slice in user_buf.iter() {
        if pos >= raw.len() {
            break;
        }
        let n = (raw.len() - pos).min(slice.len());
        unsafe { core::ptr::copy_nonoverlapping(raw[pos..].as_ptr(), slice.as_ptr() as *mut u8, n) };
        pos += n;
    }
    0
}

pub fn sys_clock_gettime(_clock_id: usize, ts: *mut TimeSpec) -> isize {
    if ts.is_null() {
        return -1;
    }
    let us = get_time_us();
    let tv = TimeSpec {
        sec: us / 1_000_000,
        nsec: (us % 1_000_000) * 1_000,
    };
    let mut raw = [0u8; size_of::<TimeSpec>()];
    unsafe {
        core::ptr::copy_nonoverlapping(
            (&tv as *const TimeSpec).cast::<u8>(),
            raw.as_mut_ptr(),
            raw.len(),
        );
    }
    let token = current_user_token();
    let user_buf = translated_byte_buffer(token, ts as *mut u8, raw.len());
    let mut pos = 0usize;
    for slice in user_buf.iter() {
        if pos >= raw.len() {
            break;
        }
        let n = (raw.len() - pos).min(slice.len());
        unsafe { core::ptr::copy_nonoverlapping(raw[pos..].as_ptr(), slice.as_ptr() as *mut u8, n) };
        pos += n;
    }
    0
}

/// mmap syscall
pub fn sys_mmap(_start: usize, _len: usize, _port: usize, _flags: usize, fd: usize, _off: usize) -> isize {
    const MAX_MMAP_ALLOC: usize = 32 * 1024 * 1024;
    if _len == 0 {
        return -1;
    }
    if _len > MAX_MMAP_ALLOC {
        return -12;
    }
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
    if perm == MapPermission::U {
        return -1;
    }
    let process = current_process();
    let file_data = {
        let inner = process.inner_exclusive_access();
        if fd == usize::MAX {
            None
        } else if fd < inner.fd_table.len() {
            inner.fd_table[fd].as_ref().and_then(|f| {
                if !f.readable() {
                    None
                } else {
                    let data = f.snapshot();
                    if _off >= data.len() {
                        Some(Vec::new())
                    } else {
                        Some(data[_off..].to_vec())
                    }
                }
            })
        } else {
            None
        }
    };
    let start = {
        let mut inner = process.inner_exclusive_access();
        let start = if _start == 0 {
            let base = inner.next_mmap;
            inner.next_mmap = (base + _len + 0xfff) & !0xfff;
            base
        } else {
            _start & !0xfff
        };
        let end = (start + _len + 0xfff) & !0xfff;
        inner
            .memory_set
            .insert_framed_area(VirtAddr::from(start), VirtAddr::from(end), perm);
        start
    };
    if let Some(data) = file_data {
        let token = current_user_token();
        let user_buf = translated_byte_buffer(token, start as *mut u8, _len);
        let mut pos = 0usize;
        for slice in user_buf.iter() {
            if pos >= _len {
                break;
            }
            let remaining = _len - pos;
            let n = remaining.min(slice.len());
            let filled = (data.len().saturating_sub(pos)).min(n);
            if filled > 0 {
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        data[pos..pos + filled].as_ptr(),
                        slice.as_ptr() as *mut u8,
                        filled,
                    );
                }
            }
            if filled < n {
                unsafe {
                    core::ptr::write_bytes((slice.as_ptr() as *mut u8).add(filled), 0, n - filled);
                }
            }
            pos += n;
        }
    }
    start as isize
}

/// mprotect syscall
pub fn sys_mprotect(_start: usize, _len: usize, _prot: usize) -> isize {
    if _start & 0xfff != 0 || _len == 0 {
        return -1;
    }
    0
}

/// munmap syscall
///
/// YOUR JOB: Implement munmap.
pub fn sys_munmap(_start: usize, _len: usize) -> isize {
    if _start & 0xfff != 0 || _len == 0 {
        return -1;
    }
    let process = current_process();
    process
        .inner_exclusive_access()
        .memory_set
        .remove_area_with_start_vpn(VirtAddr::from(_start).floor());
    0
}

/// Linux `brk`-like syscall used by the competition tests.
pub fn sys_sbrk(addr: i32) -> isize {
    const MAX_HEAP_SIZE: usize = 32 * 1024 * 1024;
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let old_brk = inner.program_brk;
    let heap_bottom = inner.heap_bottom;
    if addr == 0 {
        return old_brk as isize;
    }
    let new_brk = addr as usize;
    if new_brk < heap_bottom {
        return -1;
    }
    if new_brk.saturating_sub(heap_bottom) > MAX_HEAP_SIZE {
        return old_brk as isize;
    }
    if new_brk > old_brk {
        if old_brk == heap_bottom {
            inner.memory_set.insert_framed_area(
                VirtAddr::from(heap_bottom),
                VirtAddr::from(new_brk),
                MapPermission::R | MapPermission::W | MapPermission::U,
            );
        } else {
            if !inner
                .memory_set
                .append_to(VirtAddr::from(heap_bottom), VirtAddr::from(new_brk))
            {
                return -1;
            }
        }
        inner.program_brk = new_brk;
        new_brk as isize
    } else {
        if !inner
            .memory_set
            .shrink_to(VirtAddr::from(heap_bottom), VirtAddr::from(new_brk))
        {
            return -1;
        }
        inner.program_brk = new_brk;
        new_brk as isize
    }
}

/// spawn syscall
/// YOUR JOB: Implement spawn.
/// HINT: fork + exec =/= spawn
pub fn sys_spawn(_path: *const u8) -> isize {
    let token = current_user_token();
    let path = translated_str(token, _path);
    let Some(app_inode) = open_file(path.as_str(), OpenFlags::RDONLY) else {
        return -1;
    };
    let all_data = app_inode.read_all();
    let current = current_process();
    let child = current.fork();
    let pid = child.getpid();
    child.exec(all_data.as_slice(), Vec::new());
    pid as isize
}

/// set priority syscall
///
/// YOUR JOB: Set task priority
pub fn sys_set_priority(_prio: isize) -> isize {
    if _prio < 2 {
        return -1;
    }
    current_process().inner_exclusive_access().priority = _prio;
    _prio
}

/// getuid/geteuid/getgid/getegid syscall
pub fn sys_get_identity() -> isize {
    1000
}

/// setuid/setgid syscall
pub fn sys_set_identity(_id: usize) -> isize {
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
        *translated_refmut(
            token,
            old_limit as *mut RLimit,
        ) = RLimit {
            cur,
            max: if _resource == RLIMIT_NOFILE { cur } else { usize::MAX },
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
    let user_buf = translated_byte_buffer(token, buf, len);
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
        let user_buf = translated_byte_buffer(token, buf, len);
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
    -38
}

/// rt_sigaction syscall.
pub fn sys_rt_sigaction(signum: usize, act: usize, oldact: usize, sigsetsize: usize) -> isize {
    if signum == 0 || signum >= 65 || sigsetsize != size_of::<usize>() {
        return -1;
    }
    let token = current_user_token();
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    if oldact != 0 {
        let old = inner.sigactions[signum];
        for (idx, value) in old.iter().enumerate() {
            *translated_refmut(token, (oldact + idx * size_of::<usize>()) as *mut usize) = *value;
        }
    }
    if act != 0 {
        let mut new_action = [0usize; 4];
        for (idx, slot) in new_action.iter_mut().enumerate() {
            *slot = *translated_ref(token, (act + idx * size_of::<usize>()) as *const usize);
        }
        inner.sigactions[signum] = new_action;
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
    let mut inner = process.inner_exclusive_access();
    if oldset != 0 {
        *translated_refmut(token, oldset as *mut usize) = inner.sigmask;
    }
    if set != 0 {
        let new_mask = *translated_ref(token, set as *const usize);
        match how {
            SIG_BLOCK => inner.sigmask |= new_mask,
            SIG_UNBLOCK => inner.sigmask &= !new_mask,
            SIG_SETMASK => inner.sigmask = new_mask,
            _ => return -1,
        }
    }
    0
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
            if inner.children.iter().any(|child| child.inner_exclusive_access().is_zombie) {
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

pub fn sys_nanosleep(req: *const usize, _rem: *mut usize) -> isize {
    if req.is_null() {
        return -1;
    }
    let token = current_user_token();
    let sec = *translated_ref(token, req);
    let nsec = *translated_ref(token, unsafe { req.add(1) });
    let ms = sec.saturating_mul(1000).saturating_add(nsec / 1_000_000);
    sys_sleep(ms)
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
    let user_buf = translated_byte_buffer(token, buf as *mut u8, size_of::<Tms>());
    let mut raw = [0u8; size_of::<Tms>()];
    unsafe {
        core::ptr::copy_nonoverlapping((&t as *const Tms).cast::<u8>(), raw.as_mut_ptr(), raw.len());
    }
    let mut pos = 0usize;
    for slice in user_buf.iter() {
        if pos >= raw.len() {
            break;
        }
        let n = (raw.len() - pos).min(slice.len());
        unsafe { core::ptr::copy_nonoverlapping(raw[pos..].as_ptr(), slice.as_ptr() as *mut u8, n) };
        pos += n;
    }
    ticks
}

pub fn sys_uname(buf: *mut u8) -> isize {
    if buf.is_null() {
        return -1;
    }
    // struct utsname: 6 fields x 65 bytes
    let mut out = [0u8; 390];
    let fields: [&[u8]; 6] = [
        b"rCore\0",
        b"rCore\0",
        b"5.10.0\0",
        b"5.10.0\0",
        b"riscv64\0",
        b"local\0",
    ];
    for (i, field) in fields.iter().enumerate() {
        let start = i * 65;
        let n = field.len().min(65);
        out[start..start + n].copy_from_slice(&field[..n]);
    }
    let token = current_user_token();
    let user_buf = translated_byte_buffer(token, buf, out.len());
    let mut pos = 0usize;
    for slice in user_buf.iter() {
        if pos >= out.len() {
            break;
        }
        let n = (out.len() - pos).min(slice.len());
        unsafe { core::ptr::copy_nonoverlapping(out[pos..].as_ptr(), slice.as_ptr() as *mut u8, n) };
        pos += n;
    }
    0
}

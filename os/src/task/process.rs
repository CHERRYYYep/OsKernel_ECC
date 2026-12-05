//! Implementation of  [`ProcessControlBlock`]

use super::id::RecycleAllocator;
use super::manager::insert_into_pid2process;
use super::TaskControlBlock;
use super::{add_task, SignalFlags};
use super::{pid_alloc, PidHandle};
use crate::arch::trap_context::TLS_TP_OFFSET;
use crate::fs::{File, Stdin, Stdout};
use crate::mm::{translated_refmut, ElfInfo, MemorySet, KERNEL_SPACE};
use crate::sync::{Condvar, Mutex, Semaphore, UPSafeCell};
use crate::trap::{trap_handler, TrapContext};
use alloc::format;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefMut;
use core::mem::size_of;

const AT_NULL: usize = 0;
const AT_PHDR: usize = 3;
const AT_PHENT: usize = 4;
const AT_PHNUM: usize = 5;
const AT_PAGESZ: usize = 6;
const AT_BASE: usize = 7;
const AT_FLAGS: usize = 8;
const AT_ENTRY: usize = 9;
const AT_UID: usize = 11;
const AT_EUID: usize = 12;
const AT_GID: usize = 13;
const AT_EGID: usize = 14;
const AT_CLKTCK: usize = 17;
const AT_SECURE: usize = 23;
const AT_RANDOM: usize = 25;
const USER_PAGE_SIZE: usize = 4096;
/// Per-process file descriptor limit used for Linux EMFILE compatibility.
pub const MAX_FD: usize = 128;

/// Process Control Block
pub struct ProcessControlBlock {
    /// immutable
    pub pid: PidHandle,
    /// mutable
    inner: UPSafeCell<ProcessControlBlockInner>,
}

/// Minimal per-process time namespace offsets used by Linux time namespace tests.
#[derive(Clone, Copy, Default)]
pub struct TimeNamespace {
    /// Offset in seconds for CLOCK_MONOTONIC-derived clocks.
    pub monotonic_offset_sec: isize,
    /// Offset in seconds for CLOCK_BOOTTIME.
    pub boottime_offset_sec: isize,
}

/// Inner of Process Control Block
pub struct ProcessControlBlockInner {
    /// is zombie?
    pub is_zombie: bool,
    /// memory set(address space)
    pub memory_set: MemorySet,
    /// parent process
    pub parent: Option<Weak<ProcessControlBlock>>,
    /// children process
    pub children: Vec<Arc<ProcessControlBlock>>,
    /// exit code
    pub exit_code: i32,
    /// file descriptor table
    pub fd_table: Vec<Option<Arc<dyn File + Send + Sync>>>,
    /// Linux open status flags associated with each file descriptor.
    pub fd_flags: Vec<u32>,
    /// soft file descriptor limit for RLIMIT_NOFILE.
    pub fd_limit: usize,
    /// current working directory
    pub cwd: String,
    /// executable path used by readlinkat("/proc/self/exe")
    pub exe_path: String,
    /// Scheduling priority hint. Lower values mean higher priority.
    pub priority: isize,
    /// Process group id for POSIX process-group compatibility.
    pub pgid: usize,
    /// Real user id used by Linux credential syscalls.
    pub uid: u32,
    /// Effective user id used for permission checks and file ownership.
    pub euid: u32,
    /// Saved user id used by Linux credential syscalls.
    pub suid: u32,
    /// Real group id used by Linux credential syscalls.
    pub gid: u32,
    /// Effective group id used for permission checks and file ownership.
    pub egid: u32,
    /// Saved group id used by Linux credential syscalls.
    pub sgid: u32,
    /// Process file mode creation mask.
    pub umask: u32,
    /// signal flags
    pub signals: SignalFlags,
    /// Linux rt_sigaction compatibility storage.
    pub sigactions: [[usize; 4]; 65],
    /// Linux rt_sigprocmask compatibility storage.
    pub sigmask: usize,
    /// Linux robust futex list head, stored for ABI compatibility.
    pub robust_list: usize,
    /// Absolute microsecond deadline for ITIMER_REAL/SIGALRM.
    pub alarm_deadline_us: Option<usize>,
    /// Active time namespace offsets applied to this process.
    pub time_namespace: TimeNamespace,
    /// Time namespace offsets that children enter after CLONE_NEWTIME.
    pub time_namespace_for_children: TimeNamespace,
    /// initial program break
    pub heap_bottom: usize,
    /// current program break
    pub program_brk: usize,
    /// next base address for anonymous/file-backed mmap allocations
    pub next_mmap: usize,
    /// Next Linux-visible thread id for CLONE_THREAD tasks.
    pub next_linux_tid: usize,
    /// File-backed shared mmap regions that need writeback on munmap.
    pub mmap_files: Vec<MmapFileRegion>,
    /// tasks(also known as threads)
    pub tasks: Vec<Option<Arc<TaskControlBlock>>>,
    /// task resource allocator
    pub task_res_allocator: RecycleAllocator,
    /// mutex list
    pub mutex_list: Vec<Option<Arc<dyn Mutex>>>,
    /// semaphore list
    pub semaphore_list: Vec<Option<Arc<Semaphore>>>,
    /// condvar list
    pub condvar_list: Vec<Option<Arc<Condvar>>>,
    /// top-level init/test process managed by the kernel runner
    pub managed_root: bool,
}

/// Metadata for a file-backed shared mmap region.
#[derive(Clone)]
pub struct MmapFileRegion {
    /// Start virtual address of the mapping.
    pub start: usize,
    /// Requested mapping length.
    pub len: usize,
    /// File offset used for the mapping.
    pub offset: usize,
    /// File object backing this mapping.
    pub file: Arc<dyn File + Send + Sync>,
}

impl ProcessControlBlockInner {
    #[allow(unused)]
    /// get the address of app's page table
    pub fn get_user_token(&self) -> usize {
        self.memory_set.token()
    }
    /// allocate a new file descriptor
    pub fn alloc_fd(&mut self) -> Option<usize> {
        if let Some(fd) = (0..self.fd_table.len()).find(|fd| self.fd_table[*fd].is_none()) {
            Some(fd)
        } else {
            if self.fd_table.len() >= self.fd_limit.min(MAX_FD) {
                return None;
            }
            self.fd_table.push(None);
            Some(self.fd_table.len() - 1)
        }
    }
    /// allocate a new task id
    pub fn alloc_tid(&mut self) -> usize {
        self.task_res_allocator.alloc()
    }
    /// deallocate a task id
    pub fn dealloc_tid(&mut self, tid: usize) {
        self.task_res_allocator.dealloc(tid)
    }
    /// Allocate a Linux-visible thread id that is not tied to recycled slots.
    pub fn alloc_linux_tid(&mut self) -> usize {
        let tid = self.next_linux_tid;
        self.next_linux_tid = self.next_linux_tid.saturating_add(1);
        tid
    }
    /// the count of tasks(threads) in this process
    pub fn thread_count(&self) -> usize {
        self.tasks.len()
    }
    /// get a task with tid in this process
    pub fn get_task(&self, tid: usize) -> Arc<TaskControlBlock> {
        self.tasks[tid].as_ref().unwrap().clone()
    }
}

impl ProcessControlBlock {
    fn init_main_task(
        process: &Arc<Self>,
        ustack_base: usize,
        elf_info: ElfInfo,
        args: Vec<String>,
    ) {
        let task = Arc::new(TaskControlBlock::new(
            Arc::clone(process),
            ustack_base,
            true,
        ));
        let task_inner = task.inner_exclusive_access();
        let trap_cx = task_inner.get_trap_cx();
        let ustack_top = task_inner.res.as_ref().unwrap().ustack_top();
        let kstack_top = task.kstack.get_top();
        drop(task_inner);
        let (user_sp, _argc, _argv_base, tp) =
            Self::push_args(process, args, None, ustack_top, elf_info);
        let mut cx = TrapContext::app_init_context(
            elf_info.entry,
            user_sp,
            KERNEL_SPACE.exclusive_access().token(),
            kstack_top,
            trap_handler as *const () as usize,
        );
        cx.set_thread_pointer(tp);
        *trap_cx = cx;
        let mut process_inner = process.inner_exclusive_access();
        process_inner.tasks.push(Some(Arc::clone(&task)));
        drop(process_inner);
        crate::arch::sync_exec_code();
        insert_into_pid2process(process.getpid(), Arc::clone(process));
        add_task(task);
    }

    fn push_args(
        process: &Arc<Self>,
        args: Vec<String>,
        envs: Option<Vec<String>>,
        ustack_top: usize,
        elf_info: ElfInfo,
    ) -> (usize, usize, usize, usize) {
        let token = process.inner_exclusive_access().memory_set.token();
        let mut user_sp = ustack_top;
        let mut tp = 0usize;

        if elf_info.tls_memsz != 0 {
            tp = elf_info.tls_base + TLS_TP_OFFSET;
            let tls_data = tp - TLS_TP_OFFSET;
            for i in 0..elf_info.tls_memsz {
                *translated_refmut(token, (tls_data + i) as *mut u8) = 0;
            }
            for i in 0..elf_info.tls_filesz {
                let byte = *translated_refmut(token, (elf_info.tls_vaddr + i) as *mut u8);
                *translated_refmut(token, (tls_data + i) as *mut u8) = byte;
            }
        }

        let mut arg_ptrs = Vec::new();
        for arg in args.iter().rev() {
            user_sp -= arg.len() + 1;
            let ptr = user_sp;
            let mut p = ptr;
            for c in arg.as_bytes() {
                *translated_refmut(token, p as *mut u8) = *c;
                p += 1;
            }
            *translated_refmut(token, p as *mut u8) = 0;
            arg_ptrs.push(ptr);
        }
        arg_ptrs.reverse();

        let envs = envs.unwrap_or_else(|| {
            let cwd = process.inner_exclusive_access().cwd.clone();
            let lib_path = if cwd.starts_with("/glibc") {
                "/glibc/lib:/musl/lib:./lib:../lib"
            } else {
                "/musl/lib:/glibc/lib:./lib:../lib"
            };
            vec![
                format!("PATH=.:{}:/bin:/sbin:/usr/bin:/usr/sbin", cwd),
                String::from("HOME=/"),
                String::from("TERM=vt100"),
                format!("LD_LIBRARY_PATH={}", lib_path),
            ]
        });
        let mut env_ptrs = Vec::new();
        for env in envs.iter().rev() {
            user_sp -= env.len() + 1;
            let ptr = user_sp;
            let mut p = ptr;
            for c in env.as_bytes() {
                *translated_refmut(token, p as *mut u8) = *c;
                p += 1;
            }
            *translated_refmut(token, p as *mut u8) = 0;
            env_ptrs.push(ptr);
        }
        env_ptrs.reverse();

        user_sp -= 16;
        let random_addr = user_sp;
        for i in 0..16 {
            *translated_refmut(token, (random_addr + i) as *mut u8) =
                (0x5au8).wrapping_add(i as u8);
        }
        user_sp &= !0xf;

        let mut stack = Vec::new();
        stack.push(args.len());
        for ptr in arg_ptrs {
            stack.push(ptr);
        }
        stack.push(0);
        for ptr in env_ptrs {
            stack.push(ptr);
        }
        stack.push(0);

        let (uid, euid, gid, egid) = {
            let inner = process.inner_exclusive_access();
            (inner.uid, inner.euid, inner.gid, inner.egid)
        };
        let auxv = [
            (AT_PHDR, elf_info.phdr),
            (AT_PHENT, elf_info.phent),
            (AT_PHNUM, elf_info.phnum),
            (AT_PAGESZ, USER_PAGE_SIZE),
            (AT_BASE, elf_info.at_base),
            (AT_FLAGS, 0),
            (AT_ENTRY, elf_info.at_entry),
            (AT_UID, uid as usize),
            (AT_EUID, euid as usize),
            (AT_GID, gid as usize),
            (AT_EGID, egid as usize),
            (AT_CLKTCK, 100),
            (AT_SECURE, 0),
            (AT_RANDOM, random_addr),
            (AT_NULL, 0),
        ];
        for (key, value) in auxv {
            stack.push(key);
            stack.push(value);
        }

        user_sp = (user_sp - stack.len() * size_of::<usize>()) & !0xf;
        for (i, value) in stack.iter().enumerate() {
            *translated_refmut(token, (user_sp + i * size_of::<usize>()) as *mut usize) = *value;
        }
        let argv_base = if args.is_empty() {
            0
        } else {
            user_sp + size_of::<usize>()
        };
        (user_sp, args.len(), argv_base, tp)
    }

    /// inner_exclusive_access
    pub fn inner_exclusive_access(&self) -> RefMut<'_, ProcessControlBlockInner> {
        self.inner.exclusive_access()
    }
    /// new process from elf file
    pub fn new(elf_data: &[u8]) -> Arc<Self> {
        trace!("kernel: ProcessControlBlock::new");
        // memory_set with elf program headers/trampoline/trap context/user stack
        let (memory_set, ustack_base, elf_info) = MemorySet::from_elf(elf_data);
        // allocate a pid
        let pid_handle = pid_alloc();
        let pid_value = pid_handle.0;
        let process = Arc::new(Self {
            pid: pid_handle,
            inner: unsafe {
                UPSafeCell::new(ProcessControlBlockInner {
                    is_zombie: false,
                    memory_set,
                    parent: None,
                    children: Vec::new(),
                    exit_code: 0,
                    fd_table: vec![
                        // 0 -> stdin
                        Some(Arc::new(Stdin)),
                        // 1 -> stdout
                        Some(Arc::new(Stdout)),
                        // 2 -> stderr
                        Some(Arc::new(Stdout)),
                    ],
                    fd_flags: vec![0, 1, 1],
                    fd_limit: MAX_FD,
                    cwd: String::from("/"),
                    exe_path: String::new(),
                    priority: 2,
                    pgid: 0,
                    uid: 0,
                    euid: 0,
                    suid: 0,
                    gid: 0,
                    egid: 0,
                    sgid: 0,
                    umask: 0,
                    signals: SignalFlags::empty(),
                    sigactions: [[0; 4]; 65],
                    sigmask: 0,
                    robust_list: 0,
                    alarm_deadline_us: None,
                    time_namespace: TimeNamespace::default(),
                    time_namespace_for_children: TimeNamespace::default(),
                    heap_bottom: elf_info.heap_bottom,
                    program_brk: elf_info.heap_bottom,
                    next_mmap: 0x1000_0000,
                    next_linux_tid: pid_value + 1,
                    mmap_files: Vec::new(),
                    tasks: Vec::new(),
                    task_res_allocator: RecycleAllocator::new(),
                    mutex_list: Vec::new(),
                    semaphore_list: Vec::new(),
                    condvar_list: Vec::new(),
                    managed_root: false,
                })
            },
        });
        process.inner_exclusive_access().pgid = process.getpid();
        Self::init_main_task(&process, ustack_base, elf_info, Vec::new());
        process
    }

    /// spawn a top-level user process with argv and cwd supplied by the kernel.
    pub fn spawn_root(elf_data: &[u8], args: Vec<String>, cwd: String) -> Arc<Self> {
        Self::spawn_root_inner(elf_data, None, args, cwd)
    }

    /// Spawn a top-level user process with an ELF interpreter preloaded.
    pub fn spawn_root_with_interp(
        elf_data: &[u8],
        interp_data: &[u8],
        args: Vec<String>,
        cwd: String,
    ) -> Arc<Self> {
        Self::spawn_root_inner(elf_data, Some(interp_data), args, cwd)
    }

    fn spawn_root_inner(
        elf_data: &[u8],
        interp_data: Option<&[u8]>,
        args: Vec<String>,
        cwd: String,
    ) -> Arc<Self> {
        let (memory_set, ustack_base, elf_info) = if let Some(interp_data) = interp_data {
            MemorySet::from_elf_with_interp(elf_data, interp_data)
        } else {
            MemorySet::from_elf(elf_data)
        };
        let pid_handle = pid_alloc();
        let pid_value = pid_handle.0;
        let process = Arc::new(Self {
            pid: pid_handle,
            inner: unsafe {
                UPSafeCell::new(ProcessControlBlockInner {
                    is_zombie: false,
                    memory_set,
                    parent: None,
                    children: Vec::new(),
                    exit_code: 0,
                    fd_table: vec![
                        Some(Arc::new(Stdin)),
                        Some(Arc::new(Stdout)),
                        Some(Arc::new(Stdout)),
                    ],
                    fd_flags: vec![0, 1, 1],
                    fd_limit: MAX_FD,
                    cwd,
                    exe_path: String::new(),
                    priority: 2,
                    pgid: 0,
                    uid: 0,
                    euid: 0,
                    suid: 0,
                    gid: 0,
                    egid: 0,
                    sgid: 0,
                    umask: 0,
                    signals: SignalFlags::empty(),
                    sigactions: [[0; 4]; 65],
                    sigmask: 0,
                    robust_list: 0,
                    alarm_deadline_us: None,
                    time_namespace: TimeNamespace::default(),
                    time_namespace_for_children: TimeNamespace::default(),
                    heap_bottom: elf_info.heap_bottom,
                    program_brk: elf_info.heap_bottom,
                    next_mmap: 0x1000_0000,
                    next_linux_tid: pid_value + 1,
                    mmap_files: Vec::new(),
                    tasks: Vec::new(),
                    task_res_allocator: RecycleAllocator::new(),
                    mutex_list: Vec::new(),
                    semaphore_list: Vec::new(),
                    condvar_list: Vec::new(),
                    managed_root: true,
                })
            },
        });
        process.inner_exclusive_access().pgid = process.getpid();
        Self::init_main_task(&process, ustack_base, elf_info, args);
        process
    }

    /// Spawn a child process directly from a validated ELF image (and optional
    /// dynamic interpreter) without cloning the parent's user address space.
    ///
    /// Inherits parent credentials, working directory, process group, and
    /// non-`O_CLOEXEC` file descriptors, resets signal handlers to default, and
    /// only publishes the child to `PID2PROCESS` and the scheduler after its
    /// address space, stack, and initial `TrapContext` are fully constructed.
    pub fn spawn_child(
        self: &Arc<Self>,
        elf_data: &[u8],
        interp_data: Option<&[u8]>,
        args: Vec<String>,
        exe_path: String,
    ) -> Arc<Self> {
        const LINUX_O_CLOEXEC: u32 = 0x80000;
        let (memory_set, ustack_base, elf_info) = if let Some(interp_data) = interp_data {
            MemorySet::from_elf_with_interp(elf_data, interp_data)
        } else {
            MemorySet::from_elf(elf_data)
        };
        let pid_handle = pid_alloc();
        let pid_value = pid_handle.0;
        let child = {
            let mut parent = self.inner_exclusive_access();
            let mut new_fd_table: Vec<Option<Arc<dyn File + Send + Sync>>> =
                Vec::with_capacity(parent.fd_table.len());
            let mut new_fd_flags: Vec<u32> = Vec::with_capacity(parent.fd_table.len());
            for (fd, file_opt) in parent.fd_table.iter().enumerate() {
                let flags = parent.fd_flags.get(fd).copied().unwrap_or(0);
                if (flags & LINUX_O_CLOEXEC) != 0 {
                    new_fd_table.push(None);
                    new_fd_flags.push(0);
                } else {
                    new_fd_table.push(file_opt.clone());
                    new_fd_flags.push(flags);
                }
            }
            let child = Arc::new(Self {
                pid: pid_handle,
                // SAFETY: `UPSafeCell` upholds single-hart interior mutability
                // invariants consistent with `ProcessControlBlock::new`/`fork`.
                inner: unsafe {
                    UPSafeCell::new(ProcessControlBlockInner {
                        is_zombie: false,
                        memory_set,
                        parent: Some(Arc::downgrade(self)),
                        children: Vec::new(),
                        exit_code: 0,
                        fd_table: new_fd_table,
                        fd_flags: new_fd_flags,
                        fd_limit: parent.fd_limit,
                        cwd: parent.cwd.clone(),
                        exe_path,
                        priority: parent.priority,
                        pgid: parent.pgid,
                        uid: parent.uid,
                        euid: parent.euid,
                        suid: parent.suid,
                        gid: parent.gid,
                        egid: parent.egid,
                        sgid: parent.sgid,
                        umask: parent.umask,
                        signals: SignalFlags::empty(),
                        sigactions: [[0; 4]; 65],
                        sigmask: parent.sigmask,
                        robust_list: 0,
                        alarm_deadline_us: None,
                        time_namespace: parent.time_namespace_for_children,
                        time_namespace_for_children: parent.time_namespace_for_children,
                        heap_bottom: elf_info.heap_bottom,
                        program_brk: elf_info.heap_bottom,
                        next_mmap: 0x1000_0000,
                        next_linux_tid: pid_value + 1,
                        mmap_files: Vec::new(),
                        tasks: Vec::new(),
                        task_res_allocator: RecycleAllocator::new(),
                        mutex_list: Vec::new(),
                        semaphore_list: Vec::new(),
                        condvar_list: Vec::new(),
                        managed_root: false,
                    })
                },
            });
            parent.children.push(Arc::clone(&child));
            child
        };
        Self::init_main_task(&child, ustack_base, elf_info, args);
        child
    }

    /// Only support processes with a single thread.
    pub fn exec(self: &Arc<Self>, elf_data: &[u8], args: Vec<String>) {
        self.exec_inner(elf_data, None, args, None);
    }

    /// Replace the process image with an ELF and a separately loaded interpreter.
    pub fn exec_with_interp(
        self: &Arc<Self>,
        elf_data: &[u8],
        interp_data: &[u8],
        args: Vec<String>,
    ) {
        self.exec_inner(elf_data, Some(interp_data), args, None);
    }

    /// Replace the process image and provide an explicit environment.
    pub fn exec_with_env(self: &Arc<Self>, elf_data: &[u8], args: Vec<String>, envs: Vec<String>) {
        self.exec_inner(elf_data, None, args, Some(envs));
    }

    /// Replace the process image with an interpreter and an explicit environment.
    pub fn exec_with_interp_env(
        self: &Arc<Self>,
        elf_data: &[u8],
        interp_data: &[u8],
        args: Vec<String>,
        envs: Vec<String>,
    ) {
        self.exec_inner(elf_data, Some(interp_data), args, Some(envs));
    }

    fn exec_inner(
        self: &Arc<Self>,
        elf_data: &[u8],
        interp_data: Option<&[u8]>,
        args: Vec<String>,
        envs: Option<Vec<String>>,
    ) {
        trace!("kernel: exec");
        assert_eq!(self.inner_exclusive_access().thread_count(), 1);
        // memory_set with elf program headers/trampoline/trap context/user stack
        trace!("kernel: exec .. MemorySet::from_elf");
        let (memory_set, ustack_base, elf_info) = if let Some(interp_data) = interp_data {
            MemorySet::from_elf_with_interp(elf_data, interp_data)
        } else {
            MemorySet::from_elf(elf_data)
        };
        // substitute memory_set
        trace!("kernel: exec .. substitute memory_set");
        {
            let mut inner = self.inner_exclusive_access();
            inner.memory_set = memory_set;
            inner.heap_bottom = elf_info.heap_bottom;
            inner.program_brk = elf_info.heap_bottom;
            inner.next_mmap = 0x1000_0000;
            inner.next_linux_tid = self.getpid() + 1;
            inner.mmap_files.clear();
        }
        // then we alloc user resource for main thread again
        // since memory_set has been changed
        trace!("kernel: exec .. alloc user resource for main thread again");
        let task = self.inner_exclusive_access().get_task(0);
        let mut task_inner = task.inner_exclusive_access();
        task_inner.res.as_mut().unwrap().ustack_base = ustack_base;
        task_inner.res.as_mut().unwrap().alloc_user_res();
        task_inner.trap_cx_ppn = task_inner.res.as_mut().unwrap().trap_cx_ppn();
        trace!("kernel: exec .. push arguments on user stack");
        let (user_sp, _argc, _argv_base, tp) = Self::push_args(
            self,
            args.clone(),
            envs,
            task_inner.res.as_mut().unwrap().ustack_top(),
            elf_info,
        );
        // initialize trap_cx
        trace!("kernel: exec .. initialize trap_cx");
        let kstack_top = task.kstack.get_top();
        let mut trap_cx = TrapContext::app_init_context(
            elf_info.entry,
            user_sp,
            KERNEL_SPACE.exclusive_access().token(),
            kstack_top,
            trap_handler as *const () as usize,
        );
        trap_cx.set_thread_pointer(tp);
        *task_inner.get_trap_cx() = trap_cx;
        crate::arch::sync_exec_code();
    }

    /// Only support processes with a single thread.
    pub fn fork(self: &Arc<Self>) -> Arc<Self> {
        trace!("kernel: fork");
        let mut parent = self.inner_exclusive_access();
        assert_eq!(parent.thread_count(), 1);
        // clone parent's memory_set completely including trampoline/ustacks/trap_cxs
        let memory_set = MemorySet::from_existed_user(&parent.memory_set);
        // alloc a pid
        let pid = pid_alloc();
        // copy fd table
        let mut new_fd_table: Vec<Option<Arc<dyn File + Send + Sync>>> = Vec::new();
        for fd in parent.fd_table.iter() {
            if let Some(file) = fd {
                new_fd_table.push(Some(file.clone()));
            } else {
                new_fd_table.push(None);
            }
        }
        // create child process pcb
        let pid_value = pid.0;
        let child = Arc::new(Self {
            pid,
            inner: unsafe {
                UPSafeCell::new(ProcessControlBlockInner {
                    is_zombie: false,
                    memory_set,
                    parent: Some(Arc::downgrade(self)),
                    children: Vec::new(),
                    exit_code: 0,
                    fd_table: new_fd_table,
                    fd_flags: parent.fd_flags.clone(),
                    fd_limit: parent.fd_limit,
                    cwd: parent.cwd.clone(),
                    exe_path: parent.exe_path.clone(),
                    priority: parent.priority,
                    pgid: parent.pgid,
                    uid: parent.uid,
                    euid: parent.euid,
                    suid: parent.suid,
                    gid: parent.gid,
                    egid: parent.egid,
                    sgid: parent.sgid,
                    umask: parent.umask,
                    signals: SignalFlags::empty(),
                    sigactions: parent.sigactions,
                    sigmask: parent.sigmask,
                    robust_list: 0,
                    alarm_deadline_us: None,
                    time_namespace: parent.time_namespace_for_children,
                    time_namespace_for_children: parent.time_namespace_for_children,
                    heap_bottom: parent.heap_bottom,
                    program_brk: parent.program_brk,
                    next_mmap: parent.next_mmap,
                    next_linux_tid: pid_value + 1,
                    mmap_files: parent.mmap_files.clone(),
                    tasks: Vec::new(),
                    task_res_allocator: RecycleAllocator::new(),
                    mutex_list: Vec::new(),
                    semaphore_list: Vec::new(),
                    condvar_list: Vec::new(),
                    managed_root: false,
                })
            },
        });
        // add child
        parent.children.push(Arc::clone(&child));
        // create main thread of child process
        let task = Arc::new(TaskControlBlock::new(
            Arc::clone(&child),
            parent
                .get_task(0)
                .inner_exclusive_access()
                .res
                .as_ref()
                .unwrap()
                .ustack_base(),
            // here we do not allocate trap_cx or ustack again
            // but mention that we allocate a new kstack here
            false,
        ));
        // attach task to child process
        let mut child_inner = child.inner_exclusive_access();
        child_inner.tasks.push(Some(Arc::clone(&task)));
        drop(child_inner);
        // modify kstack_top in trap_cx of this thread
        let task_inner = task.inner_exclusive_access();
        let trap_cx = task_inner.get_trap_cx();
        trap_cx.set_kernel_sp(task.kstack.get_top());
        drop(task_inner);
        insert_into_pid2process(child.getpid(), Arc::clone(&child));
        // add this thread to scheduler
        add_task(task);
        child
    }
    /// get pid
    pub fn getpid(&self) -> usize {
        self.pid.0
    }
}

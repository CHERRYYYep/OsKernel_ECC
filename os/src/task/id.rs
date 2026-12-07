//! Allocator for pid, task user resource, kernel stack using a simple recycle strategy.

use super::ProcessControlBlock;
#[cfg(not(target_arch = "loongarch64"))]
use crate::config::TRAMPOLINE;
use crate::config::{KERNEL_STACK_SIZE, PAGE_SIZE, TRAP_CONTEXT_BASE, USER_STACK_SIZE};
#[cfg(target_arch = "loongarch64")]
use crate::mm::{frame_alloc_contiguous, FrameTracker};
#[cfg(not(target_arch = "loongarch64"))]
use crate::mm::KERNEL_SPACE;
use crate::mm::{MapPermission, PhysPageNum, VirtAddr};
use crate::sync::UPSafeCell;
use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};
use lazy_static::*;

/// Allocator with a simple recycle strategy
pub struct RecycleAllocator {
    current: usize,
    recycled: Vec<usize>,
}

impl RecycleAllocator {
    /// Create a new allocator
    pub fn new() -> Self {
        RecycleAllocator {
            current: 0,
            recycled: Vec::new(),
        }
    }
    /// allocate a new item
    pub fn alloc(&mut self) -> usize {
        if let Some(id) = self.recycled.pop() {
            id
        } else {
            self.current += 1;
            self.current - 1
        }
    }
    /// deallocate an item
    pub fn dealloc(&mut self, id: usize) {
        assert!(id < self.current);
        assert!(
            !self.recycled.iter().any(|i| *i == id),
            "id {} has been deallocated!",
            id
        );
        self.recycled.push(id);
    }
}

lazy_static! {
    /// Glocal allocator for pid
    static ref PID_ALLOCATOR: UPSafeCell<RecycleAllocator> =
        unsafe { UPSafeCell::new(RecycleAllocator::new()) };
    /// Reserve pid 0 for the kernel idle flow so user processes start at pid 1.
    static ref IDLE_PID_HANDLE: PidHandle = PidHandle(PID_ALLOCATOR.exclusive_access().alloc());
    /// Reserve pid 1 so LTP test processes are not mistaken for init by libc helpers.
    static ref INIT_PID_HANDLE: PidHandle = PidHandle(PID_ALLOCATOR.exclusive_access().alloc());
}

#[cfg(not(target_arch = "loongarch64"))]
lazy_static! {
    /// Global allocator for mapped kernel stacks (RISC-V 64).
    static ref KSTACK_ALLOCATOR: UPSafeCell<RecycleAllocator> =
        unsafe { UPSafeCell::new(RecycleAllocator::new()) };
}

/// The idle task's pid is 0
pub const IDLE_PID: usize = 0;

/// A handle to a pid
pub struct PidHandle(pub usize);

/// Allocate a pid for a process
pub fn pid_alloc() -> PidHandle {
    PidHandle(PID_ALLOCATOR.exclusive_access().alloc())
}

/// Initialize the reserved idle pid (`0`) so the first user process receives
/// standard Linux PID `1`.
pub fn init_idle_pid() {
    lazy_static::initialize(&IDLE_PID_HANDLE);
}

/// Reserve PID `1` for automated LTP/competition test-runner suites so test
/// child processes are not mistaken for `/sbin/init` by libc helpers.
pub fn reserve_init_pid() {
    lazy_static::initialize(&INIT_PID_HANDLE);
}

impl Drop for PidHandle {
    fn drop(&mut self) {
        // trace!("drop pid {}", self.0);
        PID_ALLOCATOR.exclusive_access().dealloc(self.0);
    }
}

/// Return (bottom, top) of a kernel stack in kernel space (RISC-V 64).
#[cfg(not(target_arch = "loongarch64"))]
pub fn kernel_stack_position(kstack_id: usize) -> (usize, usize) {
    let top = TRAMPOLINE - kstack_id * (KERNEL_STACK_SIZE + PAGE_SIZE);
    let bottom = top - KERNEL_STACK_SIZE;
    (bottom, top)
}

/// Kernel stack for a task.
///
/// - On RISC-V 64, mapped into shared `KERNEL_SPACE` `L2[511]`.
/// - On LoongArch64, backed directly by contiguous physical frames accessed
///   through hardware `DMW1` (`0x9000_0000_xxxx_xxxx`) with zero page tables.
#[cfg(not(target_arch = "loongarch64"))]
pub struct KernelStack(pub usize);

/// Kernel stack for a LoongArch64 task backed directly by `DMW1` frames.
#[cfg(target_arch = "loongarch64")]
pub struct KernelStack {
    frames: Vec<FrameTracker>,
}

/// Allocate a kernel stack for a task.
pub fn kstack_alloc() -> KernelStack {
    #[cfg(target_arch = "loongarch64")]
    {
        let page_count = KERNEL_STACK_SIZE / PAGE_SIZE;
        let frames = frame_alloc_contiguous(page_count)
            .expect("failed to allocate contiguous LoongArch64 kernel stack frames");
        KernelStack { frames }
    }
    #[cfg(not(target_arch = "loongarch64"))]
    {
        let kstack_id = KSTACK_ALLOCATOR.exclusive_access().alloc();
        let (kstack_bottom, kstack_top) = kernel_stack_position(kstack_id);
        KERNEL_SPACE.exclusive_access().insert_framed_area(
            kstack_bottom.into(),
            kstack_top.into(),
            MapPermission::R | MapPermission::W,
        );
        KernelStack(kstack_id)
    }
}

#[cfg(not(target_arch = "loongarch64"))]
impl Drop for KernelStack {
    fn drop(&mut self) {
        let (kernel_stack_bottom, _) = kernel_stack_position(self.0);
        let kernel_stack_bottom_va: VirtAddr = kernel_stack_bottom.into();
        KERNEL_SPACE
            .exclusive_access()
            .remove_area_with_start_vpn(kernel_stack_bottom_va.into());
        KSTACK_ALLOCATOR.exclusive_access().dealloc(self.0);
    }
}

impl KernelStack {
    /// Push a variable of type T into the top of the KernelStack and return its raw pointer
    #[allow(unused)]
    pub fn push_on_top<T>(&self, value: T) -> *mut T
    where
        T: Sized,
    {
        let kernel_stack_top = self.get_top();
        let ptr_mut = (kernel_stack_top - core::mem::size_of::<T>()) as *mut T;
        unsafe {
            *ptr_mut = value;
        }
        ptr_mut
    }
    /// Return the active top address of this kernel stack for context switching and trap entry.
    pub fn get_top(&self) -> usize {
        #[cfg(target_arch = "loongarch64")]
        {
            let top_ppn = self.frames.last().expect("kernel stack must be non-empty").ppn;
            let top_pa = (top_ppn.0 + 1) * PAGE_SIZE;
            return crate::arch::paging::phys_to_kernel_addr(top_pa);
        }
        #[cfg(not(target_arch = "loongarch64"))]
        {
            let (_, kernel_stack_top) = kernel_stack_position(self.0);
            kernel_stack_top
        }
    }
}

/// User Resource for a task
pub struct TaskUserRes {
    /// task id
    pub tid: usize,
    /// Linux-visible thread id.
    pub linux_tid: usize,
    /// user stack base
    pub ustack_base: usize,
    /// process belongs to
    pub process: Weak<ProcessControlBlock>,
}
/// Return the bottom addr (low addr) of the trap context for a task
fn trap_cx_bottom_from_tid(tid: usize) -> usize {
    TRAP_CONTEXT_BASE - tid * PAGE_SIZE
}
/// Return the bottom addr (high addr) of the user stack for a task
fn ustack_bottom_from_tid(ustack_base: usize, tid: usize) -> usize {
    ustack_base + tid * (PAGE_SIZE + USER_STACK_SIZE)
}

impl TaskUserRes {
    /// Create a new TaskUserRes (Task User Resource)
    pub fn new(
        process: Arc<ProcessControlBlock>,
        ustack_base: usize,
        alloc_user_res: bool,
    ) -> Self {
        let (tid, linux_tid) = {
            let mut process_inner = process.inner_exclusive_access();
            let tid = process_inner.alloc_tid();
            let linux_tid = if tid == 0 {
                process.getpid()
            } else {
                process_inner.alloc_linux_tid()
            };
            (tid, linux_tid)
        };
        let task_user_res = Self {
            tid,
            linux_tid,
            ustack_base,
            process: Arc::downgrade(&process),
        };
        if alloc_user_res {
            task_user_res.alloc_user_res();
        }
        task_user_res
    }
    /// Fallibly allocate the user stack and trap-context pages for `(ustack_base, tid)`
    /// directly inside `memory_set` before committing a new process image.
    pub fn try_alloc_in_memory_set(
        memory_set: &mut crate::mm::MemorySet,
        ustack_base: usize,
        tid: usize,
    ) -> bool {
        let Some(ustack_offset) = tid.checked_mul(PAGE_SIZE + USER_STACK_SIZE) else {
            return false;
        };
        let Some(ustack_bottom) = ustack_base.checked_add(ustack_offset) else {
            return false;
        };
        let Some(ustack_top) = ustack_bottom.checked_add(USER_STACK_SIZE) else {
            return false;
        };
        if crate::arch::paging::overlaps_reserved_kernel_va(ustack_bottom, ustack_top) {
            return false;
        }
        let Some(trap_cx_offset) = tid.checked_mul(PAGE_SIZE) else {
            return false;
        };
        let Some(trap_cx_bottom) = TRAP_CONTEXT_BASE.checked_sub(trap_cx_offset) else {
            return false;
        };
        let Some(trap_cx_top) = trap_cx_bottom.checked_add(PAGE_SIZE) else {
            return false;
        };
        if !memory_set.try_insert_framed_area(
            ustack_bottom.into(),
            ustack_top.into(),
            MapPermission::R | MapPermission::W | MapPermission::U,
        ) {
            return false;
        }
        if !memory_set.try_insert_framed_area(
            trap_cx_bottom.into(),
            trap_cx_top.into(),
            MapPermission::R | MapPermission::W,
        ) {
            memory_set.remove_area_with_start_vpn(VirtAddr::from(ustack_bottom).floor());
            return false;
        }
        true
    }

    /// Allocate user resource for a task
    pub fn alloc_user_res(&self) {
        let process = self.process.upgrade().unwrap();
        let mut process_inner = process.inner_exclusive_access();
        assert!(
            Self::try_alloc_in_memory_set(
                &mut process_inner.memory_set,
                self.ustack_base,
                self.tid
            ),
            "TaskUserRes::alloc_user_res out of memory or invalid range"
        );
    }
    /// Deallocate user resource for a task
    fn dealloc_user_res(&self) {
        // dealloc tid
        let process = self.process.upgrade().unwrap();
        let mut process_inner = process.inner_exclusive_access();
        // dealloc ustack manually
        let ustack_bottom_va: VirtAddr = ustack_bottom_from_tid(self.ustack_base, self.tid).into();
        process_inner
            .memory_set
            .remove_area_with_start_vpn(ustack_bottom_va.into());
        // dealloc trap_cx manually
        let trap_cx_bottom_va: VirtAddr = trap_cx_bottom_from_tid(self.tid).into();
        process_inner
            .memory_set
            .remove_area_with_start_vpn(trap_cx_bottom_va.into());
    }

    #[allow(unused)]
    /// alloc task id
    pub fn alloc_tid(&mut self) {
        self.tid = self
            .process
            .upgrade()
            .unwrap()
            .inner_exclusive_access()
            .alloc_tid();
    }
    /// dealloc task id
    pub fn dealloc_tid(&self) {
        let process = self.process.upgrade().unwrap();
        let mut process_inner = process.inner_exclusive_access();
        process_inner.dealloc_tid(self.tid);
    }
    /// The physical page number(ppn) of the trap context for a task with tid
    pub fn trap_cx_ppn(&self) -> PhysPageNum {
        let process = self.process.upgrade().unwrap();
        let process_inner = process.inner_exclusive_access();
        let trap_cx_bottom_va: VirtAddr = trap_cx_bottom_from_tid(self.tid).into();
        process_inner
            .memory_set
            .translate(trap_cx_bottom_va.into())
            .unwrap()
            .ppn()
    }
    /// the bottom addr (low addr) of the user stack for a task
    pub fn ustack_base(&self) -> usize {
        self.ustack_base
    }
    /// the top addr (high addr) of the user stack for a task
    pub fn ustack_top(&self) -> usize {
        ustack_bottom_from_tid(self.ustack_base, self.tid) + USER_STACK_SIZE
    }
}

impl Drop for TaskUserRes {
    fn drop(&mut self) {
        self.dealloc_tid();
        self.dealloc_user_res();
    }
}

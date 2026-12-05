use crate::task::current_task;

/// Linux `gettid(2)` syscall.
pub fn sys_gettid() -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_gettid",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    current_task()
        .unwrap()
        .inner_exclusive_access()
        .res
        .as_ref()
        .unwrap()
        .linux_tid as isize
}

/// Linux `set_tid_address(2)` syscall.
pub fn sys_set_tid_address(tidptr: usize) -> isize {
    let task = current_task().unwrap();
    let mut task_inner = task.inner_exclusive_access();
    task_inner.clear_child_tid = tidptr;
    task_inner.res.as_ref().unwrap().linux_tid as isize
}

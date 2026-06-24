use crate::mm::{translated_ref, VirtAddr};
use crate::sync::UPSafeCell;
use crate::sync::{Condvar, Mutex, MutexBlocking, MutexSpin, Semaphore};
use crate::task::{
    block_current_and_run_next, current_process, current_task, current_user_token, wakeup_task,
    TaskControlBlock,
};
use crate::timer::{add_timer, get_time_us, remove_timer};
use alloc::collections::{BTreeMap, VecDeque};
use alloc::sync::Arc;
use lazy_static::*;

const FUTEX_WAIT: usize = 0;
const FUTEX_WAKE: usize = 1;
const FUTEX_WAIT_BITSET: usize = 9;
const FUTEX_WAKE_BITSET: usize = 10;
const FUTEX_PRIVATE_FLAG: usize = 128;
const FUTEX_CLOCK_REALTIME: usize = 256;
const FUTEX_CMD_MASK: usize = !(FUTEX_PRIVATE_FLAG | FUTEX_CLOCK_REALTIME);
const EAGAIN: isize = -11;
const EINVAL: isize = -22;
const ETIMEDOUT: isize = -110;

#[repr(C)]
struct FutexTimeSpec {
    sec: usize,
    nsec: usize,
}

lazy_static! {
    static ref FUTEX_WAITERS: UPSafeCell<BTreeMap<usize, VecDeque<Arc<TaskControlBlock>>>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
}

/// Wake up to `limit` tasks sleeping on a futex word.
pub fn wake_futex_waiters(uaddr: usize, limit: usize) -> usize {
    let mut woke = 0usize;
    let mut waiters = FUTEX_WAITERS.exclusive_access();
    if let Some(queue) = waiters.get_mut(&uaddr) {
        while woke < limit {
            let Some(task) = queue.pop_front() else {
                break;
            };
            wakeup_task(task);
            woke += 1;
        }
        if queue.is_empty() {
            waiters.remove(&uaddr);
        }
    }
    woke
}

fn remove_futex_waiter(uaddr: usize, task: &Arc<TaskControlBlock>) -> bool {
    let mut waiters = FUTEX_WAITERS.exclusive_access();
    let Some(queue) = waiters.get_mut(&uaddr) else {
        return false;
    };
    let removed = if let Some(pos) = queue
        .iter()
        .position(|waiter| Arc::as_ptr(waiter) == Arc::as_ptr(task))
    {
        queue.remove(pos);
        true
    } else {
        false
    };
    if queue.is_empty() {
        waiters.remove(&uaddr);
    }
    removed
}

fn read_futex_word(token: usize, uaddr: usize) -> Option<i32> {
    if uaddr == 0 || uaddr % core::mem::size_of::<i32>() != 0 {
        return None;
    }
    Some(*translated_ref(token, uaddr as *const i32))
}

fn futex_timespec_us(ts: &FutexTimeSpec, round_up: bool) -> Option<usize> {
    if ts.nsec >= 1_000_000_000 {
        return None;
    }
    let usec = if round_up {
        (ts.nsec.saturating_add(999)) / 1000
    } else {
        ts.nsec / 1000
    };
    Some(ts.sec.saturating_mul(1_000_000).saturating_add(usec))
}

fn monotonic_offset_us() -> isize {
    current_process()
        .inner_exclusive_access()
        .time_namespace
        .monotonic_offset_sec
        .saturating_mul(1_000_000)
}

fn raw_deadline_from_monotonic(deadline_us: usize) -> usize {
    (deadline_us as isize)
        .saturating_sub(monotonic_offset_us())
        .max(0) as usize
}

fn us_to_timer_ms(deadline_us: usize) -> usize {
    deadline_us.saturating_add(999) / 1000
}

/// Minimal Linux-compatible futex syscall.
///
/// This implementation is intentionally conservative: it supports the WAIT
/// and WAKE operations used by libc synchronization probes and LTP
/// checkpoints. More advanced futex commands are rejected with `EINVAL`.
pub fn sys_futex(
    uaddr: usize,
    futex_op: usize,
    val: usize,
    timeout: usize,
    _uaddr2: usize,
    _val3: usize,
) -> isize {
    let token = current_user_token();
    if VirtAddr::from(uaddr).0 % core::mem::size_of::<i32>() != 0 {
        return EINVAL;
    }
    match futex_op & FUTEX_CMD_MASK {
        FUTEX_WAIT | FUTEX_WAIT_BITSET => {
            let Some(word) = read_futex_word(token, uaddr) else {
                return EINVAL;
            };
            if word != val as i32 {
                return EAGAIN;
            }
            let wait_op = futex_op & FUTEX_CMD_MASK;
            let deadline_ms = if timeout == 0 {
                None
            } else {
                let ts = translated_ref(token, timeout as *const FutexTimeSpec);
                let Some(ts_us) = futex_timespec_us(ts, wait_op != FUTEX_WAIT_BITSET) else {
                    return EINVAL;
                };
                if ts_us == 0 {
                    return ETIMEDOUT;
                }
                let deadline_us = if wait_op == FUTEX_WAIT_BITSET {
                    if (futex_op & FUTEX_CLOCK_REALTIME) != 0 {
                        ts_us
                    } else {
                        raw_deadline_from_monotonic(ts_us)
                    }
                } else {
                    get_time_us().saturating_add(ts_us)
                };
                if deadline_us <= get_time_us() {
                    if wait_op == FUTEX_WAIT_BITSET {
                        return ETIMEDOUT;
                    }
                }
                Some(us_to_timer_ms(deadline_us))
            };
            if timeout != 0 {
                if let Some(deadline) = deadline_ms {
                    add_timer(deadline, current_task().unwrap());
                }
            }
            let task = current_task().unwrap();
            {
                let mut waiters = FUTEX_WAITERS.exclusive_access();
                waiters
                    .entry(uaddr)
                    .or_insert_with(VecDeque::new)
                    .push_back(Arc::clone(&task));
            }
            block_current_and_run_next();
            if deadline_ms.is_some() && remove_futex_waiter(uaddr, &task) {
                ETIMEDOUT
            } else {
                if deadline_ms.is_some() {
                    remove_timer(Arc::clone(&task));
                }
                0
            }
        }
        FUTEX_WAKE | FUTEX_WAKE_BITSET => {
            wake_futex_waiters(uaddr, val) as isize
        }
        _ => EINVAL,
    }
}
/// mutex create syscall
pub fn sys_mutex_create(blocking: bool) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_mutex_create",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let mutex: Option<Arc<dyn Mutex>> = if !blocking {
        Some(Arc::new(MutexSpin::new()))
    } else {
        Some(Arc::new(MutexBlocking::new()))
    };
    let mut process_inner = process.inner_exclusive_access();
    if let Some(id) = process_inner
        .mutex_list
        .iter()
        .enumerate()
        .find(|(_, item)| item.is_none())
        .map(|(id, _)| id)
    {
        process_inner.mutex_list[id] = mutex;
        id as isize
    } else {
        process_inner.mutex_list.push(mutex);
        process_inner.mutex_list.len() as isize - 1
    }
}
/// mutex lock syscall
pub fn sys_mutex_lock(mutex_id: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_mutex_lock",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let process_inner = process.inner_exclusive_access();
    let mutex = Arc::clone(process_inner.mutex_list[mutex_id].as_ref().unwrap());
    drop(process_inner);
    drop(process);
    mutex.lock();
    0
}
/// mutex unlock syscall
pub fn sys_mutex_unlock(mutex_id: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_mutex_unlock",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let process_inner = process.inner_exclusive_access();
    let mutex = Arc::clone(process_inner.mutex_list[mutex_id].as_ref().unwrap());
    drop(process_inner);
    drop(process);
    mutex.unlock();
    0
}
/// semaphore create syscall
pub fn sys_semaphore_create(res_count: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_semaphore_create",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let mut process_inner = process.inner_exclusive_access();
    let id = if let Some(id) = process_inner
        .semaphore_list
        .iter()
        .enumerate()
        .find(|(_, item)| item.is_none())
        .map(|(id, _)| id)
    {
        process_inner.semaphore_list[id] = Some(Arc::new(Semaphore::new(res_count)));
        id
    } else {
        process_inner
            .semaphore_list
            .push(Some(Arc::new(Semaphore::new(res_count))));
        process_inner.semaphore_list.len() - 1
    };
    id as isize
}
/// semaphore up syscall
pub fn sys_semaphore_up(sem_id: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_semaphore_up",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let process_inner = process.inner_exclusive_access();
    let sem = Arc::clone(process_inner.semaphore_list[sem_id].as_ref().unwrap());
    drop(process_inner);
    sem.up();
    0
}
/// semaphore down syscall
pub fn sys_semaphore_down(sem_id: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_semaphore_down",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let process_inner = process.inner_exclusive_access();
    let sem = Arc::clone(process_inner.semaphore_list[sem_id].as_ref().unwrap());
    drop(process_inner);
    sem.down();
    0
}
/// condvar create syscall
pub fn sys_condvar_create() -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_condvar_create",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let mut process_inner = process.inner_exclusive_access();
    let id = if let Some(id) = process_inner
        .condvar_list
        .iter()
        .enumerate()
        .find(|(_, item)| item.is_none())
        .map(|(id, _)| id)
    {
        process_inner.condvar_list[id] = Some(Arc::new(Condvar::new()));
        id
    } else {
        process_inner
            .condvar_list
            .push(Some(Arc::new(Condvar::new())));
        process_inner.condvar_list.len() - 1
    };
    id as isize
}
/// condvar signal syscall
pub fn sys_condvar_signal(condvar_id: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_condvar_signal",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let process_inner = process.inner_exclusive_access();
    let condvar = Arc::clone(process_inner.condvar_list[condvar_id].as_ref().unwrap());
    drop(process_inner);
    condvar.signal();
    0
}
/// condvar wait syscall
pub fn sys_condvar_wait(condvar_id: usize, mutex_id: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_condvar_wait",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let process_inner = process.inner_exclusive_access();
    let condvar = Arc::clone(process_inner.condvar_list[condvar_id].as_ref().unwrap());
    let mutex = Arc::clone(process_inner.mutex_list[mutex_id].as_ref().unwrap());
    drop(process_inner);
    condvar.wait(mutex);
    0
}
/// enable deadlock detection syscall
///
/// YOUR JOB: Implement deadlock detection, but might not all in this syscall
pub fn sys_enable_deadlock_detect(_enabled: usize) -> isize {
    trace!("kernel: sys_enable_deadlock_detect NOT IMPLEMENTED");
    -1
}

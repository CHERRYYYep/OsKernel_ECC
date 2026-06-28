//! Timer-related functionality shared by architecture backends.

use crate::arch::platform::{read_timer, set_timer, CLOCK_FREQ};
#[cfg(not(target_arch = "loongarch64"))]
use crate::sync::UPSafeCell;
#[cfg(not(target_arch = "loongarch64"))]
use crate::task::{current_task, wakeup_task, TaskControlBlock};
#[cfg(not(target_arch = "loongarch64"))]
use alloc::collections::BinaryHeap;
#[cfg(not(target_arch = "loongarch64"))]
use alloc::sync::Arc;
#[cfg(not(target_arch = "loongarch64"))]
use core::cmp::Ordering;
#[cfg(not(target_arch = "loongarch64"))]
use lazy_static::*;
/// The number of ticks per second
const TICKS_PER_SEC: usize = 100;
/// The number of milliseconds per second
const MSEC_PER_SEC: usize = 1000;
/// The number of microseconds per second
#[allow(dead_code)]
const MICRO_PER_SEC: usize = 1_000_000;

/// Get the current time in ticks
pub fn get_time() -> usize {
    read_timer()
}

/// Get the current time in milliseconds
pub fn get_time_ms() -> usize {
    read_timer() * MSEC_PER_SEC / CLOCK_FREQ
}

/// get current time in microseconds
#[cfg(not(target_arch = "loongarch64"))]
pub fn get_time_us() -> usize {
    let raw = ((read_timer() as u128) * (MICRO_PER_SEC as u128) / (CLOCK_FREQ as u128)) as usize;
    let mut last = LAST_TIME_US.exclusive_access();
    if raw > *last {
        *last = raw;
    } else {
        *last += 1;
    }
    *last
}

/// get current time in microseconds
#[cfg(target_arch = "loongarch64")]
pub fn get_time_us() -> usize {
    ((read_timer() as u128) * (MICRO_PER_SEC as u128) / (CLOCK_FREQ as u128)) as usize
}

/// Set the next timer interrupt
pub fn set_next_trigger() {
    set_timer(get_time() + CLOCK_FREQ / TICKS_PER_SEC);
}

/// condvar for timer
#[cfg(not(target_arch = "loongarch64"))]
pub struct TimerCondVar {
    /// The time when the timer expires, in milliseconds
    pub expire_ms: usize,
    /// The task to be woken up when the timer expires
    pub task: Arc<TaskControlBlock>,
}

#[cfg(not(target_arch = "loongarch64"))]
impl PartialEq for TimerCondVar {
    fn eq(&self, other: &Self) -> bool {
        self.expire_ms == other.expire_ms
    }
}
#[cfg(not(target_arch = "loongarch64"))]
impl Eq for TimerCondVar {}

#[cfg(not(target_arch = "loongarch64"))]
impl PartialOrd for TimerCondVar {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        let a = -(self.expire_ms as isize);
        let b = -(other.expire_ms as isize);
        Some(a.cmp(&b))
    }
}

#[cfg(not(target_arch = "loongarch64"))]
impl Ord for TimerCondVar {
    fn cmp(&self, other: &Self) -> Ordering {
        self.partial_cmp(other).unwrap()
    }
}

#[cfg(not(target_arch = "loongarch64"))]
lazy_static! {
    /// TIMERS: global instance: set of timer condvars
    static ref TIMERS: UPSafeCell<BinaryHeap<TimerCondVar>> =
        unsafe { UPSafeCell::new(BinaryHeap::<TimerCondVar>::new()) };
    static ref LAST_TIME_US: UPSafeCell<usize> = unsafe { UPSafeCell::new(0) };
}

/// Add a timer
#[cfg(not(target_arch = "loongarch64"))]
pub fn add_timer(expire_ms: usize, task: Arc<TaskControlBlock>) {
    trace!(
        "kernel:pid[{}] add_timer",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    let mut timers = TIMERS.exclusive_access();
    timers.push(TimerCondVar { expire_ms, task });
}

/// Add a timer on LoongArch64.
#[cfg(target_arch = "loongarch64")]
pub fn add_timer(_expire_ms: usize, _task: alloc::sync::Arc<crate::task::TaskControlBlock>) {}

/// Remove a timer
#[cfg(not(target_arch = "loongarch64"))]
pub fn remove_timer(task: Arc<TaskControlBlock>) {
    //trace!("kernel:pid[{}] remove_timer", current_task().unwrap().process.upgrade().unwrap().getpid());
    trace!("kernel: remove_timer");
    let mut timers = TIMERS.exclusive_access();
    let mut temp = BinaryHeap::<TimerCondVar>::new();
    for condvar in timers.drain() {
        if Arc::as_ptr(&task) != Arc::as_ptr(&condvar.task) {
            temp.push(condvar);
        }
    }
    timers.clear();
    timers.append(&mut temp);
    trace!("kernel: remove_timer END");
}

/// Remove a timer on LoongArch64.
#[cfg(target_arch = "loongarch64")]
pub fn remove_timer(_task: alloc::sync::Arc<crate::task::TaskControlBlock>) {}

/// Check if the timer has expired
#[cfg(not(target_arch = "loongarch64"))]
pub fn check_timer() {
    trace!(
        "kernel:pid[{}] check_timer",
        current_task().unwrap().process.upgrade().unwrap().getpid()
    );
    let current_ms = get_time_ms();
    let mut timers = TIMERS.exclusive_access();
    while let Some(timer) = timers.peek() {
        if timer.expire_ms <= current_ms {
            wakeup_task(Arc::clone(&timer.task));
            timers.pop();
        } else {
            break;
        }
    }
}

/// Check timer expirations on LoongArch64.
#[cfg(target_arch = "loongarch64")]
pub fn check_timer() {}

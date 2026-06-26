# 系统调用

## 分发入口

系统调用统一在 `os/src/syscall/mod.rs` 中定义和分发：

```rust
pub fn syscall(syscall_id: usize, args: [usize; 6]) -> isize
```

用户态通过 RISC-V `ecall` 进入内核：

```text
a7: syscall number
a0-a5: arguments
a0: return value
```

未实现的 syscall 返回：

```text
-38  # ENOSYS
```

## 文件系统相关

当前分发入口覆盖的文件系统接口包括：

```text
dup, dup3, fcntl, ioctl,
getcwd, chdir, fchdir,
faccessat, faccessat2,
mknodat, mkdirat,
symlinkat, linkat, renameat, renameat2, unlinkat,
openat, close, pipe,
getdents64, lseek,
read, write, readv, writev,
pread64, pwrite64, sendfile,
readlinkat, newfstatat, fstat,
utimensat,
mount, umount2,
statfs, fstatfs,
truncate, ftruncate,
fchmod, fchmodat, fchown, fchownat,
umask, statx
```

文件系统实现以 LTP/BusyBox 兼容为目标，部分接口是最小语义适配。

## 进程与线程

```text
exit, exit_group,
sched_yield,
clone, execve, wait4,
spawn,
getpid, getppid, gettid,
set_tid_address,
setpgid, getpgid, setsid, getsid,
unshare, setns,
setpriority,
thread_create, waittid
```

`clone` 是当前 fork/thread 创建的主要入口，`execve` 会替换当前进程地址空间并重新构造用户栈。

## 内存管理

```text
brk/sbrk,
mmap,
munmap,
mprotect
```

匿名 mmap 支持 lazy page fault，文件映射支持从 `File::snapshot()` 取初始内容，部分 shared mapping 会在 `munmap` 时尝试写回 overlay 文件。

## 时间

```text
nanosleep,
gettimeofday,
clock_gettime,
clock_getres,
clock_nanosleep,
setitimer,
times
```

timer interrupt 驱动调度抢占、sleep 唤醒和 `ITIMER_REAL` alarm。

## 信号

```text
kill,
tkill,
tgkill,
rt_sigaction,
rt_sigsuspend,
rt_sigprocmask,
rt_sigtimedwait,
rt_sigreturn
```

异常和外部请求会转化为进程信号，trap 返回用户态前会检查并处理待处理信号。

## 同步

```text
futex,
set_robust_list,
mutex_create,
mutex_lock,
mutex_unlock,
semaphore_create,
semaphore_up,
semaphore_down,
condvar_create,
condvar_signal,
condvar_wait,
enable_deadlock_detect
```

这些接口主要用于用户态线程库、LTP 和教学测试程序。

## UID/GID 与系统信息

```text
getuid, geteuid, getgid, getegid,
setuid, setgid, setreuid, setregid,
setresuid, getresuid,
setresgid, getresgid,
uname, sysinfo, syslog,
prlimit64, getrandom, membarrier
```

credential 字段保存在 `ProcessControlBlockInner` 中，用于 LTP 对 UID/GID 相关 ABI 的检查。

## Socket 兼容入口

当前分发入口包含：

```text
socket, bind, listen, accept, connect,
getsockname, sendto, recvfrom, setsockopt
```

这些接口用于兼容用户程序探测或最小测试需求，不代表完整网络协议栈已经实现。

## 自定义接口

```text
list_root
```

`list_root` 用于列出根目录条目，主要服务于本项目测试和调试。

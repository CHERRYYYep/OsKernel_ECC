# 任务管理与调度器

## 总览

任务管理代码位于 `os/src/task/`，核心对象为：

```text
ProcessControlBlock  # 进程控制块
TaskControlBlock     # 线程/任务控制块
TaskContext          # 内核调度上下文
TrapContext          # 用户 trap 上下文
```

进程拥有独立地址空间、文件描述符表、cwd、credential、信号状态、子进程列表和线程列表。线程拥有独立的内核栈、用户资源和调度状态。

## 调度模型

调度器维护 ready queue。当前任务可以通过以下路径让出 CPU：

1. 主动调用 `sched_yield`。
2. timer interrupt 触发抢占。
3. 等待 futex、timer、子进程或同步原语时阻塞。
4. 进程或线程退出。

核心调度函数包括：

```text
suspend_current_and_run_next()
block_current_and_run_next()
exit_current_and_run_next()
schedule()
run_tasks()
```

底层上下文切换由 `os/src/task/switch.S` 中的 `__switch` 完成。

## 进程生命周期

进程创建方式包括：

1. 内核 judge 直接从镜像读取 ELF 并 `spawn_root`。
2. 用户态通过 `clone`/`fork` 创建子进程。
3. 用户态通过 `execve` 替换当前进程地址空间。

主线程退出时，进程进入 zombie 状态，记录 exit code，唤醒父进程并清理线程资源。父进程通过 `wait4` 回收子进程。

## 文件描述符与当前目录

`ProcessControlBlockInner` 保存：

```text
fd_table
fd_flags
fd_limit
cwd
exe_path
```

这些字段支撑 `openat`、`fchdir`、`readlinkat("/proc/self/exe")`、`dup`、`fcntl`、`close`、`getdents64` 等接口。

## 信号

当前内核实现了基础 Linux signal 兼容：

```text
kill
tkill
tgkill
rt_sigaction
rt_sigprocmask
rt_sigsuspend
rt_sigtimedwait
rt_sigreturn
```

trap handler 在返回用户态前会检查当前进程待处理信号。page fault、illegal instruction、breakpoint 等异常会被转换为相应信号。

## 同步

内核支持：

1. futex：用于 Linux 用户态同步原语兼容。
2. mutex：内核维护的用户可见 mutex 对象。
3. semaphore：计数信号量。
4. condvar：条件变量。

相关实现位于 `os/src/syscall/sync.rs` 和 `os/src/sync/`。

## Judge 任务

自动评测流程位于 `os/src/task/judge.rs`。judge 不是普通 shell 脚本解释器，而是内核内置的测试调度器：

1. 扫描根目录、`/glibc`、`/musl` 下启用的测试脚本。
2. 对 LTP 脚本展开固定 `LTP_CASES` 列表。
3. 每个 case 单独创建进程运行。
4. 每个 case 前重置内存 overlay，避免文件系统临时改动互相污染。
5. case 退出后记录 exit code 并继续下一个 case。

# Basic 测试点优先级（来自 `judge/judge_basic.py`）

总分：102

## 高优先级（先做）
- `times` 6 分
- `getdents` 5 分
- `mount` 5 分
- `umount` 5 分

## 中优先级（第二批）
- `clone` 4 分
- `munmap` 4 分
- `openat` 4 分
- `pipe` 4 分
- `wait` 4 分
- `waitpid` 4 分
- `yield` 4 分

## 基础优先级（第三批）
- 3 分组：`brk`, `chdir`, `execve`, `fork`, `fstat`, `getpid`, `gettimeofday`, `mkdir`, `mmap`, `open`, `read`
- 2 分组：`close`, `dup2`, `dup`, `exit`, `getcwd`, `getppid`, `sleep`, `uname`, `unlink`, `write`

## 关键系统调用集合（来自 `doc/basic/oscomp_syscalls.md`）
- 进程：`clone`, `execve`, `wait4`, `exit`, `getpid`, `getppid`, `sched_yield`
- 文件系统：`openat`, `close`, `read`, `write`, `mkdirat`, `unlinkat`, `getcwd`, `getdents64`, `fstat`, `linkat`
- 内存：`brk`, `mmap`, `munmap`
- 时间：`gettimeofday`, `times`, `nanosleep`
- 其它：`pipe2`, `dup`, `dup3`, `mount`, `umount2`, `uname`

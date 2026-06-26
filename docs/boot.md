# 启动流程

## 入口路径

内核启动路径如下：

```text
OpenSBI
  -> os/src/entry.asm
  -> rust_main()
  -> mm::init()
  -> trap::init()
  -> timer init
  -> task init
  -> task::run_tasks()
  -> user space
```

QEMU 使用 `-bios default`，因此机器先进入 OpenSBI，再跳转到内核 ELF 入口。

## 汇编入口

`os/src/entry.asm` 负责最早期启动工作，主要完成：

1. 建立内核启动栈。
2. 跳转到 Rust 入口 `rust_main()`。

链接脚本 `os/src/linker.ld` 决定内核各段的地址布局，并导出 `stext`、`etext`、`srodata`、`erodata`、`sdata`、`edata`、`sbss_with_stack`、`ebss`、`ekernel`、`strampoline` 等符号供内存管理使用。

## Rust 入口

`rust_main()` 位于 `os/src/main.rs`，启动顺序为：

1. `clear_bss()` 清空 `.bss`。
2. 初始化日志。
3. `mm::init()` 初始化 heap allocator、frame allocator，并切换到内核页表。
4. `mm::remap_test()` 检查内核段权限映射。
5. `trap::init()` 设置 kernel trap entry。
6. `trap::enable_timer_interrupt()` 打开 S-mode timer interrupt。
7. `timer::set_next_trigger()` 设置第一次时钟中断。
8. `task::init_idle_pid()` 初始化 idle pid。
9. 根据 `OSKERNEL_RUN_SHELL` 选择自动 judge 或 BusyBox shell。
10. `task::run_tasks()` 进入调度循环。

## 用户态切换

用户态 trap 入口代码位于 `os/src/trap/trap.S`，映射到固定的 `TRAMPOLINE` 虚拟地址。用户态返回路径由 `trap_return()` 完成：

1. 设置 `stvec` 为 trampoline 上的用户 trap entry。
2. 取出当前用户页表 token。
3. 跳转到 trampoline 中的 `__restore`。
4. 恢复用户寄存器并执行 `sret` 返回 U-mode。

## 中断与异常

`trap_handler()` 处理以下主要来源：

1. `UserEnvCall`：读取 `a7` 中的 syscall number，并使用 `a0` 到 `a5` 作为参数。
2. page fault：尝试由 `MemorySet::handle_lazy_page_fault()` 处理 lazy mmap；无法处理时向当前进程投递 `SIGSEGV`。
3. illegal instruction：投递 `SIGILL`。
4. breakpoint：投递 `SIGABRT`。
5. supervisor timer interrupt：设置下一次 timer、检查进程 alarm 和软件 timer，然后触发调度。

来自 kernel mode 的 trap 会进入 `trap_from_kernel()` 并 panic，便于暴露内核错误。

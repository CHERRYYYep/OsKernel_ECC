# 体系结构层

## 目标架构

当前内核目标架构固定为：

```text
riscv64gc-unknown-none-elf
```

运行环境为 QEMU `virt` machine，内核在 OpenSBI 之后运行于 S-mode，用户程序运行于 U-mode。

## 地址空间

内核使用 RISC-V SV39 页表。主要常量定义在 `os/src/config.rs`：

```text
PAGE_SIZE = 0x1000
KERNEL_STACK_SIZE = 8 KiB
USER_STACK_SIZE = 256 KiB
KERNEL_HEAP_SIZE = 64 MiB
MEMORY_END = 0x88000000
TRAMPOLINE = usize::MAX - PAGE_SIZE + 1
TRAP_CONTEXT_BASE = TRAMPOLINE - PAGE_SIZE
```

内核页表由 `MemorySet::new_kernel()` 构造，并在 `mm::init()` 中激活。

## QEMU virt 平台

板级配置位于 `os/src/boards/qemu.rs`。当前依赖的主要设备包括：

1. SBI console，用于字符输入输出。
2. SBI timer，用于时钟中断。
3. virtio-blk MMIO 设备，用于访问测试镜像。
4. QEMU exit device，用于在评测流程完成后退出模拟器。

virtio-blk 使用固定 MMIO 地址：

```text
0x1000_1000: judge ext4 disk
0x1000_2000: optional easy-fs disk
```

## Trap 与上下文切换

体系结构相关的高风险代码集中在：

```text
os/src/trap/trap.S
os/src/trap/context.rs
os/src/task/switch.S
os/src/task/context.rs
```

`TrapContext` 保存用户态 trap 现场，`TaskContext` 保存内核任务调度现场。trap 返回通过 trampoline 代码恢复用户寄存器和用户页表，context switch 通过 `__switch` 在内核栈之间切换。

## ABI 约定

系统调用遵循 Linux/RISC-V ABI：

```text
a7: syscall number
a0-a5: syscall arguments
a0: return value
```

成功通常返回非负值，错误返回负 errno，例如未实现系统调用返回 `-38` (`ENOSYS`)。

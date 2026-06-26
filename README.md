# OsKernel_ECC

OsKernel_ECC 是一个使用 Rust 编写的 RISC-V 64 位教学型操作系统内核，目标平台为 `riscv64gc-unknown-none-elf`。内核运行在 QEMU `virt` 机器的裸机环境中，采用 `#![no_std]` 和 `#![no_main]`，通过 OpenSBI 进入 S-mode 后完成内存、trap、调度器、文件系统和系统调用初始化。

本仓库当前重点面向全国大学生操作系统比赛内核赛道的 RISC-V 测试镜像适配。内核可以从 ext4 格式的 `sdcard-rv.img` 读取测试程序，自动调度 BusyBox、LTP 等测试入口，并输出符合评测脚本识别习惯的运行日志。

[项目文档目录](docs/content.md)

## 完成情况

### 构建与运行

- 根目录 `Makefile` 是最终评测入口，`make all` 会构建 release 内核并生成 `kernel-rv` 与 `kernel-la`。
- 默认 target 为 `riscv64gc-unknown-none-elf`，链接脚本为 `os/src/linker.ld`。
- 当前完整评测路径仍只有 RISC-V 64。`kernel-la` 是独立构建的真实 LoongArch64 ELF，可在 LoongArch QEMU `virt` 上启动到早期内核初始化稳定点并 halt；它不表示已经支持 LoongArch 用户态或评测路径。
- `make run` 会使用 QEMU `virt` 机器启动内核，并默认挂载根目录下的 `sdcard-rv.img`。当前 `Makefile` 的运行目标会设置 `OSKERNEL_RUN_SHELL=1`，因此 `make run` 进入 `/musl/busybox sh -i` 交互 shell。
- 普通 `make all` 构建不设置 `OSKERNEL_RUN_SHELL`，产出的 `target/riscv64gc-unknown-none-elf/release/os` 和 `kernel-rv` 会进入自动 judge 流程；`kernel-la` 只执行 LoongArch64 早期启动日志。

### 架构边界

仓库已经建立 `os/src/arch/` 抽象层骨架，当前包含 `riscv64` 后端和早期 `loongarch64` 后端。上层 RISC-V 代码通过 `arch::platform`、`arch::riscv64::trap`、`arch::riscv64::switch` 和 `arch::riscv64::paging` 访问已隔离的 RISC-V/QEMU/OpenSBI/SV39 入口；旧的 `sbi`、`config`、`task::switch` 等模块仍保留兼容 re-export，避免一次性改变既有 public API。

LoongArch64 后端当前包含 linker script、entry 汇编、早期 UART、`.bss` 清理、early heap、最小 trap、timer/shutdown 占位接口、paging 状态桩和 context switch 链接骨架。继续完善 LoongArch 时，必须补齐 trap return、真实 timer/shutdown、页表/TLB、driver、scheduler/user mode 接入、QEMU 启动参数固化，以及 ABI 验证。当前没有 LoongArch 用户态 ELF 加载 ABI 或 LoongArch 评测路径。

### 用户态程序运行

内核支持从 ext4 评测镜像中加载 RISC-V ELF 用户程序，并兼容静态 ELF 与带 `PT_INTERP` 的动态链接 ELF。当前 judge 逻辑会扫描镜像中的测试脚本，针对启用的测试组逐个创建用户进程运行。

目前默认启用的测试脚本为：

```text
basic_testcode.sh
busybox_testcode.sh
ltp_testcode.sh
lua_testcode.sh
libctest_testcode.sh
```

默认启用的 LTP ABI 组为：

```text
musl
```

LTP case 由内核中的 `os/src/task/judge.rs` 固定枚举，逐个运行 `/musl/ltp/testcases/bin/<case>`。每个 case 运行前输出 `RUN LTP CASE <case>`，结束后输出 `FAIL LTP CASE <case> : <exit_code>`；其中 `: 0` 表示该 case 进程退出码为 0，`FAIL` 是固定日志前缀，不等同于测试失败。

### OS 核心功能支持

#### 内存管理

1. 使用 SV39 页表管理内核地址空间与用户地址空间。
2. 支持 frame allocator、kernel heap allocator 和按段映射的内核空间初始化。
3. 支持 ELF 装载、用户栈构造、auxv 构造、动态链接器映射和 TLS 初始化信息传递。
4. 支持 `brk`、`mmap`、`munmap`、`mprotect` 等用户虚拟内存接口。
5. 支持 lazy anonymous mmap page fault，在用户访问匿名映射时按需分配物理页。

#### 任务管理

1. 使用 `ProcessControlBlock` 和 `TaskControlBlock` 分别管理进程与线程。
2. 支持 ready queue 调度、timer interrupt 抢占、进程退出回收、父子进程关系和 wait 语义。
3. 支持 `clone`、`execve`、`wait4`、`exit`、`exit_group`、`set_tid_address` 等 Linux ABI 相关系统调用。
4. 支持基础信号语义，包括 `kill`、`tkill`、`tgkill`、`rt_sigaction`、`rt_sigprocmask`、`rt_sigreturn` 等接口。
5. 支持 futex、mutex、semaphore、condvar 等同步接口，用于兼容部分用户态并发测试。

#### 文件系统

1. 通过 `virtio-blk` 访问 QEMU 磁盘设备。
2. bus 0 上的块设备用于读取 ext4 评测镜像，提供只读基础文件视图。
3. bus 1 上的可选块设备用于 easy-fs，本仓库保留了 easy-fs 支持。
4. 在 ext4 只读基础上叠加内存 overlay，支持测试运行期间的临时创建、删除、重命名、硬链接、软链接、权限与属主元数据维护。
5. 支持 `/dev/null`、`/dev/zero`、console、loop 相关路径、部分 `/proc` 风格路径和目录枚举。
6. 支持 pipe、stdin、stdout 和文件描述符表。

#### 设备驱动

1. 使用 SBI console 完成早期和运行期字符输出。
2. 使用 `virtio-drivers` 实现 QEMU `virtio-blk` 设备访问。
3. 通过固定 MMIO 地址访问 QEMU virt 平台上的 virtio 设备：

```text
0x1000_1000: ext4 judge disk
0x1000_2000: optional easy-fs disk
```

#### 系统调用实现

内核实现和适配了文件、进程、线程、内存、时间、信号、同步、部分 socket stub 和杂项 Linux/RISC-V ABI 系统调用。系统调用号统一维护在 `os/src/syscall/mod.rs`，分发入口为：

```rust
pub fn syscall(syscall_id: usize, args: [usize; 6]) -> isize
```

详细列表见 [系统调用](docs/syscall.md)。

## 项目结构

```text
OsKernel_ECC/
├── Makefile                    # 根目录评测入口，生成 kernel-rv/kernel-la
├── os/                         # 内核主体 crate
│   ├── Cargo.toml
│   ├── .cargo/config.toml      # RISC-V target 配置
│   └── src/
│       ├── main.rs             # Rust 内核入口 rust_main
│       ├── arch/               # 架构抽象层，目前包含 riscv64 和早期 loongarch64 后端
│       ├── entry.asm           # 裸机入口与启动栈
│       ├── linker.ld           # 内核链接脚本
│       ├── boards/qemu.rs      # QEMU virt 板级常量和退出接口
│       ├── drivers/            # virtio-blk 驱动
│       ├── fs/                 # 文件抽象、ext4 读取、overlay、pipe、stdio
│       ├── mm/                 # 地址类型、frame allocator、页表、MemorySet
│       ├── sync/               # UPSafeCell、mutex、semaphore、condvar
│       ├── syscall/            # syscall 分发与具体实现
│       ├── task/               # 进程、线程、调度器、judge、signal
│       ├── trap/               # trap entry、trap handler、trap context
│       └── timer.rs            # SBI timer 与软件 timer
├── easy-fs/                    # simple file system 库
├── third_party/                # vendored riscv 与 virtio-drivers
├── rustsysroot/                # 本地工具链相关内容
├── sdcard-rv.img               # RISC-V ext4 测试镜像
├── docs/                       # 项目文档
└── example/                    # 参考文档示例
```

## 快速开始

### 构建内核

```bash
make all
```

构建成功后根目录会生成：

```text
kernel-rv
kernel-la
```

### 运行交互 shell

```bash
make run
```

如需指定镜像：

```bash
make run FS_IMG=/path/to/sdcard-rv.img
```

当前 `make run` 会构建 shell 模式内核并启动：

```text
/musl/busybox sh -i
```

### 运行自动评测

先构建普通评测内核：

```bash
make all
```

再使用 QEMU 启动 `make all` 产出的内核，例如：

```bash
timeout 120s qemu-system-riscv64 \
  -machine virt \
  -kernel target/riscv64gc-unknown-none-elf/release/os \
  -m 1G \
  -nographic \
  -smp 1 \
  -bios default \
  -drive file=sdcard-rv.img,if=none,format=raw,id=x0 \
  -device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 \
  -no-reboot \
  -device virtio-net-device,netdev=net \
  -netdev user,id=net \
  -rtc base=utc
```

更多说明见 [快速开始](docs/getting_started.md)。

### LoongArch64 早期启动验证

`kernel-la` 当前仅用于 LoongArch64 bring-up，可用 `make run-la` 挂载 `sdcard-la.img`
并短超时启动到早期日志：

```bash
timeout 8s make run-la
```

等价 QEMU 命令为：

```bash
timeout 8s qemu-system-loongarch64 \
  -machine virt \
  -kernel kernel-la \
  -m 1G \
  -nographic \
  -smp 1 \
  -drive file=sdcard-la.img,if=none,format=raw,readonly=on,id=la0 \
  -device virtio-blk-pci,drive=la0 \
  -no-reboot
```

预期能看到 `[kernel-la]` 前缀的 early UART 日志，包括 heap、trap、paging status、switch skeleton 和 shutdown unsupported；当前不会进入用户态或 LTP。


## 参考和引用

- rCore 教学操作系统结构与实现方式。
- `virtio-drivers`：用于 QEMU virtio-blk 设备访问。
- `ext4-view`：用于读取评测镜像中的 ext4 文件系统。
- `easy-fs`：保留的 simple file system 支持。
- RISC-V privileged architecture 与 Linux/RISC-V syscall ABI。

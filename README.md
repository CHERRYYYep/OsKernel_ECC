# OsKernel_ECC

OsKernel_ECC 是一个使用 Rust 编写的教学型操作系统内核，支持 `riscv64gc-unknown-none-elf` 与 `loongarch64-unknown-none` 双架构。内核运行在 QEMU `virt` 机器的裸机环境中，采用 `#![no_std]` 和 `#![no_main]`，分别在 RISC-V S-mode / LoongArch64 PLV0 下完成内存、trap、调度器、文件系统和系统调用初始化。

本仓库面向全国大学生操作系统比赛内核赛道的评测镜像适配，支持从 ext4 格式的 `sdcard-rv.img` / `sdcard-la.img` 读取测试程序，自动调度 `basic`、BusyBox、Lua、LTP 和 `libctest` 测试入口，并输出符合评测脚本识别习惯的运行日志。

[项目文档目录](docs/content.md)

## 完成情况

### 构建与运行

- 根目录 `Makefile` 是最终评测入口，`make all` 会构建 release 内核并生成 `kernel-rv` 与 `kernel-la`。
- RISC-V 默认 target 为 `riscv64gc-unknown-none-elf`（链接脚本 `os/src/arch/riscv64/linker.ld`）；LoongArch64 target 为 `loongarch64-unknown-none`（链接脚本 `os/src/arch/loongarch64/linker.ld`）；双架构共用唯一 Rust 入口 `os/src/main.rs`（`rust_main()`）。
- 普通 `make all` 构建不设置 `OSKERNEL_RUN_SHELL` 和 `LA_USER_PATH`，产出的 `kernel-rv` 与 `kernel-la` 均默认进入自动 judge 流程（`task::add_initproc()`），评测完成后分别通过 QEMU exit / ACPI GED 正常关机。
- `make run` 会设置 `OSKERNEL_RUN_SHELL=1` 并使用 QEMU `virt` 启动 RISC-V 交互 shell（`/musl/busybox sh -i`），默认挂载根目录下的 `sdcard-rv.img`。
- `make run-la` 会挂载 `sdcard-la.img` 运行 `kernel-la`；可通过 `LA_USER_PATH=/musl/basic_testcode.sh` 指定单个测试脚本/ELF，或设置 `OSKERNEL_RUN_SHELL=1` 进入交互 shell。

### 架构边界

仓库在 `os/src/arch/` 下隔离了 `riscv64` 与 `loongarch64` 后端。上层代码通过 `arch::platform`、`arch::paging`、`arch::trap`、`arch::trap_context`、`arch::context`、`arch::switch` 与 `arch::patch_user_exec_pages` 访问平台和架构接口；旧的 `sbi`、`config`、`task::switch` 等模块仍保留兼容 re-export。

LoongArch64 后端已接通完整内核与用户态运行路径，包括：4 级页表与独立栈软件 TLB refill（`CSR.TLBRSAVE`）、QEMU `virt` ACPI GED 关机（`0x100e_001c`）、持久化 PCI `virtio-blk` 块设备与共享 `ext4`/overlay VFS、动态链接器路径解析（`/lib64/` 区分 `glibc` / `musl`）、定时器中断与共享软件定时队列、用户态 `rt_sigreturn` trampoline 页、标量 FPU 使能（`CSR.EUEN.FPE`）、LoongArch `clone` 参数寄存器顺序适配，以及针对 QEMU 8.x `ll.{w,d} rd, rd, 0` 缺陷的启动期自检与等价重写。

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
│       ├── main.rs             # 双架构统一 Rust 内核入口 rust_main
│       ├── arch/               # 对称双架构后端：riscv64/ 与 loongarch64/（各自含 entry.S、linker.ld、trap.S、switch.S、platform、paging 等）
│       ├── config.rs           # 架构无关常量与 arch::platform/paging 转发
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

### 运行 LoongArch64 自动评测

构建完成后可直接通过 `make run-la` 或 QEMU 运行 `kernel-la` 与 `sdcard-la.img`：

```bash
timeout 180s qemu-system-loongarch64 \
  -machine virt \
  -kernel kernel-la \
  -m 1G \
  -nographic \
  -monitor none \
  -smp 1 \
  -drive file=sdcard-la.img,if=none,format=raw,readonly=on,id=la0 \
  -device virtio-blk-pci,drive=la0 \
  -no-reboot \
  -rtc base=utc
```

如需仅运行单个测试脚本或二进制，可在构建时指定 `LA_USER_PATH`：

```bash
make kernel-la LA_USER_PATH=/musl/basic_testcode.sh
```

评测结束后内核会通过 QEMU `virt` 的 ACPI GED 电源控制寄存器（`0x100e_001c`）正常关机退出。


## 参考和引用

- rCore 教学操作系统结构与实现方式。
- `virtio-drivers`：用于 QEMU virtio-blk 设备访问。
- `ext4-view`：用于读取评测镜像中的 ext4 文件系统。
- `easy-fs`：保留的 simple file system 支持。
- RISC-V privileged architecture 与 Linux/RISC-V syscall ABI。

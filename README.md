# OsKernel_ECC

OsKernel_ECC 是一个使用 Rust 编写的双架构裸机操作系统内核，采用 `#![no_std]` 与 `#![no_main]`，同一份内核主干对称支持 **RISC-V 64 (`riscv64gc-unknown-none-elf`)** 与 **LoongArch64 (`loongarch64-unknown-none`)**，在 QEMU `virt` 单核平台下提供 Linux/POSIX 风格系统调用子集、动态/静态 ELF 装载、ext4 + 内存 overlay 文件系统与交互式用户态环境。

> **当前验证范围（诚实说明）**
> - 已完整验证的目标平台为 **QEMU `virt` 单核配置（`-smp 1`，`-m 1G`）**。
> - 内核内部同步原语（[`UPSafeCell`](os/src/sync/up.rs)）当前依赖单核不变量，尚未支持多核 SMP。
> - 系统调用实现覆盖 BusyBox、Lua、basic、部分 LTP 与 musl/glibc 动态链接程序所需的 Linux ABI 子集，不声称完整兼容 Linux/POSIX。

[项目文档目录](docs/content.md)

---

## 核心架构亮点

### 1. 对称双架构后端与统一入口

- 架构无关主干与 `os/src/arch/{riscv64,loongarch64}/` 严格分层，双架构共用唯一的 Rust 内核入口 `os/src/main.rs`（`rust_main()`）。
- 两个架构各自维护对称的启动汇编（`entry.S`）、链接脚本（`linker.ld`）、trap 入口/返回（`trap.S`）、上下文切换（`switch.S`）、页表编码（`paging.rs`）与平台关机/中断控制器实现（`platform.rs`）。

### 2. 高半内核虚拟内存与零页表切换热路径

- **RISC-V 64（SV39 高半内核 + 共享顶级页表）**：
  - 内核链接运行在 SV39 高半区 `0xffff_ffc0_8020_0000`（`KERNEL_VIRT_OFFSET = 0xffff_ffc0_0000_0000`），所有用户地址空间仅浅拷贝共享 `KERNEL_SPACE` 顶级页表 `L2[256..512]`。
  - 彻底移除旧式低/高半切换与 `TRAMPOLINE` 跳板页；同进程 syscall / 中断往返无需切换 `satp` 或执行 `sfence.vma`，保留用户态 TLB。
- **LoongArch64（硬件 `DMW0`/`DMW1` 直映高半区）**：
  - 内核运行在 `DMW1`（`0x9000_0000_9000_0000`，Cached，PLV0），MMIO 访问经由 `DMW0`（`0x8000_0000_xxxx_xxxx`，SUC，PLV0），内核态执行完全绕过页表与 TLB。
  - 用户页表仅映射纯用户态页面与 `rt_sigreturn` stub；同进程 trap 往返不改写 `CSR.PGDL`、不刷 TLB，并完整支持每任务独立标量 FPU 上下文（`$f0..$f31`、`$fcsr0`、`$fcc0..$fcc7`）。

### 3. 双架构 Copy-on-Write (`fork` COW) 与内核写用户页透明解分裂

- `PTEFlags` 扩展软件 `COW` 标志位，对称映射到 **RISC-V SV39 `RSW[0]` (bit 8)** 与 **LoongArch64 内存 PTE bit 9**（`trap.S` 写入硬件 `TLBRELO` 前清零 `[11:7]` 软件位，严格遵循手册）。
- `fork()` 时只读用户页（`.text`/`.rodata`）零拷贝共享 `Arc<FrameTracker>`，私有可写用户页将父子 PTE 降权为 `W=0, COW=1` 并刷新父进程 TLB；硬件写缺页（RV64 `StorePageFault` / LA64 `PME`）按 `Arc::strong_count` 走原地升权快路径（计数为 1，零拷贝）或分配复制慢路径（计数 > 1），内核写用户缓冲区（`read`/`pipe2`/`wait4`/`clock_gettime` 等）与 `mprotect` 均会透明触发 COW 分裂，防止绕过 MMU 改写共享页。

### 4. 两阶段校验 ELF 装载与原子 `execve` / `spawn`

- [elf_loader.rs](os/src/task/elf_loader.rs) 与 [memory_set_user.rs](os/src/mm/memory_set_user.rs) 采用两阶段设计：先校验 ELF64 头、目标 `e_machine`、程序头表边界、`PT_LOAD`/`PT_TLS` 范围与溢出检查、保留内核 VA 边界、入口地址与 `PT_INTERP` 解释器，生成 `ElfLoadPlan`；再通过 `MemorySet::try_from_loaded_elf` 无 panic 提交新地址空间。
- 相邻 `PT_LOAD` 共享 4 KiB 边界页（如 `--nmagic`）会合并页权限而非 panic；`execve` 在新地址空间与用户栈/TrapContext 全部构造成功后再切换，失败时完整保留调用进程原状态并返回标准负 errno（`-ENOENT` / `-ENOEXEC` / `-ENOMEM`）。

### 5. 标准根文件系统优先 + 可关闭兼容层

- 普通启动入口（[initproc.rs](os/src/task/initproc.rs)）与测试编排（[test_runner.rs](os/src/task/test_runner.rs)）解耦：
  - 常规启动按 `/sbin/init` → 真实 `/bin/sh` 顺序探测；仅在启用赛事镜像兼容层时回退到 `/musl/busybox sh -i`。
- 所有针对赛事镜像布局的适配（`/lib*` 路径别名、虚拟 BusyBox applet、空 `PT_DYNAMIC` 豁免）统一收口在 `config::RootfsCompatConfig`，编译时传入 `OSKERNEL_STRICT_ROOTFS=1` 即可完全关闭，用于运行标准 Linux ext4 根文件系统。
- LoongArch64 针对 QEMU 8.x `ll.{w,d} rd, rd, 0` 缺陷提供启动期自检与可选重写（可通过 `OSKERNEL_DISABLE_QEMU_LA_LL_WORKAROUND=1` 关闭，并在退出时输出统计摘要）。

---

## 实测性能提升（高半内核优化 A/B 对比）

在 QEMU `virt`（`-m 1G -smp 1`，三轮顺序取均值）下，重构前（`b328565`）与高半内核重构后（`c0409d3`）的实测对比：

| 架构 | 指标 | 重构前 | 重构后 | 提升倍数 |
| :--- | :--- | ---: | ---: | ---: |
| **RISC-V 64** | 冷启动至交互 Shell | `340.6 ms` | `185.0 ms` | **1.84×** (-45.7%) |
| **RISC-V 64** | `getpid()` × 100,000 | `806.7 ms` | `95.6 ms` | **8.44×** (-88.1%) |
| **RISC-V 64** | 交错 `getpid()` + 64 页用户读写 × 3,000 轮 | `45.87 ms` | `3.82 ms` | **12.02×** (-91.7%) |
| **RISC-V 64** | `fork + exit + wait4` × 30 | `45.58 ms` | `14.83 ms` | **3.07×** (-67.5%) |
| **LoongArch64** | 冷启动至交互 Shell | `187.6 ms` | `167.1 ms` | **1.12×** (-10.9%) |
| **LoongArch64** | `getpid()` × 100,000 | `2165.1 ms` | `87.2 ms` | **24.84×** (-96.0%) |
| **LoongArch64** | 交错 `getpid()` + 64 页用户读写 × 3,000 轮 | `128.71 ms` | `3.43 ms` | **37.48×** (-97.3%) |
| **LoongArch64** | `fork + exit + wait4` × 30 | `24.20 ms` | `19.01 ms` | **1.27×** (-21.5%) |

### Copy-on-Write (`fork` COW) A/B 对比（`4bfc113` 急切拷贝 vs COW）

在同等 QEMU `virt` 配置下（三轮顺序取均值，父进程持有 4 MiB = 1024 页脏私有内存）：

| 架构 | 指标 | 急切拷贝 `fork` | COW `fork` | 提升倍数 |
| :--- | :--- | ---: | ---: | ---: |
| **RISC-V 64** | 4 MiB 脏内存 `fork + 写 1 页 + exit + wait4` × 30 | `96.71 ms` | `17.51 ms` | **5.52×** (-81.9%) |
| **RISC-V 64** | 4 MiB 脏内存 `fork + execve` × 20 | `68.57 ms` | `14.21 ms` | **4.83×** (-79.3%) |
| **LoongArch64** | 4 MiB 脏内存 `fork + 写 1 页 + exit + wait4` × 30 | `108.13 ms` | `21.33 ms` | **5.07×** (-80.3%) |
| **LoongArch64** | 4 MiB 脏内存 `fork + execve` × 20 | `78.01 ms` | `16.88 ms` | **4.62×** (-78.4%) |

---

## 快速开始

### 1. 构建双架构内核

```bash
make all
```

构建成功后在仓库根目录生成 `kernel-rv` 与 `kernel-la`（默认进入正常 `init` / 交互式 Shell 路径）。

如需关闭所有赛事镜像兼容规则（面向标准 Linux ext4 rootfs）：

```bash
OSKERNEL_STRICT_ROOTFS=1 make all
```

### 2. 交互式启动（Demo / 默认入口）

```bash
# RISC-V 64（默认挂载 sdcard-rv.img，只读 + 内存 overlay）
make run

# LoongArch64（默认挂载 sdcard-la.img，只读 + 内存 overlay）
make run-la
```

如需运行单个用户态二进制或测试脚本，可通过 `OSKERNEL_INIT` 指定：

```bash
make run OSKERNEL_INIT=/musl/basic/fork
make run-la OSKERNEL_INIT=/musl/basic_testcode.sh
```

### 3. 快速双架构冒烟测试（约 1 秒/架构）

```bash
make smoke      # 依次运行 smoke-rv 与 smoke-la
make smoke-rv   # 仅运行 RISC-V 64 冒烟（13 个核心用例：musl basic/BusyBox/Lua/LTP/glibc）
make smoke-la   # 仅运行 LoongArch64 冒烟（13 个核心用例）
```

`make smoke` 使用 [scripts/run-qemu-tests.py](scripts/run-qemu-tests.py) 校验串口输出的机器可读汇总行 `TEST_SUMMARY arch=... suite=smoke passed=... failed=... total=...`，在存在内核 panic、超时、缺少汇总、零用例或任意失败时返回非零退出码。

### 4. 完整多套件回归测试（约 2.5~3 分钟/架构）

```bash
make test-rv    # 运行 sdcard-rv.img 中的 basic / busybox / lua / ltp / libctest 全套脚本
make test-la    # 运行 sdcard-la.img 中的全套脚本
```

> 注：完整回归包含 `libctest` 中部分未实现 POSIX 边缘特性的用例，`scripts/run-qemu-tests.py` 默认严格要求 `failed == 0`（`FULL_MAX_FAILED=0`），因此存在失败用例时会诚实返回非零并在终端打印汇总与尾段日志。

### 5. 无大镜像自测（标准 ext4 最小 rootfs）

不依赖 4 GiB 赛事镜像时，直接运行：

```bash
make selftest      # 双架构严格模式（OSKERNEL_STRICT_ROOTFS=1）极简自测，各约 0.1s
make selftest-rv   # 仅 RISC-V 64
make selftest-la   # 仅 LoongArch64
```

该目标会自动调用 [scripts/mk-minimal-rootfs.sh](scripts/mk-minimal-rootfs.sh) 编译独立静态 `/sbin/init`（[scripts/selftest_init.c](scripts/selftest_init.c)）与畸形 ELF 负例，打包约 4 MiB 的标准 Linux ext4 镜像，并以 `OSKERNEL_STRICT_ROOTFS=1` 启动验证（亦作为 [GitHub Actions CI](.github/workflows/ci.yml) 的默认门禁）。

---

## 项目结构

```text
OsKernel_ECC/
├── Makefile                        # 根目录构建、交互运行、smoke 与全量测试入口
├── scripts/
│   ├── ensure-vendored-rust-src.sh # LoongArch64 build-std 源码准备
│   ├── run-qemu-tests.py           # 宿主机 QEMU 测试运行与 TEST_SUMMARY 验收脚本
│   └── mk-minimal-rootfs.sh        # 标准极简 ext4 自测镜像构建脚本
├── os/                             # 内核主 crate（#![no_std], #![deny(warnings, missing_docs)]）
│   └── src/
│       ├── main.rs                 # 双架构统一 Rust 入口 rust_main
│       ├── arch/                   # 对称双架构后端：riscv64/ 与 loongarch64/
│       ├── config.rs               # 架构常量与 RootfsCompatConfig
│       ├── drivers/                # virtio-blk（MMIO / PCI）驱动
│       ├── fs/                     # ext4 只读视图、内存 overlay、pipe、stdio、/proc、/dev
│       ├── mm/                     # 物理帧分配器、页表、高半内核 MemorySet
│       ├── sync/                   # 单核 UPSafeCell
│       ├── syscall/                # Linux/RISC-V & LA64 ABI 系统调用分发与实现
│       ├── task/                   # PCB/TCB、调度器、elf_loader、initproc、test_runner、signal
│       ├── trap/                   # trap 处理与 TrapContext
│       └── timer.rs                # 硬件时钟与软件定时器队列
├── easy-fs/                        # 保留的简单文件系统库
├── third_party/                    # vendored riscv、virtio-drivers 与 ext4-view
├── docs/                           # 设计文档与子系统说明
└── .github/workflows/ci.yml        # GitHub Actions 双架构构建与 QEMU 自测流水线
```

## 参考和引用

- rCore-Tutorial 操作系统设计结构。
- `virtio-drivers`：QEMU virtio-blk 设备驱动。
- `ext4-view`：只读 ext4 镜像解析。
- RISC-V Privileged Architecture、LoongArch64 Architecture Reference Manual 与 Linux syscall ABI。

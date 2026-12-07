# 系统封存现状与双架构（RV64 / LA64）差异详解

本文档记录 **OsKernel_ECC** 在阶段性封存时的系统全貌、**RISC-V 64 (`rv`)** 与 **LoongArch64 (`la`)** 的核心差异及原因、Alpine Linux `3.25.0` 根文件系统构建与离线缓存机制，以及已知边界与后续扩展路线。

---

## 1. 当前系统总览

OsKernel_ECC 是一个基于 Rust（`#![no_std]`、`#![no_main]`、`#![deny(warnings)]`、`#![deny(missing_docs)]`）编写的对称双架构操作系统内核，目前已从早期教学/比赛内核演进为**可双架构引导未修改官方 Alpine Linux `3.25.0`、具备 VirtIO-GPU 2D 图形显示 (`/dev/fb0`) 与机内开发体验**的裸机系统。

### 1.1 内核核心能力清单

| 子系统 | 关键实现与路径 | 当前状态 |
| :--- | :--- | :--- |
| **双架构抽象层** | `os/src/arch/{mod.rs, riscv64/, loongarch64/}` | 共享唯一 Rust 入口 `rust_main()`；架构无关代码与平台/汇编代码严格分离 |
| **虚拟内存与 COW** | `os/src/mm/` | RV64 Sv39 高半内核（共享顶层页表）/ LA64 `DMW0`+`DMW1` 直映 + 4 级用户页表；双架构零页表切换 syscall 热路径、lazy `mmap`、双架构 `fork` Copy-on-Write 与内核写用户页透明解分裂 |
| **ELF 与进程模型** | `os/src/task/{elf_loader.rs, process.rs, id.rs}` | 两阶段校验 ELF64 装载器（静态/动态/PIE/`PT_INTERP`/`PT_TLS`）、标准 Linux PID 1 语义（`/sbin/init`）、原子 `execve`、标准 `#!` `binfmt_script`（保留未解引用解释器路径作为 `argv[0]`）、进程组/会话、POSIX 信号（含 `rt_sigreturn` 跳板）与 `futex` |
| **文件系统与设备** | `os/src/fs/{ext4.rs, inode.rs, pipe.rs, fb.rs}` | 只读 ext4（保留真实 POSIX `mode` 权限位与符号链接）+ 内存可写 overlay、`/proc`、标准 Linux TTY（`termios`/`winsize`/原始模式、`/dev/ttyS0`）、真实超时 `ppoll`、堆分配 **16 KiB**（`4 × PIPE_BUF`）管道缓冲、标准 Linux 帧缓冲 `/dev/fb0`（支持零拷贝 `MAP_SHARED` `mmap` 与 `fsync` 刷新） |
| **设备驱动** | `os/src/drivers/{block/, gpu/}` | 双架构 VirtIO-blk（RV64 MMIO / LA64 PCI）与双架构 **VirtIO-GPU 2D**（RV64 MMIO / LA64 PCI + BAR 分配器） |
| **系统调用** | `os/src/syscall/` | 共定义 **116 个** Linux ABI 系统调用（涵盖文件、内存、进程、信号、时间、同步、基础 socket、`reboot(2)`、`fsync`/`fdatasync`、RISC-V `riscv_flush_icache(259)` 等）；未实现调用统一返回 `-ENOSYS (-38)` |
| **双模式 Rootfs** | `os/src/config.rs` (`RootfsCompatConfig`) | 默认兼容 4 GiB 比赛镜像（`sdcard-rv.img`/`sdcard-la.img`）；编译时传入 `OSKERNEL_STRICT_ROOTFS=1` 关闭全部兼容别名，用于标准 Linux ext4 根文件系统（如 `selftest` 与官方 Alpine `3.25.0`） |

### 1.2 用户态运行环境与内置工具

- **官方 Alpine Linux `3.25.0`（`OSKERNEL_STRICT_ROOTFS=1`）**：
  - 未修改官方 `musl 1.2.6` + `BusyBox ash` + `/sbin/init`，支持 `vi`、管道、大小 heredoc（`<= 4 KiB` 与 `> 4 KiB`）、`chmod`、多进程作业与 `poweroff -f` 干净关机。
  - **双架构 `/usr/local/bin/` 预装工具**（由 [demo/bin/](../demo/bin) 交叉编译）：
    - `sysinfo`：读取 `/proc` 与 `uname`/`sysinfo` 展示内核与内存状态。
    - `osbench`：系统调用、4 MiB COW `fork`、64 KiB `pipe2` IPC 与 lazy `mmap` 缺页微基准。
    - `fbtest`：标准 `/dev/fb0` 色彩与帧率基准测试。
    - `2048`：基于 `/dev/fb0` 帧缓冲 + 原始 TTY `ppoll` 的像素级图形版 2048 游戏。
  - **RV64 专属官方 Alpine 软件包**：
    - `micropython 1.29.0` + `libffi`（软链 `/usr/local/bin/python -> /usr/bin/micropython`），支持 `-c`、脚本执行与交互式 REPL。
    - `tcc 0.9.27` + `tcc-libs` + `tcc-dev` + `musl-dev`（软链 `/usr/local/bin/cc -> /usr/bin/tcc`），支持动态/静态链接、多文件 `.o` 链接、`-shared -fPIC` 共享库构建与加载、`-lm` 以及 `tcc -run` 内存即时执行。

### 1.3 最新实测数据汇总（QEMU `virt`，`-smp 1`）

| 测试项 | RISC-V 64 (`rv`) | LoongArch64 (`la`) |
| :--- | :--- | :--- |
| `make selftest`（严格标准 ext4） | `19/19 PASS` (`0.22s`, `rc=0`) | `19/19 PASS` (`0.17s`, `rc=0`) |
| `make smoke`（比赛核心回归） | `13/13 PASS` (`0.53s`, `rc=0`) | `13/13 PASS` (`0.50s`, `rc=0`) |
| `osbench`: `getpid × 50,000` | `50.93 ms` (`1018 ns/call`) | `48.17 ms` (`963 ns/call`) |
| `osbench`: `fork COW (4 MiB) × 20` | `9.45 ms` (`472 us/fork`) | `11.30 ms` (`565 us/fork`) |
| `osbench`: `pipe2 64 KiB IPC`（16 KiB 管道） | `2.25 ms` (`29.1 MB/s`) | `2.42 ms` (`27.0 MB/s`) |
| `osbench`: `lazy mmap fault × 256 pg` | `2.35 ms` (`9195 ns/page`) | `2.97 ms` (`11628 ns/page`) |
| `fbtest`（VirtIO-GPU 2D `/dev/fb0`） | `~314 FPS` | `~233 FPS` |
| Alpine `3.25.0` `poweroff -f` | 正常退出 (`qemu_rc=0`) | 正常退出 (`qemu_rc=0`) |

---

## 2. RISC-V 64 (`rv`) 与 LoongArch64 (`la`) 的差异及原因

两套架构共享同一套 Rust 内核主干，差异集中在 **硬件平台层**、**体系结构与 ABI 层** 以及 **上游用户态软件生态层**。

### 2.1 硬件平台与设备驱动差异

| 对比维度 | RISC-V 64 (`rv`) | LoongArch64 (`la`) | 原因分析 |
| :--- | :--- | :--- | :--- |
| **启动固件与底层服务** | 依赖 **OpenSBI**（M-mode），串口输出/输入与定时通过 SBI ecall 完成 | **无外部固件裸机直启**，内核直接访问 MMIO NS16550A UART（`0x1fe0_01e0`）与 `CSR.TCFG`/`CSR.TICLR` 定时器 | QEMU `riscv64 virt` 默认内置 OpenSBI 固件；`loongarch64 virt` 直接把内核加载到 `0x9000_0000` 并由内核自管外设与定时 CSR（见 [riscv64/platform.rs](../os/src/arch/riscv64/platform.rs) 与 [loongarch64/platform.rs](../os/src/arch/loongarch64/platform.rs)）。 |
| **VirtIO 总线类型** | **VirtIO-MMIO**（映射 `0x1000_1000..0x1000_9000` 槽位 0..7，复用 `virtio-drivers`） | **VirtIO-PCI**（ECAM 配置空间扫描 + 自研原子 MMIO BAR 分配器，见 [pci.rs](../os/src/arch/loongarch64/pci.rs)） | QEMU `loongarch64 virt` 不提供 VirtIO-MMIO 总线，块设备与显卡均挂载在 PCIe 总线下，因此必须通过 PCI BAR 与 modern VirtIO capability 驱动。 |
| **物理内存窗口与内核栈** | RAM 窗 `0x8000_0000..0x9000_0000`（256 MiB，兼容 `-m 256M` 及以上）；`KERNEL_STACK_SIZE = 8 KiB` | 低区 `0x0..0x1000_0000` + 高区 `0x9000_0000..0xc000_0000`（768 MiB，需 `-m 1G`）；`KERNEL_STACK_SIZE = 16 KiB` | LA64 QEMU `virt` DTB 将物理内存拆分至 `0x9000_0000` 高区；LA64 的 trap 与 PCI 驱动调用栈略深，保留 16 KiB 内核栈更安全（同时要求管道等大对象一律走堆分配）。 |
| **系统关机路径** | 写 `sifive_test`（`0x10_0000`）后进入 `wfi` 循环 | 写 ACPI GED（`0x100e_001c` = `0x34`）后执行 `dbar 0` + `idle 0` | 在 `sys_reboot(142)` 系统调用上下文中 `CRMD.IE == 0`；若关机后使用普通 `spin_loop()` 忙等，会饿死 QEMU TCG 主线程导致 `poweroff -f` 卡死，`idle 0` 可立即让出仿真事件循环完成关机。 |

### 2.2 虚拟内存、Trap 上下文与 ABI 差异

| 对比维度 | RISC-V 64 (`rv`) | LoongArch64 (`la`) | 原因分析 |
| :--- | :--- | :--- | :--- |
| **内核地址映射与页表** | **Sv39（3 级页表，39-bit VA）**，内核运行在 `0xffff_ffc0_8020_0000`，每个用户进程浅拷贝共享顶级页表 `L2[256..512]` | **硬件直接映射窗口 `DMW0`/`DMW1` + 4 级用户页表（48-bit VA）**；`TRAMPOLINE` 置于 `(1 << 47) - 4096`（[loongarch64/paging.rs](../os/src/arch/loongarch64/paging.rs)） | LA64 硬件原生提供 `DMW` 直映窗口使内核态完全绕过 TLB；软件重填 TLB 模型下 QEMU `virt` 报告有效 VA 位宽为 47 位，不能照搬 RV64 全 1 高地址布局。 |
| **浮点 / SIMD 向量现场** | 仅保存标量浮点 `f0..f31` + `fcsr`（[riscv64/trap_context.rs](../os/src/arch/riscv64/trap_context.rs)） | 开启 `CSR.EUEN.SXE`（`1 << 1`），保存完整 **128-bit LSX 向量寄存器 `$vr0..$vr31`** + `fcsr` + `fcc`（`TrapContext` 共 **848 字节**、16 字节对齐，见 [loongarch64/trap_context.rs](../os/src/arch/loongarch64/trap_context.rs)） | 官方 Alpine `3.25.0` 的 `ld-musl-loongarch64.so.1` 默认使用 128 位 LSX 向量指令加速内存/字符串操作，未开启 `SXE` 会在动态链接器入口直接触发 `SXD (ecode=0x10)`；而 RV64 发行版基准仍是 `rv64gc`（未强制要求 RVV）。 |
| **TLS 与 `clone(2)` ABI** | `TLS_TP_OFFSET = 0x800`，`clone` 寄存器顺序遵循 RV64 Linux ABI | `TLS_TP_OFFSET = 0`，通过 `arch::syscall_clone_args` 归一化 `(flags, stack, ptid, tls, ctid)` | 两种架构的 ELF TLS variant 与 Linux `clone(2)` 参数寄存器排布不同。 |
| **指令缓存一致性** | `jump_to_restore` 内置 `fence.i`，并实现标准 RISC-V 系统调用 `SYSCALL_RISCV_FLUSH_ICACHE (259)` | `arch::sync_exec_code()` 在 `exec` 与 `mprotect(PROT_EXEC)` 路径执行 `dbar 0; ibar 0`；`syscall(259)` 返回 `-ENOSYS` | `259` 是 Linux 仅面向 RISC-V 定义的 JIT / 自修改代码清缓存系统调用（`tcc -run`、`__clear_cache` 等依赖）。 |
| **QEMU 模拟器兼容补丁** | 无需修补（`patch_user_exec_pages` 为空操作） | 启动期自动探测 QEMU 8.x `ll.w`/`ll.d`（`rd == rj`）TCG 缺陷并按需修补可执行页（可用 `OSKERNEL_DISABLE_QEMU_LA_LL_WORKAROUND=1` 关闭） | 宿主机常见 QEMU 8.x 在翻译 LoongArch64 `ll.{w,d} rd, rd, 0` 时存在已知 bug，若不规避会导致部分 musl/glibc 原子操作异常。 |
| **Rust 工具链构建方式** | 直接使用固定 toolchain 预编译的 `core`/`alloc`（目标 `riscv64gc-unknown-none-elf`） | 使用 `nightly-2025-01-18` + 仓库内置 `rustsysroot/src/` + `-Zbuild-std=core,alloc,compiler_builtins` 离线构建（目标 `loongarch64-unknown-none`） | 固定 Rust 工具链未自带预编译 `loongarch64-unknown-none` `rust-std`，仓库通过 `scripts/ensure-vendored-rust-src.sh` 与 `third_party/cargo-vendor` 保证完全离线编译。 |

### 2.3 Alpine `3.25.0` 用户态生态差异

| 软件包 / 能力 | RISC-V 64 (`rv`) | LoongArch64 (`la`) | 原因分析 |
| :--- | :--- | :--- | :--- |
| **Alpine `3.25.0` `minirootfs` + BusyBox + `demo/bin/*`** | 完整支持（含 `2048`/`fbtest`/`sysinfo`/`osbench`） | **完全对等支持** | 均基于 Alpine 官方 `v3.25` 对应架构 `minirootfs` 与同一份 C 源码交叉编译。 |
| **轻量 Python (`micropython`)** | 已集成 `micropython 1.29.0` + `libffi`（`/usr/local/bin/python`） | 未集成 | Alpine `v3.25` 官方仓库未为 `loongarch64` 打包 `micropython`（LA64 官方源中可选的是完整版 `python3 3.14` 或 `lua5.4`）。 |
| **轻量原生 C 编译器 (`tcc`)** | 已集成 `tcc 0.9.27` + `tcc-libs` + `tcc-dev` + `musl-dev`（`/usr/local/bin/cc`） | 未集成 | 上游 TinyCC 与 QBE 主线均暂无 LoongArch64 代码生成后端；LA64 若需机内 C 编译需引入约 55 MiB 的完整 `gcc 15.2 + binutils 2.45`。 |

---

## 3. Alpine 镜像构建与离线缓存机制

Alpine 根文件系统由 [scripts/mk-alpine-rootfs.sh](../scripts/mk-alpine-rootfs.sh) 一键生成，默认流程如下：

1. **缓存目录策略**：
   - 若指定 `ALPINE_CACHE_DIR` 则优先使用；
   - 否则默认使用持久化目录 `${XDG_CACHE_HOME:-$HOME/.cache}/osk-ecc-alpine`；
   - 若该目录不可写（例如受限沙箱环境），自动回退到 `/tmp/osk-ecc-alpine-cache`。
   - 首次运行时从 `ALPINE_MIRROR`（默认 `https://dl-cdn.alpinelinux.org/alpine`）下载官方 `minirootfs` 与带 **SHA-256 强校验**的 `.apk` 包；后续重建直接命中本地缓存，**无需联网**，约 2 秒即可重新打包。
2. **镜像内容装配**（默认 64 MiB ext4 镜像）：
   - 解包官方 Alpine `3.25.0` `minirootfs`；
   - 写入 `/etc/inittab`、`/etc/profile` 与 `/workspace`；
   - RV64 额外解包官方 `libffi`、`micropython`、`musl-dev`、`tcc-libs`、`tcc-dev`、`tcc` 并创建 `/usr/local/bin/python` 与 `/usr/local/bin/cc` 软链；
   - 交叉编译 `demo/bin/{2048,fbtest,osbench,sysinfo}.c` 并安装至 `/usr/local/bin/`；
   - 调用 `mke2fs -t ext4 -d` 生成 `/tmp/osk-ecc-alpine-{rv,la}.img`（QEMU 以 `readonly=on` 挂载，内核提供内存可写 overlay）。

常用命令速查：

```bash
# 仅构建 Alpine ext4 镜像（命中缓存时完全离线）
make alpine-img-rv
make alpine-img-la

# 串口交互模式启动官方 Alpine Linux 3.25.0
make alpine-rv
make alpine-la

# 图形窗口模式启动（VirtIO-GPU 2D + /dev/fb0 + virtio-tablet，支持运行 fbtest / 2048）
make alpine-gui-rv
make alpine-gui-la
```

---

## 4. 已知边界与后续重启路线

### 当前已知边界
- **单核假设**：内核内部仍以单核 `UPSafeCell`（`-smp 1`）为前提，尚未引入多核 SMP 自旋锁与跨核 TLB/icache shootdown。
- **文件系统落盘**：ext4 镜像以只读模式加载，写入均保存在内核内存 overlay 中，关机/重启后不持久化回宿主磁盘。
- **网络与完整 POSIX**：socket 系统调用目前为最小兼容入口，未接入完整 TCP/IP 协议栈；系统调用集面向 BusyBox、Lua、basic、部分 LTP 与官方 Alpine `musl` 工具链，不声称完整 Linux/POSIX 兼容。

### 后续重新启封时的推荐演进方向
1. **LoongArch64 机内语言环境补齐**：在 `mk-alpine-rootfs.sh` 中按需引入 Alpine `v3.25/main/loongarch64` 的 `lua5.4` / `python3 3.14` 或 `gcc 15.2 + binutils 2.45`（需将镜像扩容至 ~128 MiB）。
2. **持久化工作盘**：为 `/workspace` 挂载独立可写块设备或实现 ext4 写回，使机内编写的代码与编译产物跨重启保留。
3. **多核 SMP 与中断控制器**：将 `UPSafeCell` 演进为真自旋锁（配中断屏蔽），支持 `-smp 2+` 与 IPI 核间同步。

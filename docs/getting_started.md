# 快速开始

## 环境配置

本项目面向 RISC-V 64 位裸机目标：

```text
riscv64gc-unknown-none-elf
```

构建和运行 RISC-V 评测路径通常需要以下工具：

1. Rust toolchain，支持 `riscv64gc-unknown-none-elf` target。
2. `cargo`、`make`。
3. `qemu-system-riscv64`，用于运行 QEMU `virt` 机器。
4. 仓库内 vendored 依赖：`third_party/riscv`、`third_party/virtio-drivers`、`easy-fs`。
5. ext4 测试镜像，默认使用根目录下的 `sdcard-rv.img`。

内核 crate 使用 `#![no_std]` 和 `#![no_main]`，不能依赖宿主 Linux 用户态标准库。构建目标和 rustflags 由根目录 `Makefile` 与 `os/.cargo/config.toml` 指定。

LoongArch64 路径需要 `loongarch64-unknown-none` Rust target 的 `-Zbuild-std` 支持（仓库已内置 `rustsysroot/src/nightly-2025-01-18/rust` 与 `third_party/cargo-vendor`）、`rust-lld`、`llvm-objcopy` 和 `qemu-system-loongarch64`。当前 LoongArch64 与 RISC-V 64 **完全对称支持**完整用户态程序、比赛套件（`make smoke-la` / `make test-la`）、严格标准自测（`make selftest-la`）以及官方 Alpine Linux `3.25.0`（含 VirtIO-GPU `/dev/fb0` 图形模式 `make alpine-gui-la`）。详情见 [系统封存现状与双架构差异详解](status_and_arch_diff.md)。

## 构建内核

根目录 `Makefile` 是评测入口。推荐直接执行：

```bash
make all
```

该命令会分别构建 RISC-V 和 LoongArch64 内核产物。RISC-V 构建等价执行：

```bash
cargo build --manifest-path os/Cargo.toml --release --locked
```

并设置：

```text
CARGO_BUILD_TARGET=riscv64gc-unknown-none-elf
CARGO_TARGET_DIR=/tmp/osk-ecc-target-rv
CARGO_TARGET_RISCV64GC_UNKNOWN_NONE_ELF_RUSTFLAGS=-Cforce-frame-pointers=yes -Clink-arg=-T<repo>/os/src/linker.ld
```

RISC-V 默认先在独立的 `RV_TARGET_DIR=/tmp/osk-ecc-target-rv` 中构建，避免复用仓库内
`target/` 中可能由不同容器或旧配置留下的产物。`make kernel-rv` 和 `make all` 完成后会把同一个
ELF 同步到以下两个兼容路径：

LoongArch64 构建使用 `loongarch64-unknown-none`、`-Zbuild-std=core,alloc,compiler_builtins`
和 `os/src/linker-loongarch64.ld`。`Makefile` 会默认通过 rustup 选择
`nightly-2025-01-18` 对应的 `cargo` 和 `rustc` 执行 LoongArch64 构建；如需使用其他安装路径，
可以显式覆盖 `LA_CARGO` 和 `LA_RUSTC`。

LoongArch64 的 `-Zbuild-std` 需要与当前 toolchain 匹配的 `rust-src`。为避免测评机网络环境
不稳定导致 `rustup component add rust-src` 失败，仓库内已经 vendored
`nightly-2025-01-18` 对应的源码：

```text
rustsysroot/src/nightly-2025-01-18/rust
```

`make kernel-la` 和 `make all` 会在构建前运行 `scripts/ensure-vendored-rust-src.sh`。
如果当前 sysroot 已有 `rust-src`，脚本不会修改环境；如果缺失且 `rustc` release 为
`1.86.0-nightly`，脚本会把仓库内的 vendored 源码软链接到当前 sysroot 的
`lib/rustlib/src/rust`，使 `-Zbuild-std` 可以离线编译。若 toolchain 版本不匹配，脚本会报错，
避免混用错误版本的 `rust-src`。

仓库还包含 Cargo registry 依赖的离线副本：

```text
third_party/cargo-vendor
```

根目录 `.cargo/config.toml` 和 `os/.cargo/config.toml` 会把 `crates-io` 替换为这个本地目录。
该目录同时覆盖内核自身的 crates.io 依赖，以及 LoongArch64 `-Zbuild-std` 编译标准库时
`rust-src` 锁文件中需要的 registry 依赖。因此测评机即使没有 Cargo cache，也不应再出现
`Fetch` 或 crates.io timeout。

构建产物：

```text
target/riscv64gc-unknown-none-elf/release/os
kernel-rv
kernel-la
```

`kernel-rv` 与 `kernel-la` 分别是 RISC-V 64 与 LoongArch64 的完整双架构内核 ELF，默认均进入正常 `/sbin/init` 或交互式 Shell 路径（测试套件通过 `make smoke` / `make test-rv` / `make test-la` 或 `OSKERNEL_RUN_TESTS=1` 触发）。

## 运行交互 shell

使用默认镜像运行：

```bash
make run
```

指定文件系统镜像：

```bash
make run FS_IMG=/path/to/sdcard-rv.img
```

`make run` 会先用单独的 `RUN_TARGET_DIR` 构建运行用内核。当前 `Makefile` 在该构建中设置 `OSKERNEL_RUN_SHELL=1`，因此启动后会进入：

```text
/musl/busybox sh -i
```

QEMU 启动参数为：

```bash
qemu-system-riscv64 \
  -machine virt \
  -kernel /tmp/osk-ecc-run-kernel-rv \
  -m 1G \
  -nographic \
  -monitor none \
  -smp 1 \
  -bios default \
  -drive file=sdcard-rv.img,if=none,format=raw,readonly=on,id=x0 \
  -device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 \
  -no-reboot \
  -device virtio-net-device,netdev=net \
  -netdev user,id=net \
  -rtc base=utc
```

## 自动评测模式

普通 `make all` 构建不会设置 `OSKERNEL_RUN_SHELL`，因此产出的评测内核会执行 `task::add_initproc()`，进入内置 judge 流程。当前默认启用：

```text
basic_testcode.sh
busybox_testcode.sh
ltp_testcode.sh
lua_testcode.sh
libctest_testcode.sh
```

内核会从 ext4 镜像读取 LTP 可执行文件，逐个创建用户进程运行。

可以用如下方式启动 `make all` 产出的内核并保存输出：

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

## 官方 Alpine Linux `3.25.0` 与双架构自测

除 4 GiB 赛事镜像外，可直接体验无大镜像依赖的标准 Linux 路径：

```bash
# 双架构极简严格自测（19/19 PASS）
make selftest

# 双架构官方 Alpine Linux 3.25.0（串口交互）
make alpine-rv
make alpine-la

# 双架构官方 Alpine Linux 3.25.0（VirtIO-GPU 图形窗口，支持 fbtest / 2048）
make alpine-gui-rv
make alpine-gui-la
```

## LoongArch64 运行方式（历史 early 探针已演进为完整内核）

构建与运行 `kernel-la`（默认挂载 `sdcard-la.img`）：

```bash
make kernel-la
make run-la
make smoke-la
make alpine-la
```

> 注：LoongArch64 已完全接入统一 `rust_main()`、通用块设备（VirtIO-PCI）、VirtIO-GPU 2D (`/dev/fb0`)、ext4/VFS、128-bit LSX 向量上下文、两阶段 ELF 加载器与全套 Linux ABI 系统调用，不再停留在早期 halt 探针阶段。具体双架构实现差异详见 [status_and_arch_diff.md](status_and_arch_diff.md)。

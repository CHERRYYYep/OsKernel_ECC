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

LoongArch64 早期启动路径还需要 `loongarch64-unknown-none` Rust target 的 build-std 支持、
`rust-lld`、`llvm-objcopy` 和 `qemu-system-loongarch64`。当前 LoongArch64 只支持启动到
early halt，不支持用户态程序或 LTP。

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

`kernel-rv` 是完整 RISC-V 64 评测内核；`kernel-la` 是独立构建的 LoongArch64 ELF，只支持早期启动日志。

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

## LoongArch64 早期启动

构建 `kernel-la`：

```bash
make kernel-la
```

短超时启动，默认挂载根目录 `sdcard-la.img`：

```bash
timeout 8s make run-la
```

如需指定镜像：

```bash
timeout 8s make run-la LA_FS_IMG=/path/to/sdcard-la.img
```

等价 QEMU 命令：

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

当前预期输出包含：

```text
[kernel-la] Hello from LoongArch64
[kernel-la] clear_bss done
[kernel-la] heap init done
[kernel-la] trap init done
[kernel-la] paging status=Disabled
[kernel-la] pci scan bus0 devices=3 virtio_blk=true
[kernel-la] virtio-blk common base=0x40000000 features=(0x30006e74,0x00000101) num_queues=1 queue0_size=256 queue0_enable=0 status=0x00
[kernel-la] virtio-blk device cfg base=0x40002000 capacity_sectors=8388608 capacity_bytes=4294967296
[kernel-la] virtio-blk status reset=0x00 features_ok=0x0b accepted_version1=true driver_ok=0x0f final_reset=0x00
[kernel-la] virtio-blk read sector=2 used_id=0 used_len=513 req_status=0x00 ext4_magic=0xef53 first16=<bytes>
[kernel-la] virtio-blk read /musl/basic/exit sector=5216376 used_id=0 used_len=513 req_status=0x00 elf_magic=true elf_machine=0x0102 loongarch=true
[kernel-la] ext4 path read path=/musl/basic/exit len=60408 regular=true dir=false elf_magic=true elf_machine=0x0102 loongarch=true entry=0x1000 phnum=5 load_count=1 interp=/lib64/ld-linux-loongarch-lp64d.so.1 max_load_end=0x2818 loads=[#0:off=0x0,va=0x0,filesz=0x2818,memsz=0x2818,flags=rwx] tls=none load_plan=entry=0x1000,at_entry=0x1000,at_base=0x0,phdr=0x40,phent=56,phnum=5,heap=0x2818 load_pages=[#0:map=0x0..0x3000,pages=3,copy_off=0x0,copy=0x2818,zero=0x2818+0x0,perm=rwxU] load_pte=[#0:flags=0x1f,pte=0x1f,roundtrip=0x1f] load_data=loads=1,file=0x2818,mem=0x2818,bss=0x0,verified=0x2818,samples=[#0:7f454c46020101000000000000000000,digest=0x1e987cb9ff943233],page_images=[#0:map=0x0,copy_off=0x0,copy=0x1000,zero=0x2818+0x0,digest=0xe17fd583f581834b,sample=7f454c46020101000000000000000000,copied=true,zero=true],tail_page_images=[#0:map=0x2000,copy_off=0x0,copy=0x818,zero=0x2818+0x0,digest=0x3ab1906cec909768,sample=ff8bfe530c001500ffdffe539010c002,copied=true,zero=true] interp_path=/musl/lib/libc.so interp_len=1021832 interp_entry=0x78af8 interp_phnum=6 interp_load_count=2 interp_max_load_end=0xb6ee0 interp_loads=[#0:off=0x0,va=0x0,filesz=0xae65c,memsz=0xae65c,flags=r-x;#1:off=0xafb88,va=0xb3b88,filesz=0x8a4,memsz=0x3358,flags=rw-] interp_tls=none interp_plan=entry=0x40078af8,at_entry=0x40078af8,at_base=0x40000000,phdr=0x40000040,phent=56,phnum=6,heap=0x400b6ee0 interp_pages=[#0:map=0x40000000..0x400af000,pages=175,copy_off=0x0,copy=0xae65c,zero=0x400ae65c+0x0,perm=r-xU;#1:map=0x400b3000..0x400b7000,pages=4,copy_off=0xb88,copy=0x8a4,zero=0x400b442c+0x2ab4,perm=rw-U] interp_pte=[#0:flags=0x1b,pte=0x4000001d,roundtrip=0x1b;#1:flags=0x17,pte=0x40000000400b301f,roundtrip=0x17] interp_data=loads=2,file=0xaef00,mem=0xb19b4,bss=0x2ab4,verified=0xaef00,samples=[#0:7f454c46020101000000000000000000,digest=0x3902bcf578edf060;#1:e0f5070000000000e0f9070000000000,digest=0x999de7f2f91c54f],page_images=[#0:map=0x0,copy_off=0x0,copy=0x1000,zero=0xae65c+0x0,digest=0x86cff06eeae6ab4d,sample=7f454c46020101000000000000000000,copied=true,zero=true;#1:map=0xb3000,copy_off=0xb88,copy=0x478,zero=0xb442c+0x0,digest=0xe0d025540cb0ce13,sample=e0f5070000000000e0f9070000000000,copied=true,zero=true],tail_page_images=[#0:map=0xae000,copy_off=0x0,copy=0x65c,zero=0xae65c+0x0,digest=0xe66c30a1e74b8e74,sample=44e77f3ceb212faeba02a8323cf57f36,copied=true,zero=true;#1:map=0xb6000,copy_off=0x0,copy=0x0,zero=0xb6000+0xee0,digest=0xb93a0c83ce3b6325,sample=,copied=true,zero=true] combined_plan=entry=0x40078af8,at_entry=0x1000,at_base=0x40000000,phdr=0x40,phent=56,phnum=5,heap=0x400b6ee0 stack_plan=ustack=0x410b7000..0x410f7000,sp=0x410f6e40,argc=1,envc=4,argv0=0x410f6fef,env0=0x410f6f84,strings=0x410f6f84..0x410f7000,random=0x410f6f74,auxv=0x410f6e80,aux={3:0x40,4:56,5:5,6:4096,7:0x40000000,9:0x1000,25:0x410f6f74},tp=0x0 stack_image_plan=words=38,argc@0x410f6e40,argv=0x410f6e48..0x410f6e50,envp=0x410f6e58..0x410f6e78,auxv=0x410f6e80..0x410f6f70,aux_keys=[3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 17, 23, 25, 0],at_random@0x410f6f50,at_null@0x410f6f60,end=0x410f6f70,checks=argc:true,argv:true,envp:true,auxv:true,random:true,align:true stack_bytes_plan=written=0x1c0,digest=0x7edde1a74c41849c,argc=1,argv0=0x410f6fef,env0=0x410f6f84,at_random=0x410f6f74,at_null=0,argv0_sample=2f6d75736c2f62617369632f65786974,env0_sample=504154483d2e3a2f3a2f62696e3a2f73,checks=strings:true,words:true,random:true,bounds:true trap_context_plan=pc=0x40078af8,sp=0x410f6e40,tp=0x0,prmd=0x3,sp_reg=3,tp_reg=2,entry_ok=true,sp_ok=true,tp_ok=true,kernel_meta_zero=true,return_zero=true layout_check=ok=true,entry_interp=true,at_entry_app=true,phdr_app=true,stack=true,stack_image=true,stack_bytes=true,trap_context=true,data_verified=true,pte_roundtrip=true,app_pages=3,interp_pages=179
[kernel-la] scheduler probe complete trace=0x1234
[kernel-la] timer ticks=<nonzero counter>
[kernel-la] timer set next=<counter> delta=<delta>
[kernel-la] trap-return context probe returned exit_code=9
```

这条路径使用 QEMU `virt` 的 PCI virtio-blk 设备挂载 `sdcard-la.img`，但当前 LoongArch64
内核只做 early PCI config-space 扫描、BAR4 分配、virtio common/device cfg 读取和受控
`VERSION_1` feature/status 探针。探针会配置一个 early split virtqueue，读取 `sdcard-la.img`
的 sector 2 并检查 ext4 superblock magic `0xef53`；当前镜像中 `/musl/basic/exit` 是
LoongArch64 PIE ELF，early 探针还会按该文件当前 ext4 extent 读取首个 sector 并检查 ELF
magic 与 `e_machine=0x0102`。这部分已经使用 LoongArch early 只读 virtio-blk 设备上下文，
能在同一队列上连续发起同步 sector read，并通过 `ext4_view` 按路径读取 `/musl/basic/exit`
来验证文件长度、类型和 ELF 头，并通过本地 `ext4_view::Ext4::read_at` 只读取 ELF 元数据范围，
解析 entry、program header、`PT_INTERP` 和 load segment
边界，同时记录每个 `PT_LOAD` 的 offset、virtual address、file/memory size、ELF flags 和
`PT_TLS` 元数据。当前 musl interpreter 会映射到镜像内的 `/musl/lib/libc.so` 并解析其 ELF
header 和 load segments。日志中的 `load_plan`、`interp_plan` 和 `combined_plan` 会报告
后续用户 ELF 加载需要的入口、`AT_ENTRY`、`AT_BASE`、`AT_PHDR`、`AT_PHENT`、`AT_PHNUM`
和 heap bottom，其中 `combined_plan` 对齐当前 `MemorySet::from_elf_with_interp` 的
app/interpreter 组合语义；`load_data` 和 `interp_data` 会按 `PT_LOAD` 从 ext4 分块读取完整
file range，记录 verified 字节数、segment 起始样本和 digest，并累计未来 segment copy 和
zero-fill 需要处理的 file/memory/bss 字节数，同时在 `page_images` 中构造每个可见
`PT_LOAD` 首个和最后一个 4 KiB 用户页的 early 静态字节镜像并校验 copy 区和 zero 区；`load_pages`
和 `interp_pages` 会按 4 KiB 页计算每段用户映射范围、页数、段内 copy offset、zero-fill
范围和权限；`load_pte` 和 `interp_pte` 会用 LoongArch PTE 编码预览用户 leaf 权限并校验
generic flags roundtrip；`stack_plan` 会按当前 `ProcessControlBlock::push_args` 布局计算 LoongArch
初始用户栈范围、最终 `sp`、`argv`/`envp` 字符串地址、`AT_RANDOM` 和关键 auxv 项；`stack_image_plan`
会进一步预览初始用户栈的 word-level 内容，检查 `argc`、`argv`、`envp`、auxv key 顺序、
`AT_RANDOM` 和 `AT_NULL` slot 地址；`stack_bytes_plan` 会把该布局写入 LoongArch early
静态栈字节镜像，并读回 `argc`、`argv0`、`env0`、`AT_RANDOM`、`AT_NULL`、字符串样本和
random 字节；`trap_context_plan`
会用当前 LoongArch64 `TrapContext::app_init_context` 预览初始用户现场，检查 interpreter
入口、用户栈和 TLS thread pointer 寄存器。`layout_check` 会把入口、app auxv 地址、栈范围、
用户栈内容预览、栈字节镜像、trap context、PTE flag roundtrip、完整 segment 读取结果和首尾用户页字节镜像做一次一致性校验。这仍只是过渡探针。探针结束后会把
device status 复位回 0；尚未把 virtio-blk 接入通用块设备、VFS、用户 ELF 加载或通用 syscall
dispatch，因此不会运行用户程序或进入 LTP。

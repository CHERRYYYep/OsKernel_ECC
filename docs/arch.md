# 体系结构层

## 目标架构

当前支持双架构目标：

```text
riscv64gc-unknown-none-elf
loongarch64-unknown-none
```

- RISC-V 64 运行在 QEMU `virt` machine 上，内核在 OpenSBI 之后运行于 S-mode，用户程序运行于 U-mode。
- LoongArch64 运行在 QEMU `virt` machine 上，内核运行于 PLV0，用户程序运行于 PLV3，通过 `virtio-blk-pci` 访问 `sdcard-la.img`，并通过 ACPI GED (`0x100e_001c`) 完成正常关机。

## 架构抽象层边界

当前抽象层按 `target_arch` 在 `os/src/arch/mod.rs` 分发，保持 RISC-V 64 路径零回归并复用全部上层内存、调度、VFS 与系统调用子系统：

1. `os/src/arch/mod.rs` 按 `target_arch = "riscv64"` / `"loongarch64"` 暴露 `arch::platform`、`arch::paging`、`arch::trap`、`arch::trap_context`、`arch::context`、`arch::switch`、`arch::sync_exec_code`、`arch::syscall_clone_args`、`arch::patch_user_exec_pages` 与 `arch::log_compat_summary`。
2. `os/src/arch/riscv64/` 封装 `entry.S`、`linker.ld`、`trap.S`、`switch.S`、OpenSBI、QEMU virt 板级常量与退出设备、SV39 高半内核（`0xffff_ffc0_8020_0000`，用户页表共享 `KERNEL_SPACE` 顶级页表 `L2[256..512]`，消除 Trampoline 页与同进程 trap 页表切换）与上下文切换。
3. `os/src/arch/loongarch64/` 对称封装 `entry.S`、`linker.ld`、`trap.S`、`switch.S`、ns16550a UART、ACPI GED 关机、PCI `virtio-blk` 持久化块设备（`PciVirtioBlockDevice`）、硬件 DMW 直映高半区内核（`DMW1 = 0x9000_0000_xxxx_xxxx` 运行全部内核代码/数据/堆/内核栈，`DMW0 = 0x8000_0000_xxxx_xxxx` 访问 MMIO，内核彻底绕过页表与 TLB，用户页表仅保留纯用户映射与 `SIGRETURN_TRAMPOLINE`）、4 级用户页表与软件 TLB refill、PLV0/PLV3 trap（含每任务标量 FPU `$f0..$f31`/`$fcsr0`/`$fcc0..$fcc7` 保存与恢复），以及可关闭、可观测的 QEMU `virt` 8.x `ll.{w,d}` 兼容选项（可通过 `OSKERNEL_DISABLE_QEMU_LA_LL_WORKAROUND=1` 关闭）。

双架构共用唯一 Rust 入口 `os/src/main.rs`（`rust_main()`）以及统一 ELF 加载器 `os/src/task/elf_loader.rs`（VFS 库路径别名、虚拟 BusyBox 命令条目与空 `PT_DYNAMIC` 例外统一收敛在 `config::RootfsCompatConfig`，可通过 `OSKERNEL_STRICT_ROOTFS=1` 关闭），`os/src/config.rs` 与 `os/src/task/switch.rs` 通过 `arch` 层转发，不再保留 `os/src/bin/kernel_la.rs`、`os/src/boards/qemu.rs` 或 `os/src/sbi.rs`。

## 构建产物

根目录 `make all` 使用同一 `--bin os` 分别针对双架构目标编译，产出 `kernel-rv` 与 `kernel-la`：

- `kernel-rv` / `kernel-la`：默认启动交互式 `/musl/busybox sh`（`make run` / `make run-la`）；支持通过 `OSKERNEL_INIT=/path` 指定单脚本或单 ELF 作为首进程，通过 `OSKERNEL_RUN_TESTS=1`（或 `make test-rv` / `make test-la`）启动可选的内置回归测试套件 `os/src/task/test_runner.rs`。

`make run-la` 使用 `kernel-la` 和 `sdcard-la.img` 启动 QEMU `virt`，并通过
`virtio-blk-pci` 挂载磁盘镜像。当前 LoongArch64 内核已有 early PCI ECAM config-space
扫描，可在 bus 0 发现 QEMU virtio-blk PCI function，解析 modern virtio-pci capability，
并为 virtio-blk BAR4 分配 early MMIO window 后读取 common cfg。当前探针会读取 feature
page 0/1、queue 0 上限、queue enable 状态和 virtio-blk device cfg 中的容量；在 QEMU
`sdcard-la.img` 路径上观察到 feature pages 为 `0x30006e74`/`0x00000101`、queue 0 size
为 256、容量为 8388608 sectors/4 GiB。探针还会执行受控 status 序列：reset、ACKNOWLEDGE、
DRIVER、仅写入 `VERSION_1`、检查 `FEATURES_OK`，再配置一个 8-entry split virtqueue，发出
只读 virtio-blk 请求读取 sector 2，并在 `sdcard-la.img` 中验证 ext4 superblock magic
`0xef53`。镜像根目录包含 `glibc/` 和 `musl/`，`/musl/basic/exit` 是 LoongArch64 PIE ELF，
解释器为 `/lib64/ld-linux-loongarch-lp64d.so.1`；early 探针会按当前 ext4 extent 读取该文件
首个 sector，验证 ELF magic 和 `e_machine=0x0102`。在此基础上，early virtio-blk 上下文
已经实现 `ext4_view::Ext4Read`，可通过 ext4 路径读取 `/musl/basic/exit`，并在当前镜像中观察到
长度为 60408、普通文件且不是目录，读取内容的 ELF magic 和 `e_machine=0x0102` 也与 LoongArch64
匹配。该探针还会通过本地 `ext4_view::Ext4::read_at` 仅读取 ELF header、program header table
和 `PT_INTERP` 字节，解析入口地址、program header 数量、`PT_LOAD` 数量、解释器路径和
load segment 最大结束地址，并记录每个 `PT_LOAD` 的 file offset、virtual address、file size、
memory size、ELF flags 以及 `PT_TLS` 元数据。当前 `/musl/basic/exit` 观察到
`entry=0x1000`、`phnum=5`、`load_count=1`、`interp=/lib64/ld-linux-loongarch-lp64d.so.1`
和 `max_load_end=0x2818`。镜像中没有 `/musl/lib/ld-linux-loongarch-lp64d.so.1`，与 RISC-V
路径相同，LoongArch early 探针会把该 musl interpreter 映射到 `/musl/lib/libc.so`，并观察到
`interp_len=1021832`、`interp_entry=0x78af8`、`interp_phnum=6`、`interp_load_count=2`
和 `interp_max_load_end=0xb6ee0`；当前 app 的 load segment 为 offset `0x0`、virtual address
`0x0`、file/memory size `0x2818`、flags `rwx`，interpreter 的两个 load segment 分别为
`r-x` 和 `rw-`。探针还会计算 `load_plan`、`interp_plan` 和 `combined_plan`，报告入口地址、
`AT_ENTRY`、`AT_BASE`、`AT_PHDR`、`AT_PHENT`、`AT_PHNUM` 和 heap bottom；其中
`combined_plan` 使用 app 的 auxv program-header 信息和 interpreter base/entry，语义对齐后续
`MemorySet::from_elf_with_interp`/`ElfInfo` 路径。`load_data` 和 `interp_data` 会进一步按
`PT_LOAD` 的 file range 从 ext4 分块读取完整 segment 内容，记录 verified 字节数、segment
起始样本和 digest，并累计 file bytes、memory bytes 和 zero-fill bss bytes。每个可见
`PT_LOAD` 还会构造首个和最后一个 4 KiB 用户页的 early 静态字节镜像，报告 `page_images`
和 `tail_page_images` 中的映射起点、页内 copy offset、copy/zero-fill 范围、整页 digest、样本，以及 copy 区和 zero 区校验结果，
用于验证后续真实 loader 的 segment copy 和 bss 清零输入范围。`load_pages` 和
`interp_pages` 则按 4 KiB 用户页计算每个 load segment 的映射范围、页数、copy offset、
zero-fill 范围和用户权限，为后续实际建立 LoongArch 用户地址空间提供页级计划。`stack_plan`
按照当前通用 `ProcessControlBlock::push_args` 栈布局计算用户栈范围、最终 `sp`、`argv`/`envp`
字符串位置、`AT_RANDOM` 和关键 auxv 项，供后续 LoongArch ABI 用户栈写入路径对照。`stack_image_plan`
进一步按 word-level 预览初始用户栈内容，记录 `argc`、`argv`、`envp`、auxv key 顺序、
`AT_RANDOM` 和 `AT_NULL` slot 地址，并检查这些地址与 `stack_plan` 中的字符串区、random
区和 auxv 起点一致。`stack_bytes_plan` 会把同一布局写入一块 LoongArch early 静态栈字节镜像，
再读回 `argc`、`argv0`、`env0`、`AT_RANDOM`、`AT_NULL`、字符串样本和 random 字节，并记录
digest，作为后续真实用户页写入路径的字节级对照。`trap_context_plan`
会用当前 LoongArch64 `TrapContext::app_init_context` 预览初始用户现场，检查 interpreter
入口写入 `ERA`、用户栈写入 `$sp`、TLS thread pointer 写入 `$tp`，并确认早期占位的
kernel token、kernel stack 和 trap handler metadata 仍为 0。`layout_check`
会统一校验 interpreter entry、app entry、`AT_PHDR`、用户栈范围、用户栈内容预览、栈字节镜像、trap context、LoongArch 用户 PTE flag
roundtrip、完整 segment 读取结果以及首尾用户页 copy/zero 字节镜像是否与
后续真实用户页表布局一致。固定 sector 的 ELF 头检查仍保留为过渡对照。当前 virtqueue 和请求 buffer 仍是
LoongArch early 静态存储，不是通用 `BlockDevice` 实现；尚未接入 VFS、用户 ELF 加载或正式测试调度。

## 地址空间

内核使用 RISC-V SV39 页表。主要架构常量由 `os/src/arch/riscv64/paging.rs` 和
`os/src/arch/riscv64/platform.rs` 定义，并经 `os/src/config.rs` 兼容导出：

```text
PAGE_SIZE = 0x1000
KERNEL_STACK_SIZE = 8 KiB
USER_STACK_SIZE = 256 KiB
KERNEL_HEAP_SIZE = 64 MiB
MEMORY_END = 0x88000000
TRAMPOLINE = usize::MAX - PAGE_SIZE + 1
TRAP_CONTEXT_BASE = TRAMPOLINE - PAGE_SIZE
```

内核页表由 `MemorySet::new_kernel()` 构造，并在 `mm::init()` 中激活。页表切换通过
`arch::riscv64::paging::activate_token()` 写入 `satp` 后执行 `sfence.vma`。

## QEMU virt 平台

板级基础常量已收敛至 `os/src/arch/riscv64/platform.rs` 与 `os/src/arch/loongarch64/platform.rs`，上层统一通过 `arch::platform` 使用。RISC-V 依赖的主要设备包括：

1. SBI console，用于字符输入输出。
2. SBI timer，用于时钟中断。
3. virtio-blk MMIO 设备，用于访问测试镜像。
4. QEMU exit device，用于在评测流程完成后退出模拟器。

virtio-blk 使用固定 MMIO 地址：

```text
0x1000_1000: judge ext4 disk
0x1000_2000: optional easy-fs disk
```

## LoongArch64 早期内存布局

LoongArch64 当前只支持 QEMU `virt` 上的早期内核入口，不启用分页。阶段 10 的执行假设是
链接地址、加载地址和当前执行地址一致：

```text
kernel link/load base: 0x9000_0000
boot stack:           .bss.stack, 64 KiB
early heap:           .bss.heap, 128 KiB
UART MMIO:            0x1fe0_01e0, ns16550a
low memory window:    0x0000_0000..0x1000_0000
high memory window:   0x9000_0000..0xc000_0000
MEMORY_END:           0xc000_0000
CLOCK_FREQ:           100000000
MMIO ranges:          UART, PCI I/O, PCI ECAM, PCI MMIO window
```

`rust_main_la()` 会先通过早期 UART 输出日志，然后清理 linker script 提供的 `sbss..ebss`，
再初始化私有 early heap，并用一次 `Box` 分配做 smoke test。early heap 当前为 128 KiB，
用于容纳 `ext4_view` 加载元数据和 early ELF 元数据探针；解释器 ELF 不再整文件读入 early heap。
该路径会报告 `arch::platform::CLOCK_FREQ`、`MMIO` range 数量，以及以 linker `ekernel` 到
`arch::platform::MEMORY_END` 计算出的通用 frame allocator 计划范围，作为后续接入
`timer`、`MemorySet::new_kernel()` 和 `mm::init()` 的边界检查。LoongArch64 early binary
现在还会在 heap 初始化后初始化通用 frame allocator，并执行一次 frame 分配、释放、回收再分配
探针，确认 `ekernel..MEMORY_END` 页帧范围和 `FrameTracker` 清零路径可用；当前仍不初始化
`MemorySet`，也尚未把通用页表、TLB 管理或用户态调度接到正式内核路径。

LoongArch64 paging 当前只建立准备边界，不启用硬件分页：

```text
page size:          4096
page size bits:     12
page table levels:  4
pte count/page:     512
PA width:           48
VA width:           48
TRAMPOLINE:         0x0000_7fff_ffff_f000
TRAP_CONTEXT_BASE:  0x0000_7fff_ffff_e000
status:             Disabled
```

`os/src/arch/loongarch64/paging.rs` 当前提供 LA64 4 KiB 页的地址 mask、sign extension、
4 级 VPN index 分解、PTE PPN 编码、root token 编码和本地 TLB flush 边界。PTE 准备层使用
LoongArch64 硬件 PTE 位：`V`、`D`、`PLV`、`MAT`、`G`、`NR`、`NX` 和 `RPLV`；普通 RAM
默认按 coherent cached 记录，MMIO 后续应使用 uncached MAT。中间 page-table entry 与 leaf
mapping 分开编码：table entry 只记录下级页表 PPN 和 `V`，leaf entry 才记录权限、缓存属性和
`NR`/`NX`。
`TRAMPOLINE` 和 `TRAP_CONTEXT_BASE` 已作为 LoongArch64 用户虚拟地址保留边界接入通用
`config.rs`；它们位于当前 QEMU `virt` 报告的 47-bit virtual address 范围内，避免使用
RISC-V 风格 all-ones 高地址触发 LoongArch 地址异常。
LoongArch64 early binary 还会通过通用 `mm/address.rs` 的 `VirtAddr`、`PhysAddr` 和
`VirtPageNum::indexes()` 做地址换算探针，验证 kernel base、UART physical address 和 early
用户栈样本地址在 LoongArch paging constants 下的页号、页内偏移和 VPN index。该探针只使用地址
类型和纯换算接口，不解引用 physical page，也不初始化 `PageTable`、`MemorySet` 或 frame allocator。
`PageTableEntry` 与 `PTEFlags` 的纯值编解码已拆到 `mm/pte.rs`，RISC-V 完整页表实现和
LoongArch64 early binary 共同使用这组通用类型。LoongArch64 探针只构造一个内核页样本 PTE，
检查 PPN、generic flags、valid/readable/writable/executable 和 empty entry roundtrip；它不分配
页表页、不解引用 physical page，也不安装或激活 `PageTable`。

该阶段会读取并报告 `CSR.CRMD`、`CSR.PGDL`、`CSR.PGDH`、`CSR.PWCTL0`、`CSR.PWCTL1`、
`CSR.STLBPGSIZE`、`CSR.RVACFG` 和 direct mapped window CSR 的当前值，并计算计划用于
4 KiB、4 级页表的 page-walk 控制值。early 启动路径会在私有、页对齐的静态存储中构造一份
可检查的 LoongArch 根页表样本，覆盖当前 linker script 的 `skernel..ekernel` 内核早期范围和
UART MMIO 页面，用于验证 root token、VPN index、连续 leaf 映射和 PTE flag 编码边界。该构造
会报告页数和是否完整覆盖当前 early kernel leaf tables；当前样本允许 kernel 映射跨相邻两张
L3 leaf table，以覆盖较大的 `skernel..ekernel` 范围。如果未来内核镜像跨出
当前固定表容量，该自检会报告 `complete=false`，而不会把不完整映射安装给硬件。

如果 early root table 完整覆盖当前 early kernel 范围，启动路径会把 root table 物理地址写入
`CSR.PGDL`/`CSR.PGDH`，并写入 `CSR.PWCTL0`、`CSR.PWCTL1`、`CSR.STLBPGSIZE` 和
`CSR.RVACFG` 后读回报告；同时预配置 `CSR.DMWIN0` 为 PLV0 uncached direct map、`CSR.DMWIN1`
为 PLV0 cached direct map。启动日志会解码计划写入的 page-walk layout，检查 `PTBASE/PTWIDTH`
和各级 `DIRBASE/DIRWIDTH` 是否覆盖完整 36-bit VPN，并确认 64-bit PTE/table width 与当前软件构造的
4 KiB、512-entry、4 级表一致。启动日志还会用软件 walk 检查 early root table 是否覆盖 `_start`、
`loongarch_trap_entry`、boot stack、early page table storage 和 UART MMIO，并报告当前链接地址是否
直接命中 DMW 段、未来可使用的 DMW alias，以及 early table entry 的 raw flags。日志还会集中报告
`translation-ready` 条件，包括计划的 `CRMD` 目标值、root CSR 是否指向 early root、page-walk CSR
是否读回匹配、DMW 是否已配置、`EENTRY` 是否仍指向当前 trap entry，以及 trap/report/check 路径是否
都能被 early root table 软件 walk 覆盖。
QEMU LoongArch64 CPU 的 `CPUCFG2.PTW=false`、`CPUCFG2.LSPW=true`，因此后续不能依赖硬件 page table
walker 直接消费 `PWCTL0/PWCTL1` 完成 refill，需要实现软件 TLB refill 路径。`CSR.TLBRENTRY` 已指向
独立的 `loongarch_tlb_refill_entry` cached DMW alias，而不是普通 fatal trap entry；启动日志会报告
`alias_match` 和 `tlbr_walk`，用于确认 refill 入口自身不依赖尚未填入 TLB 的 translated mapping。
当前 refill entry 会在受控探针中读取 `TLBRBADV`，按 8 KiB pair 对齐后软件遍历
`EARLY_PAGE_TABLES` 这份 early root table，并用 `TLBREHI`/`TLBRELO0`/`TLBRELO1` 专用 CSR
填入 TLB；`refill-probe` 会记录触发次数、最后一次 `TLBRBADV` 和 UART LSR 读值，用于证明
on-demand refill 入口能够从软件 walk 返回到触发指令。该路径仍只覆盖 early root table 中已经建立的
内核早期范围和 UART MMIO 映射，不是通用进程地址空间 refill。LoongArch64 early UART 会在
`CSR.CRMD.PG` 打开后自动使用 `DMWIN0` uncached alias 访问 UART MMIO，避免分页启用后的诊断输出
再次依赖低地址翻译。
当前还会在分页关闭状态下执行一次受控 TLB fill/readback 探针：为 early kernel 入口所在的 8 KiB
TLB pair 写入 `CSR.TLBIDX`、`CSR.TLBEHI`、`CSR.TLBELO0` 和 `CSR.TLBELO1`，执行 `tlbfill`，再通过
`tlbsrch`/`tlbrd` 读回并报告 `search_hit`、`read_ps`、`low_match` 和 `high_match`。该探针用于验证
手工 TLB entry 编码和 QEMU TLB 指令路径。若 translation-ready 和 TLB fill/readback 探针都满足，
启动路径会预填 early kernel 覆盖范围内的 TLB pair，短暂写入目标 `CSR.CRMD` 打开 `PG` 并关闭 `DA`，
在地址翻译开启状态下通过 DMW UART 打印 `pg-probe-live`，随后恢复原 `CSR.CRMD` 并执行本地 `invtlb`。
该受控探针只证明当前 early kernel 代码、数据和 UART 诊断路径能在预填 TLB 下短暂执行；它还没有把
分页切换接入 `mm::init()`、软件 TLB refill、用户地址空间或调度路径。
`activate_token()` 当前会安装 LoongArch root token、page-walk CSR 和 DMW CSR，然后执行本地
`invtlb`；它故意不设置 `CSR.CRMD.PG`，因为永久打开分页还需要完整 kernel mapping、可恢复 trap
路径和后续用户态返回路径。early 启动日志会报告 `activate-token`，确认 `PGDL/PGDH`、page-walk CSR
和 DMW CSR 与 early root token 匹配且 `PG` 仍保持关闭。共享的 `MemorySet`、`PageTable`、
RISC-V SV39 PTE flags、`satp` 和 `sfence.vma` 路径保持不变。

LoongArch64 timer 当前已能通过 `rdtime.d` 读取 architectural stable counter，并通过
`CSR.TCFG`/`CSR.TICLR` 设置下一次本地 timer。早期启动路径尚未开启全局中断、timer
interrupt dispatch 或 scheduler tick；当前 LoongArch early binary 已通过通用 `timer::get_time()`、
`timer::get_time_ms()`、`timer::get_time_us()` 和 `timer::set_next_trigger()` 做只读/设置探针，
但依赖 task wait queue 的 timer condvar 仍只在完整内核路径编译，不代表已经支持抢占调度。
QEMU `virt` 的退出设备尚未接入，`shutdown()`、`exit_success()` 和
`exit_failure()` 仍会打印 unsupported 日志后 halt，验证时依赖 `timeout` 结束模拟器。

## Trap 与上下文切换

体系结构相关的高风险代码集中在：

```text
os/src/arch/riscv64/trap.rs
os/src/arch/riscv64/switch.rs
os/src/arch/riscv64/trap.S
os/src/arch/riscv64/trap_context.rs
os/src/arch/riscv64/switch.S
os/src/arch/riscv64/context.rs
```

`TrapContext` 保存用户态 trap 现场，`TaskContext` 保存内核任务调度现场。trap 返回通过 trampoline 代码恢复用户寄存器和用户页表，context switch 通过 `__switch` 在内核栈之间切换。

当前整理没有改变结构体布局、汇编保存约定、寄存器偏移或 `sret` 返回路径。相关假设如下：

1. OpenSBI 进入后内核运行于 RISC-V S-mode。
2. 用户程序运行于 U-mode，并通过 `ecall` 进入内核。
3. trap entry 保存通用寄存器、`sstatus` 和 `sepc` 到 `TrapContext`。
4. trap return 通过 `__restore` 切回用户页表并执行 `sret`。
5. `__switch` 遵循 RISC-V calling convention，只保存和恢复 callee-saved 寄存器、`ra` 与 `sp`。

LoongArch64 当前只有 early trap 框架：

1. `os/src/arch/loongarch64/trap.rs` 设置 `CSR.EENTRY`。
2. `os/src/arch/loongarch64/trap.S` 在固定 320 字节栈帧中保存 `$r0..$r31`、`CSR.ERA`、
   `CSR.PRMD`、`CSR.ESTAT` 和 `CSR.BADV`，调用 Rust handler 后恢复寄存器、写回 `PRMD/ERA`
   并执行 `ertn`。
3. Rust handler 当前只对受控 early probe 做可恢复处理。kernel-mode breakpoint
   (`ecode=0xc`) 会跳过 `break 0` 指令；kernel-mode syscall (`ecode=0xb`) 按
   LoongArch ABI 读取 `$a7` 和 `$a0..$a5` 后返回 `-ENOSYS`。
4. 启动路径还包含一个 early PLV3 `ertn`/syscall probe：汇编保存当前 kernel `sp/ra`，
   使用静态 probe 栈设置 `CSR.PRMD.PPLV=3` 后 `ertn` 到内核映像内的受控代码。该代码只执行
   `write(fd=1, buf, len)` 和 `exit(code)`；`write` 只接受 probe 自己的静态字符串地址和长度，
   `exit` 会记录退出码并把 trap return 改写到 PLV0 resume stub。该路径只验证用户态返回和
   syscall ABI，不代表已支持正式用户进程、用户地址空间或通用用户指针复制。
5. 其他异常仍通过 early UART 打印
   `ESTAT` 的 `ecode`/`esubcode`、`ERA`、`BADV`、`EENTRY`、`PRMD`、`BADI`、`PGD`、
   `ASID` 和 TLB 相关 CSR，然后 halt。
6. `os/src/arch/loongarch64/trap_context.rs` 已定义独立的 `TrapContext`，保存 `$r0..$r31`、
   `CSR.ERA`、`CSR.PRMD`、`CSR.ESTAT`、`CSR.BADV`、kernel token、kernel stack 和 trap
   handler 地址；启动日志会报告结构大小、关键字段偏移和 syscall ABI 寄存器。
7. LoongArch Linux syscall ABI 当前记录为 `$a7`/`$r11` 传 syscall number，`$a0..$a5`/`$r4..$r9`
   传参数，`$a0`/`$r4` 返回结果。该 ABI 边界尚未接入通用 syscall dispatch。
8. 用户栈指针、返回值、kernel stack 和 TLS thread pointer 的 trap context 写入已经通过
   架构方法封装。RISC-V 的静态 TLS thread-pointer offset 保持 `0x800`；LoongArch64 当前记录
   `$tp`/`$r2` 和 `TLS_TP_OFFSET=0`，供后续 LoongArch 用户 ELF 初始化使用。
9. 通用 trap 和 signal 路径对 syscall number、syscall 参数、返回值寄存器和用户 PC 的访问已经
   通过 `TrapContext` 方法封装，避免在公共代码中直接写 RISC-V `x[]` 或 `sepc` 字段。
10. `TrapContext::app_init_context()` 会把 LoongArch64 初始 `CSR.PRMD.PPLV` 设置为 PLV3，
   供后续用户态 `ertn` 恢复路径使用。
11. 当前仍不支持正式用户进程、通用用户态 syscall dispatch、定时器中断 dispatch 或进程异常恢复。

LoongArch64 context switch 当前已有 early probe：

1. `os/src/arch/loongarch64/context.rs` 定义独立的 `TaskContext`，不复用或改变 RISC-V `TaskContext`。
2. `os/src/arch/loongarch64/switch.S` 导出 `__switch`，保存并恢复 `$r1`、`$r3`、`$r22` 和 `$r23..$r31`。
3. 当前 LoongArch64 启动路径会构造一个静态栈上的 kernel context，实际通过 `__switch` 切到
   probe 入口，再通过同一个 `__switch` 切回原内核栈，并用 stage 断言验证往返控制流。
4. 启动路径还包含一个 LoongArch-only cooperative scheduler probe：两个静态 kernel task 进入
   FIFO 顺序，分别 `yield` 回 idle context 后再被恢复一次，用 trace `0x1234` 验证多任务轮转和
   context continuation。
5. 这些 probe 只验证 LoongArch LP64 callee-saved context switch ABI 和最小调度控制流，尚未接入
   通用 `task::run_tasks`、ready queue 或正式进程调度。
6. `TaskContext::goto_trap_return()` 已在 LoongArch64 后端提供同名架构入口，供通用 task
   代码构造初始上下文。该入口当前能在受控 probe 模式下读取静态 `TrapContext`，恢复
   `$r1..$r31`、`CSR.PRMD` 和 `CSR.ERA`，并执行 `ertn` 进入 PLV3 静态测试代码。非 probe
   路径仍会报告 unsupported 并 halt，尚未恢复正式用户地址空间。
7. 启动路径末尾会通过 `__switch` 切入一个由 `TaskContext::goto_trap_return()` 构造的上下文，
   验证通用 task 初始入口能被 LoongArch context switch 到达。该探针现在会通过
   `TrapContext` 恢复到 PLV3，执行受控 `write`/`exit(9)`，再返回 PLV0 完成检查后 halt。
8. RISC-V 的 `TaskContext` 布局、`os/src/task/switch.S` 和 `sret` 路径保持不变。

## LoongArch64 运行时与 ABI 要点

LoongArch64 内核已启用 4 级页表、`CSR.CRMD.PG` 地址翻译、用户态调度与完整自动评测，关键架构设计如下：

1. **内存与外设布局**：内核链接并运行于 `0x9000_0000..0xc000_0000`（`KERNEL_HEAP_SIZE = 64 MiB`，`KERNEL_STACK_SIZE = 16 KiB`），`CSR.DMWIN0` 映射 PLV0 uncached MMIO（含 UART `0x1fe0_01e0` 与 ACPI GED `0x100e_001c`），`CSR.DMWIN1` 映射 PLV0 cached RAM。
2. **软件 TLB Refill**：QEMU `virt` 报告 `CPUCFG2.PTW=false`，因此 `loongarch_tlb_refill_entry` 使用 `CSR.TLBRSAVE (0x8b)` 保存被打断的 `$sp` 并切换到独立 4 KiB 物理栈 `LOONGARCH_TLB_REFILL_STACK_TOP`，遍历 4 级页表并执行 `tlbfill`。
3. **块设备与 VFS**：`PciVirtioBlockDevice` 在初始化时配置 PCI `virtio-blk` BAR4 并保持持久化 virtqueue，接入 `TEST_BLOCK_DEVICE`，与 RISC-V 共享 `os/src/fs/ext4.rs`（含单实例 `Ext4` 与 `Arc<Vec<u8>>` 文件缓存）及 `os/src/fs/inode.rs` overlay。
4. **Trap、信号与定时器**：`la_trap::init()` 设置 `CSR.EENTRY` 并使能标量 FPU（`CSR.EUEN.FPE`）；`enable_timer_interrupt()` 开启 `CSR.ECFG.LIE[11]`；用户初始 `CSR.PRMD` 设置 `PPLV=3 | PIE=1`。`handle_scheduled_user_trap` 统一处理时钟中断抢占、系统调用、lazy anonymous page fault（`PIL/PIS/PME/PIF`）及信号投递。因 LoongArch64 `musl` 不提供用户态 `__restore_rt`，内核在 `SIGRETURN_TRAMPOLINE` 映射独立 4 KiB 只读可执行页提供 `ori $a7, $zero, 139; syscall 0`。
5. **ABI 差异**：
   - `sys_uname` 在 LoongArch64 返回 `loongarch64`。
   - `clone`（syscall 220）参数顺序为 `(flags, stack, ptid, ctid, tls)`，在 `os/src/syscall/mod.rs` 中将 `args[3]` 与 `args[4]` 映射给通用 `sys_clone(..., tls, ctid)`。
   - 动态链接器 `/lib64/ld-musl-loongarch*` 与 `/lib64/ld-linux-loongarch-lp64d.so.1` 按可执行文件路径区分映射到 `/musl/lib/libc.so` 与 `/glibc/lib/ld-linux-loongarch-lp64d.so.1`。
   - 启动期通过 `needs_ll_rd_eq_rj_workaround()` 检测 QEMU 8.x `trans_ll_w` 对 `ll.{w,d} rd, rd, 0` 破坏 `lladdr` 的缺陷；仅在受影响平台上，对新装载的可执行用户页中紧随 `addi.d rd, rj, si12` 的 `ll.{w,d} rd, rd, 0` 做语义等价重写（`ll.{w,d} rd, rj, si12`）。

## ABI 约定

系统调用遵循 Linux/RISC-V 与 Linux/LoongArch64 通用寄存器约定：

```text
a7: syscall number
a0-a5: syscall arguments
a0: return value
```

成功通常返回非负值，错误返回负 errno，例如未实现系统调用返回 `-38` (`ENOSYS`)。

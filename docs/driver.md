# 设备驱动

## 总览

设备驱动代码位于 `os/src/drivers/`，对称支持 **RISC-V 64（VirtIO-MMIO）** 与 **LoongArch64（VirtIO-PCI）** 的块设备与 2D 图形设备：

```text
drivers/
├── mod.rs
├── block/
│   ├── mod.rs
│   └── virtio_blk.rs     # RV64 VirtIO-MMIO 块设备与 VirtioHal（含 DMA FrameTracker）
└── gpu/
    └── mod.rs            # 统一 GpuDevice trait、RV64 MMIO VirtIO-GPU 与 LA64 PCI VirtIO-GPU
```

- **RISC-V 64**：串口与定时器经由 OpenSBI；VirtIO 设备挂载在 MMIO 槽位 `0x1000_1000..0x1000_9000`；关机通过 `sifive_test`（`0x10_0000`）。
- **LoongArch64**：串口直连 MMIO UART0（`0x1fe0_01e0`），定时器直连 `CSR.TCFG`/`CSR.TICLR`；VirtIO 块设备与 GPU 经由 `os/src/arch/loongarch64/pci.rs` 扫描与 BAR 分配器驱动；关机通过 ACPI GED（`0x100e_001c`）配合 `dbar 0` + `idle 0`。

## virtio-blk

`VirtIOBlock` 封装 `virtio_drivers::VirtIOBlk`，并实现 `easy_fs::BlockDevice` trait：

```rust
fn read_block(&self, block_id: usize, buf: &mut [u8]);
fn write_block(&self, block_id: usize, buf: &[u8]);
```

为了满足 DMA 缓冲区对齐和块大小要求，驱动内部使用 512 字节 bounce buffer。

## MMIO 地址

QEMU virt 平台使用固定 MMIO 地址：

```text
VIRTIO0_MMIO = 0x1000_1000
VIRTIO1_MMIO = 0x1000_2000
```

`VIRTIO0_MMIO` 对应评测 ext4 镜像，是当前运行路径的主要块设备。

`VIRTIO1_MMIO` 对应可选 `disk.img`，如果设备不存在，easy-fs 相关块设备会保持为 `None`，测试会跳过。

## VirtIO-GPU 2D 与 `/dev/fb0`

`os/src/drivers/gpu/mod.rs` 定义统一的 `GpuDevice` 抽象，并分别提供：
- **RV64**：基于 `virtio-drivers` 的 MMIO VirtIO-GPU 2D 驱动；
- **LA64**：基于 `os/src/arch/loongarch64/pci.rs` 的 PCI VirtIO-GPU 2D 驱动。

帧缓冲物理页由连续 `Arc<FrameTracker>` 持有，上层 [os/src/fs/fb.rs](../os/src/fs/fb.rs) 将其暴露为标准 Linux LP64 `/dev/fb0` 字符设备，支持 `FBIOGET_FSCREENINFO`、`FBIOGET_VSCREENINFO`、`FBIOPUT_VSCREENINFO`、`FBIOPAN_DISPLAY`、零拷贝 `mmap(MAP_SHARED)` 与 `fsync`/`fdatasync` 刷屏。

## VirtioHal

`VirtioHal` 为 virtio-drivers 提供：

1. `dma_alloc`：从 frame allocator 分配连续物理页并保存 `FrameTracker`。
2. `dma_dealloc`：释放 DMA 页。
3. `phys_to_virt`：映射到高半内核线性地址（RV64 `KERNEL_VIRT_OFFSET` / LA64 `DMW`）。
4. `virt_to_phys`：通过内核地址转换或页表翻译得到物理地址。

## QEMU 退出

板级代码（`os/src/arch/{riscv64,loongarch64}/platform.rs`）提供 `exit_success()` / `exit_failure()`，同时接入标准 Linux `reboot(2)`（`SYSCALL_REBOOT = 142`），使自动测试完成或用户态执行 `poweroff -f` 时均能干净退出 QEMU。

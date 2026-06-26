# 设备驱动

## 总览

设备驱动代码位于 `os/src/drivers/`，当前主要实现 virtio-blk 块设备：

```text
drivers/
├── mod.rs
└── block/
    ├── mod.rs
    └── virtio_blk.rs
```

串口输出通过 SBI console 完成，timer 通过 SBI timer 完成。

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

## VirtioHal

`VirtioHal` 为 virtio-drivers 提供：

1. `dma_alloc`：从 frame allocator 分配连续页并保存 tracker。
2. `dma_dealloc`：释放 DMA 页。
3. `phys_to_virt`：当前内核采用恒等映射，直接返回物理地址。
4. `virt_to_phys`：通过内核页表翻译虚拟地址。

## QEMU 退出

板级代码提供 `QEMUExit` 接口。自动评测完成后，如果没有更多任务，内核会调用 QEMU exit 设备退出模拟器，便于脚本判断运行结束。

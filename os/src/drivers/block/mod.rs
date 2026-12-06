//! virtio_blk device driver

#[cfg(not(target_arch = "loongarch64"))]
mod virtio_blk;

#[cfg(not(target_arch = "loongarch64"))]
pub use virtio_blk::{dma_frames_for_range, VirtIOBlock, VirtioHal};

use alloc::sync::Arc;
use easy_fs::BlockDevice;
use lazy_static::*;
/// MMIO base address for qemu virtio-blk device on bus 0 (judge ext4 disk).
#[cfg(not(target_arch = "loongarch64"))]
pub const VIRTIO0_MMIO: usize = 0x1000_1000;
/// MMIO base address for qemu virtio-blk device on bus 1 (optional local disk.img).
#[cfg(not(target_arch = "loongarch64"))]
pub const VIRTIO1_MMIO: usize = 0x1000_2000;

#[cfg(not(target_arch = "loongarch64"))]
lazy_static! {
    /// Block device used by easy-fs (disk.img, bus 1)
    pub static ref BLOCK_DEVICE: Option<Arc<dyn BlockDevice>> = VirtIOBlock::try_new(
        crate::arch::paging::phys_to_kernel_addr(VIRTIO1_MMIO)
    )
    .ok()
    .map(|dev| Arc::new(dev) as Arc<dyn BlockDevice>);
    /// Block device used by ext4 judge disk (fs, bus 0)
    pub static ref TEST_BLOCK_DEVICE: Arc<dyn BlockDevice> = Arc::new(VirtIOBlock::new(
        crate::arch::paging::phys_to_kernel_addr(VIRTIO0_MMIO)
    ));
}

#[cfg(target_arch = "loongarch64")]
lazy_static! {
    /// Optional easy-fs block device (unused on LoongArch64 judge path).
    pub static ref BLOCK_DEVICE: Option<Arc<dyn BlockDevice>> = None;
    /// Block device used by ext4 judge disk over PCI virtio-blk.
    pub static ref TEST_BLOCK_DEVICE: Arc<dyn BlockDevice> =
        Arc::new(crate::arch::pci::PciVirtioBlockDevice::new());
}

#[allow(unused)]
/// Test the block device
pub fn block_device_test() {
    let Some(block_device) = BLOCK_DEVICE.clone() else {
        println!("block device test skipped: optional disk.img is not attached");
        return;
    };
    let mut write_buffer = [0u8; 512];
    let mut read_buffer = [0u8; 512];
    for i in 0..512 {
        for byte in write_buffer.iter_mut() {
            *byte = i as u8;
        }
        block_device.write_block(i as usize, &write_buffer);
        block_device.read_block(i as usize, &mut read_buffer);
        assert_eq!(write_buffer, read_buffer);
    }
    println!("block device test passed!");
}

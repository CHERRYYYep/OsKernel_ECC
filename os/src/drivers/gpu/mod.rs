//! Architecture-independent VirtIO-GPU framebuffer driver interface.
//!
//! - On RISC-V 64, probes QEMU `virt` VirtIO MMIO slots (`0x1000_1000..0x1000_9000`)
//!   for a `virtio-gpu-device` and binds its DMA framebuffer via `virtio-drivers`.
//! - On LoongArch64, probes PCI ECAM for a `virtio-gpu-pci` device via
//!   [`crate::arch::pci::PciVirtioGpu`].
//! - When no GPU device is attached (headless tests / CI), [`gpu_device`] returns
//!   `None` with zero overhead.

use alloc::sync::Arc;
use crate::config::PAGE_SIZE;
use crate::mm::FrameTracker;
use lazy_static::*;

/// Unified 2D linear framebuffer device abstraction (`BGRA8888`, 32bpp).
pub trait GpuDevice: Send + Sync {
    /// Active display resolution `(width, height)` in pixels.
    fn resolution(&self) -> (u32, u32);

    /// Total framebuffer byte length (`width * height * 4`).
    fn framebuffer_len(&self) -> usize;

    /// Base physical address of the contiguous DMA framebuffer.
    fn framebuffer_pa(&self) -> usize;

    /// Reference-counted contiguous physical frames backing the framebuffer.
    fn framebuffer_frames(&self) -> &[Arc<FrameTracker>];

    /// Flush the guest framebuffer memory to the host display scanout.
    fn flush(&self) -> Result<(), isize>;

    /// Copy bytes out of the framebuffer starting at `offset`.
    fn read_at(&self, offset: usize, dst: &mut [u8]) -> usize {
        let fb_len = self.framebuffer_len();
        if offset >= fb_len || dst.is_empty() {
            return 0;
        }
        let frames = self.framebuffer_frames();
        let total = dst.len().min(fb_len - offset);
        let mut copied = 0usize;
        while copied < total {
            let cur = offset + copied;
            let page_idx = cur / PAGE_SIZE;
            let page_off = cur % PAGE_SIZE;
            let Some(frame) = frames.get(page_idx) else {
                break;
            };
            let chunk = (PAGE_SIZE - page_off).min(total - copied);
            let src = &frame.ppn.get_bytes_array()[page_off..page_off + chunk];
            dst[copied..copied + chunk].copy_from_slice(src);
            copied += chunk;
        }
        copied
    }

    /// Copy bytes into the framebuffer starting at `offset`.
    fn write_at(&self, offset: usize, src: &[u8]) -> usize {
        let fb_len = self.framebuffer_len();
        if offset >= fb_len || src.is_empty() {
            return 0;
        }
        let frames = self.framebuffer_frames();
        let total = src.len().min(fb_len - offset);
        let mut copied = 0usize;
        while copied < total {
            let cur = offset + copied;
            let page_idx = cur / PAGE_SIZE;
            let page_off = cur % PAGE_SIZE;
            let Some(frame) = frames.get(page_idx) else {
                break;
            };
            let chunk = (PAGE_SIZE - page_off).min(total - copied);
            let dst = &mut frame.ppn.get_bytes_array()[page_off..page_off + chunk];
            dst.copy_from_slice(&src[copied..copied + chunk]);
            copied += chunk;
        }
        copied
    }
}

#[cfg(not(target_arch = "loongarch64"))]
mod rv_mmio {
    use super::GpuDevice;
    use crate::config::PAGE_SIZE;
    use crate::drivers::block::{dma_frames_for_range, VirtioHal};
    use crate::mm::FrameTracker;
    use crate::sync::UPSafeCell;
    use alloc::sync::Arc;
    use alloc::vec::Vec;
    use core::sync::atomic::{fence, Ordering};
    use virtio_drivers::{DeviceType, VirtIOGpu, VirtIOHeader};

    const VIRTIO_MMIO_BASE: usize = 0x1000_1000;
    const VIRTIO_MMIO_STRIDE: usize = 0x1000;
    const VIRTIO_MMIO_SLOTS: usize = 8;

    /// RISC-V 64 VirtIO-MMIO GPU 2D framebuffer driver.
    pub struct VirtIOGpuMmio {
        inner: UPSafeCell<VirtIOGpu<'static, VirtioHal>>,
        width: u32,
        height: u32,
        fb_len: usize,
        fb_pa: usize,
        fb_frames: Vec<Arc<FrameTracker>>,
    }

    impl VirtIOGpuMmio {
        /// Scan QEMU `virt` VirtIO MMIO slots for a VirtIO-GPU device.
        pub fn try_probe() -> Option<Self> {
            for slot in 0..VIRTIO_MMIO_SLOTS {
                let pa = VIRTIO_MMIO_BASE + slot * VIRTIO_MMIO_STRIDE;
                let va = crate::arch::paging::phys_to_kernel_addr(pa);
                // SAFETY: `0x1000_1000..0x1000_9000` is mapped in `MMIO` on
                // RISC-V `virt` and each 4 KiB slot hosts a VirtIO MMIO header.
                let header = unsafe { &mut *(va as *mut VirtIOHeader) };
                if !header.verify() || header.device_type() != DeviceType::GPU {
                    continue;
                }
                let Ok(mut gpu) = VirtIOGpu::<VirtioHal>::new(header) else {
                    continue;
                };
                let (fb_va, fb_slice_len) = {
                    let Ok(fb_slice) = gpu.setup_framebuffer() else {
                        continue;
                    };
                    (fb_slice.as_ptr() as usize, fb_slice.len())
                };
                let (width, height) = gpu.resolution();
                if width == 0 || height == 0 {
                    continue;
                }
                let Some(fb_len) = (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|px| px.checked_mul(4))
                else {
                    continue;
                };
                if fb_slice_len < fb_len {
                    continue;
                }
                let fb_pa = crate::arch::paging::kernel_to_phys_addr(fb_va);
                let page_count = fb_len.div_ceil(PAGE_SIZE);
                let Some(fb_frames) = dma_frames_for_range(fb_pa, page_count) else {
                    continue;
                };
                let _ = gpu.flush();
                return Some(Self {
                    // SAFETY: Single-core GPU access is serialized via `UPSafeCell`.
                    inner: unsafe { UPSafeCell::new(gpu) },
                    width,
                    height,
                    fb_len,
                    fb_pa,
                    fb_frames,
                });
            }
            None
        }
    }

    impl GpuDevice for VirtIOGpuMmio {
        fn resolution(&self) -> (u32, u32) {
            (self.width, self.height)
        }

        fn framebuffer_len(&self) -> usize {
            self.fb_len
        }

        fn framebuffer_pa(&self) -> usize {
            self.fb_pa
        }

        fn framebuffer_frames(&self) -> &[Arc<FrameTracker>] {
            &self.fb_frames
        }

        fn flush(&self) -> Result<(), isize> {
            fence(Ordering::Release);
            self.inner.exclusive_access().flush().map_err(|_| -5)
        }
    }
}

#[cfg(target_arch = "loongarch64")]
mod la_pci {
    use super::GpuDevice;
    use crate::arch::pci::PciVirtioGpu;
    use crate::mm::FrameTracker;
    use alloc::sync::Arc;

    /// LoongArch64 PCI VirtIO-GPU wrapper implementing [`GpuDevice`].
    pub struct VirtIOGpuPci(PciVirtioGpu);

    impl VirtIOGpuPci {
        /// Probe PCI ECAM for a `virtio-gpu-pci` device.
        pub fn try_probe() -> Option<Self> {
            PciVirtioGpu::try_new().map(Self)
        }
    }

    impl GpuDevice for VirtIOGpuPci {
        fn resolution(&self) -> (u32, u32) {
            self.0.resolution()
        }

        fn framebuffer_len(&self) -> usize {
            self.0.framebuffer_len()
        }

        fn framebuffer_pa(&self) -> usize {
            self.0.framebuffer_pa()
        }

        fn framebuffer_frames(&self) -> &[Arc<FrameTracker>] {
            self.0.framebuffer_frames()
        }

        fn flush(&self) -> Result<(), isize> {
            self.0.flush()
        }
    }
}

lazy_static! {
    /// Global detected VirtIO-GPU framebuffer device, if attached to QEMU.
    pub static ref GPU_DEVICE: Option<Arc<dyn GpuDevice>> = probe_gpu_device();
}

fn probe_gpu_device() -> Option<Arc<dyn GpuDevice>> {
    #[cfg(not(target_arch = "loongarch64"))]
    {
        rv_mmio::VirtIOGpuMmio::try_probe().map(|dev| Arc::new(dev) as Arc<dyn GpuDevice>)
    }
    #[cfg(target_arch = "loongarch64")]
    {
        la_pci::VirtIOGpuPci::try_probe().map(|dev| Arc::new(dev) as Arc<dyn GpuDevice>)
    }
}

/// Probe and initialize the optional VirtIO-GPU device during boot.
pub fn init() {
    if let Some(gpu) = GPU_DEVICE.as_ref() {
        let (w, h) = gpu.resolution();
        println!(
            "[kernel] virtio-gpu: {}x{} BGRA8888 ({} KiB, /dev/fb0 ready)",
            w,
            h,
            gpu.framebuffer_len() / 1024
        );
    }
}

/// Return a handle to the active VirtIO-GPU device, if present.
pub fn gpu_device() -> Option<Arc<dyn GpuDevice>> {
    GPU_DEVICE.clone()
}

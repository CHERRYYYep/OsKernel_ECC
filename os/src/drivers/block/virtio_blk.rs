use super::BlockDevice;
use crate::mm::{
    frame_alloc_contiguous, kernel_token, FrameTracker, PageTable, PhysAddr, PhysPageNum,
    VirtAddr,
};
use crate::sync::UPSafeCell;
use alloc::sync::Arc;
use alloc::vec::Vec;
use lazy_static::*;
use virtio_drivers::{Error as VirtIOError, Hal, VirtIOBlk, VirtIOHeader};

/// VirtIOBlock device driver strcuture for virtio_blk device
pub struct VirtIOBlock(UPSafeCell<VirtIOBlk<'static, VirtioHal>>);

lazy_static! {
    /// The global DMA frame pool backing VirtIO queues and device framebuffers.
    static ref QUEUE_FRAMES: UPSafeCell<Vec<Arc<FrameTracker>>> =
        unsafe { UPSafeCell::new(Vec::new()) };
    static ref READ_BOUNCE_BUFFER: UPSafeCell<AlignedBlock> =
        unsafe { UPSafeCell::new(AlignedBlock([0; BLOCK_SIZE])) };
    static ref WRITE_BOUNCE_BUFFER: UPSafeCell<AlignedBlock> =
        unsafe { UPSafeCell::new(AlignedBlock([0; BLOCK_SIZE])) };
}

const BLOCK_SIZE: usize = 512;

#[repr(align(4096))]
struct AlignedBlock([u8; BLOCK_SIZE]);

impl BlockDevice for VirtIOBlock {
    /// Read a block from the virtio_blk device
    fn read_block(&self, block_id: usize, buf: &mut [u8]) {
        let mut bounce = READ_BOUNCE_BUFFER.exclusive_access();
        bounce.0.fill(0);
        let mut ok = false;
        for _ in 0..3 {
            if self
                .0
                .exclusive_access()
                .read_block(block_id, &mut bounce.0)
                .is_ok()
            {
                ok = true;
                break;
            }
        }
        let n = buf.len().min(BLOCK_SIZE);
        if ok {
            buf[..n].copy_from_slice(&bounce.0[..n]);
        } else {
            buf[..n].fill(0);
        }
    }
    ///
    fn write_block(&self, block_id: usize, buf: &[u8]) {
        let mut bounce = WRITE_BOUNCE_BUFFER.exclusive_access();
        bounce.0.fill(0);
        let n = buf.len().min(BLOCK_SIZE);
        bounce.0[..n].copy_from_slice(&buf[..n]);
        for _ in 0..3 {
            if self
                .0
                .exclusive_access()
                .write_block(block_id, &bounce.0)
                .is_ok()
            {
                break;
            }
        }
    }
}

impl VirtIOBlock {
    /// Create a new VirtIOBlock driver with base address for virtio_blk device
    pub fn new(base_addr: usize) -> Self {
        Self::try_new(base_addr).unwrap()
    }

    /// Try to create a new VirtIOBlock driver.
    pub fn try_new(base_addr: usize) -> Result<Self, VirtIOError> {
        unsafe {
            Ok(Self(UPSafeCell::new(VirtIOBlk::<VirtioHal>::new(
                &mut *(base_addr as *mut VirtIOHeader),
            )?)))
        }
    }
}

/// Shared VirtIO HAL implementation for RISC-V MMIO drivers.
pub struct VirtioHal;

/// Look up the reference-counted physical frames backing a contiguous DMA range.
pub fn dma_frames_for_range(base_pa: usize, page_count: usize) -> Option<Vec<Arc<FrameTracker>>> {
    if page_count == 0 || (base_pa & (crate::config::PAGE_SIZE - 1)) != 0 {
        return None;
    }
    let start_ppn = PhysAddr::from(base_pa).floor().0;
    let pool = QUEUE_FRAMES.exclusive_access();
    let mut out = Vec::with_capacity(page_count);
    for idx in 0..page_count {
        let target = PhysPageNum(start_ppn.checked_add(idx)?);
        let frame = pool.iter().find(|frame| frame.ppn == target)?;
        out.push(Arc::clone(frame));
    }
    Some(out)
}

impl Hal for VirtioHal {
    /// Allocate physically contiguous DMA pages for VirtIO queues or buffers.
    fn dma_alloc(pages: usize) -> usize {
        let frames = frame_alloc_contiguous(pages).expect("VirtioHal::dma_alloc out of memory");
        let ppn_base = frames[0].ppn;
        let mut pool = QUEUE_FRAMES.exclusive_access();
        for frame in frames {
            pool.push(Arc::new(frame));
        }
        let pa: PhysAddr = ppn_base.into();
        pa.0
    }
    /// Release DMA pages previously allocated by [`VirtioHal::dma_alloc`].
    fn dma_dealloc(pa: usize, pages: usize) -> i32 {
        let start_ppn = PhysAddr::from(pa).floor().0;
        let Some(end_ppn) = start_ppn.checked_add(pages) else {
            return -1;
        };
        let mut pool = QUEUE_FRAMES.exclusive_access();
        pool.retain(|frame| frame.ppn.0 < start_ppn || frame.ppn.0 >= end_ppn);
        0
    }
    /// translate physical address to virtual address for virtio_blk device
    fn phys_to_virt(addr: usize) -> usize {
        crate::arch::paging::phys_to_kernel_addr(addr)
    }
    /// translate virtual address to physical address for virtio_blk device
    fn virt_to_phys(vaddr: usize) -> usize {
        PageTable::from_token(kernel_token())
            .translate_va(VirtAddr::from(vaddr))
            .unwrap()
            .0
    }
}

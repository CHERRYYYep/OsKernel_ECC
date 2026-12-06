//! PCI ECAM discovery and persistent VirtIO PCI drivers (`virtio-blk`, `virtio-gpu`)
//! for QEMU LoongArch64 `virt`.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_bytes, write_volatile};
use core::sync::atomic::{fence, AtomicUsize, Ordering};

use crate::mm::{frame_alloc_contiguous, FrameTracker, PhysAddr};
use crate::sync::UPSafeCell;
use easy_fs::BlockDevice;

/// PCI ECAM base reported by the QEMU `virt` device tree.
pub const PCI_ECAM_BASE: usize = 0x2000_0000;

/// PCI memory window base reported by the QEMU `virt` device tree.
pub const PCI_MMIO_BASE: usize = 0x4000_0000;

/// PCI memory window size reported by the QEMU `virt` device tree.
pub const PCI_MMIO_SIZE: usize = 0x4000_0000;

/// PCI I/O window base reported by the QEMU `virt` device tree.
pub const PCI_IO_BASE: usize = 0x1800_4000;

const VIRTIO_VENDOR_ID: u16 = 0x1af4;
const VIRTIO_BLOCK_DEVICE_ID: u16 = 0x1001;
const VIRTIO_GPU_DEVICE_ID: u16 = 0x1050;
const PCI_CLASS_MASS_STORAGE: u8 = 0x01;
const PCI_SUBCLASS_BLOCK: u8 = 0x80;
const PCI_CLASS_DISPLAY: u8 = 0x03;
const PCI_COMMAND_IO: u16 = 1 << 0;
const PCI_COMMAND_MEMORY: u16 = 1 << 1;
const PCI_COMMAND_BUS_MASTER: u16 = 1 << 2;
const PCI_CAP_VENDOR_SPECIFIC: u8 = 0x09;
const PCI_CAP_POINTER_OFFSET: usize = 0x34;
const PCI_CONFIG_SPACE_SIZE: usize = 0x1000;
const PCI_CAPABILITY_MIN_OFFSET: u8 = 0x40;
const PCI_CAPABILITY_WALK_LIMIT: usize = 32;
const VIRTIO_PCI_CAP_COMMON_CFG: u8 = 1;
const VIRTIO_PCI_CAP_NOTIFY_CFG: u8 = 2;

static PCI_MMIO_NEXT: AtomicUsize = AtomicUsize::new(PCI_MMIO_BASE);

const VIRTIO_COMMON_DRIVER_FEATURE_SELECT: usize = 0x08;
const VIRTIO_COMMON_DRIVER_FEATURE: usize = 0x0c;
const VIRTIO_COMMON_DEVICE_STATUS: usize = 0x14;
const VIRTIO_COMMON_QUEUE_SELECT: usize = 0x16;
const VIRTIO_COMMON_QUEUE_SIZE: usize = 0x18;
const VIRTIO_COMMON_QUEUE_ENABLE: usize = 0x1c;
const VIRTIO_COMMON_QUEUE_NOTIFY_OFF: usize = 0x1e;
const VIRTIO_COMMON_QUEUE_DESC: usize = 0x20;
const VIRTIO_COMMON_QUEUE_DRIVER: usize = 0x28;
const VIRTIO_COMMON_QUEUE_DEVICE: usize = 0x30;

const VIRTIO_STATUS_ACKNOWLEDGE: u8 = 1;
const VIRTIO_STATUS_DRIVER: u8 = 2;
const VIRTIO_STATUS_FEATURES_OK: u8 = 8;
const VIRTIO_STATUS_DRIVER_OK: u8 = 4;
const VIRTIO_FEATURE_VERSION_1_LOW: u32 = 0;
const VIRTIO_FEATURE_VERSION_1_HIGH: u32 = 1;

const VIRTIO_BLK_T_IN: u32 = 0;
const VIRTIO_BLK_SECTOR_SIZE: usize = 512;
const VIRTQ_DESC_F_NEXT: u16 = 1;
const VIRTQ_DESC_F_WRITE: u16 = 2;
const VIRTQ_SIZE: u16 = 8;
const VIRTQ_POLL_LIMIT: usize = 100_000_000;

#[repr(C, align(4096))]
struct VirtqDescTable([u8; 16 * VIRTQ_SIZE as usize]);

#[repr(C, align(4096))]
struct VirtqAvail([u8; 64]);

#[repr(C, align(4096))]
struct VirtqUsed([u8; 128]);

#[repr(C, align(16))]
struct VirtioBlockHeader([u8; 16]);

#[repr(C, align(512))]
struct VirtioBlockData([u8; VIRTIO_BLK_SECTOR_SIZE]);

static mut VIRTQ_DESC: VirtqDescTable = VirtqDescTable([0; 16 * VIRTQ_SIZE as usize]);
static mut VIRTQ_AVAIL: VirtqAvail = VirtqAvail([0; 64]);
static mut VIRTQ_USED: VirtqUsed = VirtqUsed([0; 128]);
static mut VIRTIO_BLK_HEADER: VirtioBlockHeader = VirtioBlockHeader([0; 16]);
static mut VIRTIO_BLK_DATA: VirtioBlockData = VirtioBlockData([0; VIRTIO_BLK_SECTOR_SIZE]);
static mut VIRTIO_BLK_STATUS: u8 = 0xff;
static mut VIRTQ_AVAIL_IDX: u16 = 0;

#[derive(Clone, Copy)]
struct PciDevice {
    bus: u8,
    device: u8,
    function: u8,
    vendor_id: u16,
    device_id: u16,
    class_code: u8,
    subclass: u8,
    bars: [u32; 6],
    capability_pointer: u8,
}

#[derive(Clone, Copy)]
struct VirtioPciCapability {
    cfg_type: u8,
    bar: u8,
    bar_offset: u32,
    notify_multiplier: Option<u32>,
}

struct VirtioBlockTransport {
    notify_addr: usize,
}

impl VirtioBlockTransport {
    fn start(device: PciDevice, common_base: usize, queue0_size: u16) -> Option<Self> {
        let notify = find_virtio_capability(device, VIRTIO_PCI_CAP_NOTIFY_CFG)?;
        let notify_base = bar_base(device, notify.bar);
        let notify_multiplier = notify.notify_multiplier.unwrap_or(0) as usize;
        if notify_base == 0 {
            return None;
        }
        write_mmio_u8(common_base + VIRTIO_COMMON_DEVICE_STATUS, 0);
        write_mmio_u8(
            common_base + VIRTIO_COMMON_DEVICE_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE,
        );
        write_mmio_u8(
            common_base + VIRTIO_COMMON_DEVICE_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE | VIRTIO_STATUS_DRIVER,
        );
        write_mmio_u32(common_base + VIRTIO_COMMON_DRIVER_FEATURE_SELECT, 0);
        write_mmio_u32(
            common_base + VIRTIO_COMMON_DRIVER_FEATURE,
            VIRTIO_FEATURE_VERSION_1_LOW,
        );
        write_mmio_u32(common_base + VIRTIO_COMMON_DRIVER_FEATURE_SELECT, 1);
        write_mmio_u32(
            common_base + VIRTIO_COMMON_DRIVER_FEATURE,
            VIRTIO_FEATURE_VERSION_1_HIGH,
        );
        write_mmio_u8(
            common_base + VIRTIO_COMMON_DEVICE_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE | VIRTIO_STATUS_DRIVER | VIRTIO_STATUS_FEATURES_OK,
        );
        let features_ok_status = read_mmio_u8(common_base + VIRTIO_COMMON_DEVICE_STATUS);
        if features_ok_status & VIRTIO_STATUS_FEATURES_OK == 0 || queue0_size < 3 {
            write_mmio_u8(common_base + VIRTIO_COMMON_DEVICE_STATUS, 0);
            return None;
        }
        write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SELECT, 0);
        write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SIZE, VIRTQ_SIZE);
        let queue_notify_off = read_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_NOTIFY_OFF);
        clear_virtq();
        write_mmio_u64(
            common_base + VIRTIO_COMMON_QUEUE_DESC,
            dma_phys_addr(virtq_desc_addr()) as u64,
        );
        write_mmio_u64(
            common_base + VIRTIO_COMMON_QUEUE_DRIVER,
            dma_phys_addr(virtq_avail_addr()) as u64,
        );
        write_mmio_u64(
            common_base + VIRTIO_COMMON_QUEUE_DEVICE,
            dma_phys_addr(virtq_used_addr()) as u64,
        );
        write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_ENABLE, 1);
        write_mmio_u8(
            common_base + VIRTIO_COMMON_DEVICE_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE
                | VIRTIO_STATUS_DRIVER
                | VIRTIO_STATUS_FEATURES_OK
                | VIRTIO_STATUS_DRIVER_OK,
        );
        let notify_phys = notify_base
            + notify.bar_offset as usize
            + queue_notify_off as usize * notify_multiplier;
        let notify_addr = super::paging::phys_to_mmio_addr(notify_phys);
        Some(Self { notify_addr })
    }

    fn read_sector_bytes(&mut self, sector: u64, dst: &mut [u8]) -> Option<()> {
        let status = issue_virtio_block_read(self.notify_addr, sector)?;
        if status != 0 {
            return None;
        }
        let n = dst.len().min(VIRTIO_BLK_SECTOR_SIZE);
        unsafe {
            // SAFETY: `issue_virtio_block_read` completed the virtqueue DMA
            // transfer and executed an Acquire fence before returning.
            // `virtio_blk_data_addr()` points to a 512-byte static DMA buffer
            // disjoint from `dst`.
            core::ptr::copy_nonoverlapping(
                virtio_blk_data_addr() as *const u8,
                dst.as_mut_ptr(),
                n,
            );
        }
        Some(())
    }
}

/// Persistent LoongArch64 PCI `virtio-blk` device implementing `easy_fs::BlockDevice`.
pub struct PciVirtioBlockDevice {
    inner: UPSafeCell<VirtioBlockTransport>,
}

impl PciVirtioBlockDevice {
    /// Discover and initialize the QEMU `virt` PCI `virtio-blk` device once.
    pub fn new() -> Self {
        let device = find_virtio_block_device().expect("missing LoongArch64 PCI virtio-blk device");
        let device = configure_virtio_block_bar(device.device, device);
        let common = find_virtio_capability(device, VIRTIO_PCI_CAP_COMMON_CFG)
            .expect("missing virtio-pci common cfg capability");
        let base = bar_base(device, common.bar);
        assert!(base != 0, "virtio-pci common cfg BAR base is zero");
        let common_phys = base
            .checked_add(common.bar_offset as usize)
            .expect("virtio-pci common cfg address overflow");
        let common_base = super::paging::phys_to_mmio_addr(common_phys);
        write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SELECT, 0);
        let queue0_size = read_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SIZE);
        let block = VirtioBlockTransport::start(device, common_base, queue0_size)
            .expect("failed to start LoongArch64 PCI virtio-blk device");
        Self {
            // SAFETY: Single-core kernel block access is serialized through
            // `UPSafeCell::exclusive_access`.
            inner: unsafe { UPSafeCell::new(block) },
        }
    }
}

impl BlockDevice for PciVirtioBlockDevice {
    fn read_block(&self, block_id: usize, buf: &mut [u8]) {
        let mut dev = self.inner.exclusive_access();
        let n = buf.len().min(VIRTIO_BLK_SECTOR_SIZE);
        if dev.read_sector_bytes(block_id as u64, &mut buf[..n]).is_none() {
            panic!("LoongArch64 PCI virtio-blk read failed at sector {}", block_id);
        }
    }

    fn write_block(&self, _block_id: usize, _buf: &[u8]) {
        // Judge ext4 disk is read-only; writable mutations live in the VFS overlay.
    }
}

fn issue_virtio_block_read(notify_addr: usize, sector: u64) -> Option<u8> {
    clear_virtio_request();
    let header_addr = virtio_blk_header_addr();
    let data_addr = virtio_blk_data_addr();
    let status_addr = virtio_blk_status_addr();
    write_le_u32(header_addr, VIRTIO_BLK_T_IN);
    write_le_u32(header_addr + 4, 0);
    write_le_u64(header_addr + 8, sector);
    write_virtq_desc(
        0,
        dma_phys_addr(header_addr) as u64,
        16,
        VIRTQ_DESC_F_NEXT,
        1,
    );
    write_virtq_desc(
        1,
        dma_phys_addr(data_addr) as u64,
        VIRTIO_BLK_SECTOR_SIZE as u32,
        VIRTQ_DESC_F_NEXT | VIRTQ_DESC_F_WRITE,
        2,
    );
    write_virtq_desc(2, dma_phys_addr(status_addr) as u64, 1, VIRTQ_DESC_F_WRITE, 0);
    let avail_idx = next_virtq_avail_idx();
    let next_used_idx = avail_idx.wrapping_add(1);
    let ring_offset = 4 + (usize::from(avail_idx % VIRTQ_SIZE)) * 2;
    write_le_u16(virtq_avail_addr() + ring_offset, 0);
    fence(Ordering::Release);
    write_le_u16(virtq_avail_addr() + 2, next_used_idx);
    fence(Ordering::Release);
    write_mmio_u16(notify_addr, 0);
    for _ in 0..VIRTQ_POLL_LIMIT {
        fence(Ordering::Acquire);
        if read_le_u16(virtq_used_addr() + 2) == next_used_idx {
            return Some(read_mmio_u8(status_addr));
        }
    }
    None
}

fn find_virtio_block_device() -> Option<PciDevice> {
    for device in 0..32 {
        let Some(info) = read_device(0, device, 0) else {
            continue;
        };
        let is_virtio_blk = info.vendor_id == VIRTIO_VENDOR_ID
            && (info.device_id == VIRTIO_BLOCK_DEVICE_ID
                || (info.class_code == PCI_CLASS_MASS_STORAGE
                    && info.subclass == PCI_SUBCLASS_BLOCK));
        if is_virtio_blk {
            return Some(info);
        }
    }
    None
}

fn configure_virtio_block_bar(device: u8, info: PciDevice) -> PciDevice {
    configure_virtio_bar(device, info, 4)
}

fn alloc_pci_mmio_bar(size: usize) -> Option<usize> {
    if size == 0 || size > PCI_MMIO_SIZE {
        return None;
    }
    let align = size.max(0x4000).next_power_of_two();
    let mut cur = PCI_MMIO_NEXT.load(Ordering::Relaxed);
    loop {
        let aligned = cur.checked_add(align - 1)? & !(align - 1);
        let next = aligned.checked_add(size)?;
        if next > PCI_MMIO_BASE + PCI_MMIO_SIZE {
            return None;
        }
        if PCI_MMIO_NEXT
            .compare_exchange(cur, next, Ordering::SeqCst, Ordering::Relaxed)
            .is_ok()
        {
            return Some(aligned);
        }
        cur = PCI_MMIO_NEXT.load(Ordering::Relaxed);
    }
}

fn configure_virtio_bar(device: u8, info: PciDevice, bar: u8) -> PciDevice {
    let existing = bar_base(info, bar);
    if existing >= PCI_MMIO_BASE && existing < PCI_MMIO_BASE + PCI_MMIO_SIZE {
        enable_device_memory(info);
        return read_device(info.bus, device, info.function).unwrap_or(info);
    }
    let bar_size = probe_bar_size(info, bar);
    let Some(base) = alloc_pci_mmio_bar(bar_size) else {
        return info;
    };
    write_bar(info, bar, base as u32);
    enable_device_memory(info);
    read_device(info.bus, device, info.function).unwrap_or(info)
}

fn read_device(bus: u8, device: u8, function: u8) -> Option<PciDevice> {
    let id = read_config_u32(bus, device, function, 0x00);
    let vendor_id = (id & 0xffff) as u16;
    if vendor_id == 0xffff {
        return None;
    }
    let device_id = (id >> 16) as u16;
    let class = read_config_u32(bus, device, function, 0x08);
    Some(PciDevice {
        bus,
        device,
        function,
        vendor_id,
        device_id,
        class_code: (class >> 24) as u8,
        subclass: (class >> 16) as u8,
        bars: [
            read_config_u32(bus, device, function, 0x10),
            read_config_u32(bus, device, function, 0x14),
            read_config_u32(bus, device, function, 0x18),
            read_config_u32(bus, device, function, 0x1c),
            read_config_u32(bus, device, function, 0x20),
            read_config_u32(bus, device, function, 0x24),
        ],
        capability_pointer: read_config_u8(bus, device, function, PCI_CAP_POINTER_OFFSET) & !0x3,
    })
}

fn find_virtio_capability(device: PciDevice, cfg_type: u8) -> Option<VirtioPciCapability> {
    let mut offset = device.capability_pointer;
    let mut steps = 0usize;
    while valid_capability_offset(offset) && steps < PCI_CAPABILITY_WALK_LIMIT {
        let cap_id = read_config_u8(device.bus, device.device, device.function, offset as usize);
        let next = read_config_u8(
            device.bus,
            device.device,
            device.function,
            offset as usize + 1,
        ) & !0x3;
        if cap_id == PCI_CAP_VENDOR_SPECIFIC {
            if let Some(cap) = read_virtio_capability(device, offset) {
                if cap.cfg_type == cfg_type {
                    return Some(cap);
                }
            }
        }
        if next == 0 || next == offset {
            break;
        }
        offset = next;
        steps += 1;
    }
    None
}

fn read_virtio_capability(device: PciDevice, offset: u8) -> Option<VirtioPciCapability> {
    let cfg_type = read_config_u8(device.bus, device.device, device.function, offset as usize + 3);
    let bar = read_config_u8(device.bus, device.device, device.function, offset as usize + 4);
    let bar_offset =
        read_config_u32(device.bus, device.device, device.function, offset as usize + 8);
    let notify_multiplier = if cfg_type == VIRTIO_PCI_CAP_NOTIFY_CFG {
        Some(read_config_u32(
            device.bus,
            device.device,
            device.function,
            offset as usize + 16,
        ))
    } else {
        None
    };
    Some(VirtioPciCapability {
        cfg_type,
        bar,
        bar_offset,
        notify_multiplier,
    })
}

fn valid_capability_offset(offset: u8) -> bool {
    offset >= PCI_CAPABILITY_MIN_OFFSET && (offset as usize + 16) <= PCI_CONFIG_SPACE_SIZE
}

fn bar_base(device: PciDevice, bar: u8) -> usize {
    let Some(raw) = device.bars.get(bar as usize).copied() else {
        return 0;
    };
    if raw & 0x1 != 0 {
        PCI_IO_BASE + ((raw as usize) & !0x3)
    } else if raw & 0x6 == 0x4 {
        let high = device
            .bars
            .get(bar as usize + 1)
            .copied()
            .unwrap_or_default() as usize;
        (high << 32) | ((raw as usize) & !0xf)
    } else {
        (raw as usize) & !0xf
    }
}

fn probe_bar_size(device: PciDevice, bar: u8) -> usize {
    let Some(offset) = bar_config_offset(bar) else {
        return 0;
    };
    let old = read_config_u32(device.bus, device.device, device.function, offset);
    let is_64_bit_memory = old & 0x1 == 0 && old & 0x6 == 0x4;
    let next_offset = bar_config_offset(bar + 1);
    let old_next =
        next_offset.map(|next| read_config_u32(device.bus, device.device, device.function, next));
    write_config_u32(device.bus, device.device, device.function, offset, u32::MAX);
    if is_64_bit_memory {
        if let Some(next) = next_offset {
            write_config_u32(device.bus, device.device, device.function, next, u32::MAX);
        }
    }
    let mask = read_config_u32(device.bus, device.device, device.function, offset);
    let high_mask = if is_64_bit_memory {
        next_offset.map(|next| read_config_u32(device.bus, device.device, device.function, next))
    } else {
        None
    };
    write_config_u32(device.bus, device.device, device.function, offset, old);
    if let (Some(next), Some(old_next)) = (next_offset, old_next) {
        write_config_u32(device.bus, device.device, device.function, next, old_next);
    }
    if mask == 0 || mask == u32::MAX {
        return 0;
    }
    if old & 0x1 != 0 {
        (!(mask & !0x3)).wrapping_add(1) as usize
    } else if is_64_bit_memory {
        let full_mask = ((high_mask.unwrap_or_default() as u64) << 32) | ((mask & !0xf) as u64);
        (!full_mask).wrapping_add(1) as usize
    } else {
        (!(mask & !0xf)).wrapping_add(1) as usize
    }
}

fn write_bar(device: PciDevice, bar: u8, value: u32) {
    if let Some(offset) = bar_config_offset(bar) {
        write_config_u32(device.bus, device.device, device.function, offset, value);
        if device.bars[bar as usize] & 0x1 == 0 && device.bars[bar as usize] & 0x6 == 0x4 {
            if let Some(next) = bar_config_offset(bar + 1) {
                write_config_u32(device.bus, device.device, device.function, next, 0);
            }
        }
    }
}

fn bar_config_offset(bar: u8) -> Option<usize> {
    if bar < 6 {
        Some(0x10 + (bar as usize) * 4)
    } else {
        None
    }
}

fn enable_device_memory(device: PciDevice) {
    let command =
        read_command(device) | PCI_COMMAND_IO | PCI_COMMAND_MEMORY | PCI_COMMAND_BUS_MASTER;
    write_config_u16(device.bus, device.device, device.function, 0x04, command);
}

fn read_command(device: PciDevice) -> u16 {
    read_config_u32(device.bus, device.device, device.function, 0x04) as u16
}

fn clear_virtq() {
    unsafe {
        // SAFETY: Static DMA buffers are accessed exclusively while holding
        // `PciVirtioBlockDevice::inner` on a single-core kernel.
        write_bytes(
            core::ptr::addr_of_mut!(VIRTQ_DESC.0) as *mut u8,
            0,
            16 * VIRTQ_SIZE as usize,
        );
        write_bytes(core::ptr::addr_of_mut!(VIRTQ_AVAIL.0) as *mut u8, 0, 64);
        write_bytes(core::ptr::addr_of_mut!(VIRTQ_USED.0) as *mut u8, 0, 128);
        write_bytes(
            core::ptr::addr_of_mut!(VIRTIO_BLK_HEADER.0) as *mut u8,
            0,
            16,
        );
        write_bytes(
            core::ptr::addr_of_mut!(VIRTIO_BLK_DATA.0) as *mut u8,
            0,
            VIRTIO_BLK_SECTOR_SIZE,
        );
        write_volatile(core::ptr::addr_of_mut!(VIRTIO_BLK_STATUS), 0xff);
        VIRTQ_AVAIL_IDX = 0;
    }
}

fn clear_virtio_request() {
    unsafe {
        // SAFETY: Request buffers are accessed exclusively under `UPSafeCell`.
        write_bytes(
            core::ptr::addr_of_mut!(VIRTQ_DESC.0) as *mut u8,
            0,
            16 * VIRTQ_SIZE as usize,
        );
        write_bytes(
            core::ptr::addr_of_mut!(VIRTIO_BLK_HEADER.0) as *mut u8,
            0,
            16,
        );
        write_bytes(
            core::ptr::addr_of_mut!(VIRTIO_BLK_DATA.0) as *mut u8,
            0,
            VIRTIO_BLK_SECTOR_SIZE,
        );
        write_volatile(core::ptr::addr_of_mut!(VIRTIO_BLK_STATUS), 0xff);
    }
}

fn next_virtq_avail_idx() -> u16 {
    unsafe {
        // SAFETY: Serialized by `PciVirtioBlockDevice::inner`.
        let idx = VIRTQ_AVAIL_IDX;
        VIRTQ_AVAIL_IDX = VIRTQ_AVAIL_IDX.wrapping_add(1);
        idx
    }
}

fn write_virtq_desc(index: usize, addr: u64, len: u32, flags: u16, next: u16) {
    let desc = virtq_desc_addr() + index * 16;
    write_le_u64(desc, addr);
    write_le_u32(desc + 8, len);
    write_le_u16(desc + 12, flags);
    write_le_u16(desc + 14, next);
}

fn virtq_desc_addr() -> usize {
    unsafe {
        // SAFETY: Exposes the stable physical address of the static virtqueue buffer.
        core::ptr::addr_of!(VIRTQ_DESC.0) as *const u8 as usize
    }
}

fn virtq_avail_addr() -> usize {
    unsafe {
        // SAFETY: Exposes the stable physical address of the static virtqueue buffer.
        core::ptr::addr_of!(VIRTQ_AVAIL.0) as *const u8 as usize
    }
}

fn virtq_used_addr() -> usize {
    unsafe {
        // SAFETY: Exposes the stable physical address of the static virtqueue buffer.
        core::ptr::addr_of!(VIRTQ_USED.0) as *const u8 as usize
    }
}

fn virtio_blk_header_addr() -> usize {
    unsafe {
        // SAFETY: Exposes the stable physical address of the static request header.
        core::ptr::addr_of!(VIRTIO_BLK_HEADER.0) as *const u8 as usize
    }
}

fn virtio_blk_data_addr() -> usize {
    unsafe {
        // SAFETY: Exposes the stable physical address of the static DMA data buffer.
        core::ptr::addr_of!(VIRTIO_BLK_DATA.0) as *const u8 as usize
    }
}

fn virtio_blk_status_addr() -> usize {
    core::ptr::addr_of!(VIRTIO_BLK_STATUS) as *const u8 as usize
}

fn dma_phys_addr(kernel_va: usize) -> usize {
    super::paging::kernel_to_phys_addr(kernel_va)
}

fn read_config_u8(bus: u8, device: u8, function: u8, offset: usize) -> u8 {
    let aligned = read_config_u32(bus, device, function, offset & !0x3);
    ((aligned >> ((offset & 0x3) * 8)) & 0xff) as u8
}

fn read_config_u32(bus: u8, device: u8, function: u8, offset: usize) -> u32 {
    let phys = PCI_ECAM_BASE
        + ((bus as usize) << 20)
        + ((device as usize) << 15)
        + ((function as usize) << 12)
        + offset;
    let addr = super::paging::phys_to_mmio_addr(phys);
    unsafe {
        // SAFETY: `addr` is the uncached `DMW0` alias of the QEMU `virt` PCI
        // ECAM window and requires volatile MMIO access.
        read_volatile(addr as *const u32)
    }
}

fn write_config_u16(bus: u8, device: u8, function: u8, offset: usize, value: u16) {
    let old = read_config_u32(bus, device, function, offset & !0x3);
    let shift = (offset & 0x2) * 8;
    let mask = 0xffffu32 << shift;
    let new = (old & !mask) | ((value as u32) << shift);
    write_config_u32(bus, device, function, offset & !0x3, new);
}

fn write_config_u32(bus: u8, device: u8, function: u8, offset: usize, value: u32) {
    let phys = PCI_ECAM_BASE
        + ((bus as usize) << 20)
        + ((device as usize) << 15)
        + ((function as usize) << 12)
        + offset;
    let addr = super::paging::phys_to_mmio_addr(phys);
    unsafe {
        // SAFETY: `addr` is the uncached `DMW0` alias of the QEMU `virt` PCI
        // ECAM window and requires volatile MMIO access.
        write_volatile(addr as *mut u32, value);
    }
}

fn read_mmio_u8(addr: usize) -> u8 {
    unsafe {
        // SAFETY: `addr` points to a valid virtio-pci MMIO/DMA register.
        read_volatile(addr as *const u8)
    }
}

fn read_mmio_u16(addr: usize) -> u16 {
    unsafe {
        // SAFETY: `addr` points to a valid virtio-pci MMIO/DMA register.
        read_volatile(addr as *const u16)
    }
}

fn write_mmio_u8(addr: usize, value: u8) {
    unsafe {
        // SAFETY: `addr` points to a valid virtio-pci MMIO/DMA register.
        write_volatile(addr as *mut u8, value);
    }
}

fn write_mmio_u16(addr: usize, value: u16) {
    unsafe {
        // SAFETY: `addr` points to a valid virtio-pci MMIO/DMA register.
        write_volatile(addr as *mut u16, value);
    }
}

fn write_mmio_u32(addr: usize, value: u32) {
    unsafe {
        // SAFETY: `addr` points to a valid virtio-pci MMIO/DMA register.
        write_volatile(addr as *mut u32, value);
    }
}

fn write_mmio_u64(addr: usize, value: u64) {
    unsafe {
        // SAFETY: `addr` points to a valid virtio-pci MMIO/DMA register.
        write_volatile(addr as *mut u64, value);
    }
}

fn read_le_u16(addr: usize) -> u16 {
    read_mmio_u16(addr).to_le()
}

fn write_le_u16(addr: usize, value: u16) {
    write_mmio_u16(addr, value.to_le());
}

fn write_le_u32(addr: usize, value: u32) {
    write_mmio_u32(addr, value.to_le());
}

fn write_le_u64(addr: usize, value: u64) {
    write_mmio_u64(addr, value.to_le());
}

// ============================================================================
// LoongArch64 PCI VirtIO-GPU 2D Driver (`virtio-gpu-pci`)
// ============================================================================

const GPU_VIRTQ_SIZE: u16 = 8;
const GPU_CMD_BUF_SIZE: usize = 4096;

const GPU_CMD_GET_DISPLAY_INFO: u32 = 0x0100;
const GPU_CMD_RESOURCE_CREATE_2D: u32 = 0x0101;
const GPU_CMD_SET_SCANOUT: u32 = 0x0103;
const GPU_CMD_RESOURCE_FLUSH: u32 = 0x0104;
const GPU_CMD_TRANSFER_TO_HOST_2D: u32 = 0x0105;
const GPU_CMD_RESOURCE_ATTACH_BACKING: u32 = 0x0106;

const GPU_RESP_OK_NODATA: u32 = 0x1100;
const GPU_RESP_OK_DISPLAY_INFO: u32 = 0x1101;

const GPU_FORMAT_B8G8R8A8_UNORM: u32 = 1;
const GPU_SCANOUT_ID: u32 = 0;
const GPU_RESOURCE_ID_FB: u32 = 1;

#[repr(C, align(4096))]
struct GpuVirtqDescTable([u8; 16 * GPU_VIRTQ_SIZE as usize]);

#[repr(C, align(4096))]
struct GpuVirtqAvail([u8; 64]);

#[repr(C, align(4096))]
struct GpuVirtqUsed([u8; 128]);

#[repr(C, align(4096))]
struct GpuCmdBuffer([u8; GPU_CMD_BUF_SIZE]);

static mut GPU_VIRTQ_DESC: GpuVirtqDescTable = GpuVirtqDescTable([0; 16 * GPU_VIRTQ_SIZE as usize]);
static mut GPU_VIRTQ_AVAIL: GpuVirtqAvail = GpuVirtqAvail([0; 64]);
static mut GPU_VIRTQ_USED: GpuVirtqUsed = GpuVirtqUsed([0; 128]);
static mut GPU_CMD_REQ: GpuCmdBuffer = GpuCmdBuffer([0; GPU_CMD_BUF_SIZE]);
static mut GPU_CMD_RESP: GpuCmdBuffer = GpuCmdBuffer([0; GPU_CMD_BUF_SIZE]);
static mut GPU_VIRTQ_AVAIL_IDX: u16 = 0;

#[repr(C)]
#[derive(Clone, Copy)]
struct GpuCtrlHeader {
    hdr_type: u32,
    flags: u32,
    fence_id: u64,
    ctx_id: u32,
    padding: u32,
}

impl GpuCtrlHeader {
    const fn new(hdr_type: u32) -> Self {
        Self {
            hdr_type,
            flags: 0,
            fence_id: 0,
            ctx_id: 0,
            padding: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct GpuRect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GpuDisplayOne {
    rect: GpuRect,
    enabled: u32,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GpuRespDisplayInfo {
    header: GpuCtrlHeader,
    pmodes: [GpuDisplayOne; 16],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GpuResourceCreate2d {
    header: GpuCtrlHeader,
    resource_id: u32,
    format: u32,
    width: u32,
    height: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GpuResourceAttachBacking {
    header: GpuCtrlHeader,
    resource_id: u32,
    nr_entries: u32,
    addr: u64,
    length: u32,
    padding: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GpuSetScanout {
    header: GpuCtrlHeader,
    rect: GpuRect,
    scanout_id: u32,
    resource_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GpuTransferToHost2d {
    header: GpuCtrlHeader,
    rect: GpuRect,
    offset: u64,
    resource_id: u32,
    padding: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GpuResourceFlush {
    header: GpuCtrlHeader,
    rect: GpuRect,
    resource_id: u32,
    padding: u32,
}

struct VirtioGpuTransport {
    notify_addr: usize,
    rect: GpuRect,
}

impl VirtioGpuTransport {
    fn start(device: PciDevice, common_base: usize, queue0_size: u16) -> Option<Self> {
        let notify = find_virtio_capability(device, VIRTIO_PCI_CAP_NOTIFY_CFG)?;
        let notify_base = bar_base(device, notify.bar);
        let notify_multiplier = notify.notify_multiplier.unwrap_or(0) as usize;
        if notify_base == 0 || queue0_size < 2 {
            return None;
        }
        write_mmio_u8(common_base + VIRTIO_COMMON_DEVICE_STATUS, 0);
        write_mmio_u8(
            common_base + VIRTIO_COMMON_DEVICE_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE,
        );
        write_mmio_u8(
            common_base + VIRTIO_COMMON_DEVICE_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE | VIRTIO_STATUS_DRIVER,
        );
        write_mmio_u32(common_base + VIRTIO_COMMON_DRIVER_FEATURE_SELECT, 0);
        write_mmio_u32(
            common_base + VIRTIO_COMMON_DRIVER_FEATURE,
            VIRTIO_FEATURE_VERSION_1_LOW,
        );
        write_mmio_u32(common_base + VIRTIO_COMMON_DRIVER_FEATURE_SELECT, 1);
        write_mmio_u32(
            common_base + VIRTIO_COMMON_DRIVER_FEATURE,
            VIRTIO_FEATURE_VERSION_1_HIGH,
        );
        write_mmio_u8(
            common_base + VIRTIO_COMMON_DEVICE_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE | VIRTIO_STATUS_DRIVER | VIRTIO_STATUS_FEATURES_OK,
        );
        if read_mmio_u8(common_base + VIRTIO_COMMON_DEVICE_STATUS) & VIRTIO_STATUS_FEATURES_OK == 0
        {
            write_mmio_u8(common_base + VIRTIO_COMMON_DEVICE_STATUS, 0);
            return None;
        }

        // Configure queue 0 (`controlq`).
        write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SELECT, 0);
        write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SIZE, GPU_VIRTQ_SIZE);
        let queue_notify_off = read_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_NOTIFY_OFF);
        clear_gpu_virtq();
        write_mmio_u64(
            common_base + VIRTIO_COMMON_QUEUE_DESC,
            dma_phys_addr(gpu_virtq_desc_addr()) as u64,
        );
        write_mmio_u64(
            common_base + VIRTIO_COMMON_QUEUE_DRIVER,
            dma_phys_addr(gpu_virtq_avail_addr()) as u64,
        );
        write_mmio_u64(
            common_base + VIRTIO_COMMON_QUEUE_DEVICE,
            dma_phys_addr(gpu_virtq_used_addr()) as u64,
        );
        write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_ENABLE, 1);

        write_mmio_u8(
            common_base + VIRTIO_COMMON_DEVICE_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE
                | VIRTIO_STATUS_DRIVER
                | VIRTIO_STATUS_FEATURES_OK
                | VIRTIO_STATUS_DRIVER_OK,
        );

        let notify_phys = notify_base
            .checked_add(notify.bar_offset as usize)?
            .checked_add((queue_notify_off as usize).checked_mul(notify_multiplier)?)?;
        let notify_addr = super::paging::phys_to_mmio_addr(notify_phys);
        Some(Self {
            notify_addr,
            rect: GpuRect::default(),
        })
    }

    fn send_cmd<Req: Copy, Resp: Copy>(&mut self, req: &Req) -> Option<Resp> {
        let req_len = core::mem::size_of::<Req>();
        let resp_len = core::mem::size_of::<Resp>();
        if req_len > GPU_CMD_BUF_SIZE || resp_len > GPU_CMD_BUF_SIZE {
            return None;
        }
        let req_va = gpu_cmd_req_addr();
        let resp_va = gpu_cmd_resp_addr();
        unsafe {
            // SAFETY: Single-core GPU commands are serialized by
            // `PciVirtioGpu::inner`; `req_va` and `resp_va` are 4 KiB static
            // DMA buffers disjoint from `req`.
            write_bytes(req_va as *mut u8, 0, req_len);
            write_bytes(resp_va as *mut u8, 0, GPU_CMD_BUF_SIZE);
            core::ptr::write(req_va as *mut Req, *req);
        }
        write_gpu_virtq_desc(
            0,
            dma_phys_addr(req_va) as u64,
            req_len as u32,
            VIRTQ_DESC_F_NEXT,
            1,
        );
        write_gpu_virtq_desc(
            1,
            dma_phys_addr(resp_va) as u64,
            GPU_CMD_BUF_SIZE as u32,
            VIRTQ_DESC_F_WRITE,
            0,
        );
        let avail_idx = next_gpu_virtq_avail_idx();
        let next_used_idx = avail_idx.wrapping_add(1);
        let ring_offset = 4 + (usize::from(avail_idx % GPU_VIRTQ_SIZE)) * 2;
        write_le_u16(gpu_virtq_avail_addr() + ring_offset, 0);
        fence(Ordering::Release);
        write_le_u16(gpu_virtq_avail_addr() + 2, next_used_idx);
        fence(Ordering::Release);
        write_mmio_u16(self.notify_addr, 0);
        for _ in 0..VIRTQ_POLL_LIMIT {
            fence(Ordering::Acquire);
            if read_le_u16(gpu_virtq_used_addr() + 2) == next_used_idx {
                // SAFETY: Device has written the response into `resp_va` and
                // we executed an Acquire fence after observing `used.idx`.
                return Some(unsafe { core::ptr::read(resp_va as *const Resp) });
            }
        }
        None
    }

    fn setup_scanout(&mut self) -> Option<(u32, u32, usize, Vec<Arc<FrameTracker>>)> {
        let info: GpuRespDisplayInfo =
            self.send_cmd(&GpuCtrlHeader::new(GPU_CMD_GET_DISPLAY_INFO))?;
        if info.header.hdr_type != GPU_RESP_OK_DISPLAY_INFO {
            return None;
        }
        let mut rect = info.pmodes[0].rect;
        if rect.width == 0 || rect.height == 0 {
            rect = GpuRect {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            };
        }
        if rect.width > 4096 || rect.height > 4096 {
            return None;
        }
        let fb_len = (rect.width as usize)
            .checked_mul(rect.height as usize)?
            .checked_mul(4)?;
        let fb_len_u32 = u32::try_from(fb_len).ok()?;
        let page_count = fb_len.div_ceil(crate::config::PAGE_SIZE);
        let raw_frames = frame_alloc_contiguous(page_count)?;
        let fb_pa: PhysAddr = raw_frames[0].ppn.into();
        let frames: Vec<Arc<FrameTracker>> = raw_frames.into_iter().map(Arc::new).collect();

        let resp: GpuCtrlHeader = self.send_cmd(&GpuResourceCreate2d {
            header: GpuCtrlHeader::new(GPU_CMD_RESOURCE_CREATE_2D),
            resource_id: GPU_RESOURCE_ID_FB,
            format: GPU_FORMAT_B8G8R8A8_UNORM,
            width: rect.width,
            height: rect.height,
        })?;
        if resp.hdr_type != GPU_RESP_OK_NODATA {
            return None;
        }

        let resp: GpuCtrlHeader = self.send_cmd(&GpuResourceAttachBacking {
            header: GpuCtrlHeader::new(GPU_CMD_RESOURCE_ATTACH_BACKING),
            resource_id: GPU_RESOURCE_ID_FB,
            nr_entries: 1,
            addr: fb_pa.0 as u64,
            length: fb_len_u32,
            padding: 0,
        })?;
        if resp.hdr_type != GPU_RESP_OK_NODATA {
            return None;
        }

        let resp: GpuCtrlHeader = self.send_cmd(&GpuSetScanout {
            header: GpuCtrlHeader::new(GPU_CMD_SET_SCANOUT),
            rect,
            scanout_id: GPU_SCANOUT_ID,
            resource_id: GPU_RESOURCE_ID_FB,
        })?;
        if resp.hdr_type != GPU_RESP_OK_NODATA {
            return None;
        }

        self.rect = rect;
        Some((rect.width, rect.height, fb_len, frames))
    }

    fn flush(&mut self) -> Result<(), isize> {
        fence(Ordering::Release);
        let resp: GpuCtrlHeader = self
            .send_cmd(&GpuTransferToHost2d {
                header: GpuCtrlHeader::new(GPU_CMD_TRANSFER_TO_HOST_2D),
                rect: self.rect,
                offset: 0,
                resource_id: GPU_RESOURCE_ID_FB,
                padding: 0,
            })
            .ok_or(-5isize)?;
        if resp.hdr_type != GPU_RESP_OK_NODATA {
            return Err(-5);
        }
        let resp: GpuCtrlHeader = self
            .send_cmd(&GpuResourceFlush {
                header: GpuCtrlHeader::new(GPU_CMD_RESOURCE_FLUSH),
                rect: self.rect,
                resource_id: GPU_RESOURCE_ID_FB,
                padding: 0,
            })
            .ok_or(-5isize)?;
        if resp.hdr_type != GPU_RESP_OK_NODATA {
            return Err(-5);
        }
        Ok(())
    }
}

/// Persistent LoongArch64 PCI `virtio-gpu` 2D framebuffer device.
pub struct PciVirtioGpu {
    inner: UPSafeCell<VirtioGpuTransport>,
    width: u32,
    height: u32,
    fb_len: usize,
    fb_pa: usize,
    fb_frames: Vec<Arc<FrameTracker>>,
}

impl PciVirtioGpu {
    /// Probe the PCI bus for a `virtio-gpu-pci` device and initialize its 2D scanout.
    pub fn try_new() -> Option<Self> {
        let mut device = find_virtio_gpu_device()?;
        let common = find_virtio_capability(device, VIRTIO_PCI_CAP_COMMON_CFG)?;
        let notify = find_virtio_capability(device, VIRTIO_PCI_CAP_NOTIFY_CFG)?;
        device = configure_virtio_bar(device.device, device, common.bar);
        if notify.bar != common.bar {
            device = configure_virtio_bar(device.device, device, notify.bar);
        }
        let base = bar_base(device, common.bar);
        if base == 0 {
            return None;
        }
        let common_phys = base.checked_add(common.bar_offset as usize)?;
        let common_base = super::paging::phys_to_mmio_addr(common_phys);
        write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SELECT, 0);
        let queue0_size = read_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SIZE);
        let mut transport = VirtioGpuTransport::start(device, common_base, queue0_size)?;
        let (width, height, fb_len, fb_frames) = transport.setup_scanout()?;
        let fb_pa = PhysAddr::from(fb_frames[0].ppn).0;
        let _ = transport.flush();
        Some(Self {
            // SAFETY: Single-core GPU command submission is serialized by `UPSafeCell`.
            inner: unsafe { UPSafeCell::new(transport) },
            width,
            height,
            fb_len,
            fb_pa,
            fb_frames,
        })
    }

    /// Return the active display resolution `(width, height)`.
    pub fn resolution(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Return the framebuffer byte length (`width * height * 4`).
    pub fn framebuffer_len(&self) -> usize {
        self.fb_len
    }

    /// Return the base physical address of the contiguous DMA framebuffer.
    pub fn framebuffer_pa(&self) -> usize {
        self.fb_pa
    }

    /// Return the reference-counted contiguous physical frames backing the framebuffer.
    pub fn framebuffer_frames(&self) -> &[Arc<FrameTracker>] {
        &self.fb_frames
    }

    /// Flush the framebuffer contents to the host VirtIO-GPU display.
    pub fn flush(&self) -> Result<(), isize> {
        self.inner.exclusive_access().flush()
    }
}

fn find_virtio_gpu_device() -> Option<PciDevice> {
    for device in 0..32 {
        let Some(info) = read_device(0, device, 0) else {
            continue;
        };
        let is_virtio_gpu = info.vendor_id == VIRTIO_VENDOR_ID
            && (info.device_id == VIRTIO_GPU_DEVICE_ID || info.class_code == PCI_CLASS_DISPLAY);
        if is_virtio_gpu {
            return Some(info);
        }
    }
    None
}

fn clear_gpu_virtq() {
    unsafe {
        // SAFETY: Static GPU virtqueue buffers are initialized before `DRIVER_OK`
        // and serialized by `PciVirtioGpu::inner`.
        write_bytes(
            core::ptr::addr_of_mut!(GPU_VIRTQ_DESC.0) as *mut u8,
            0,
            16 * GPU_VIRTQ_SIZE as usize,
        );
        write_bytes(core::ptr::addr_of_mut!(GPU_VIRTQ_AVAIL.0) as *mut u8, 0, 64);
        write_bytes(core::ptr::addr_of_mut!(GPU_VIRTQ_USED.0) as *mut u8, 0, 128);
        GPU_VIRTQ_AVAIL_IDX = 0;
    }
}

fn next_gpu_virtq_avail_idx() -> u16 {
    unsafe {
        // SAFETY: Serialized by `PciVirtioGpu::inner`.
        let idx = GPU_VIRTQ_AVAIL_IDX;
        GPU_VIRTQ_AVAIL_IDX = GPU_VIRTQ_AVAIL_IDX.wrapping_add(1);
        idx
    }
}

fn write_gpu_virtq_desc(index: usize, addr: u64, len: u32, flags: u16, next: u16) {
    let desc = gpu_virtq_desc_addr() + index * 16;
    write_le_u64(desc, addr);
    write_le_u32(desc + 8, len);
    write_le_u16(desc + 12, flags);
    write_le_u16(desc + 14, next);
}

fn gpu_virtq_desc_addr() -> usize {
    unsafe {
        // SAFETY: Exposes the stable kernel virtual address of static DMA memory.
        core::ptr::addr_of!(GPU_VIRTQ_DESC.0) as *const u8 as usize
    }
}

fn gpu_virtq_avail_addr() -> usize {
    unsafe {
        // SAFETY: Exposes the stable kernel virtual address of static DMA memory.
        core::ptr::addr_of!(GPU_VIRTQ_AVAIL.0) as *const u8 as usize
    }
}

fn gpu_virtq_used_addr() -> usize {
    unsafe {
        // SAFETY: Exposes the stable kernel virtual address of static DMA memory.
        core::ptr::addr_of!(GPU_VIRTQ_USED.0) as *const u8 as usize
    }
}

fn gpu_cmd_req_addr() -> usize {
    unsafe {
        // SAFETY: Exposes the stable kernel virtual address of static DMA memory.
        core::ptr::addr_of!(GPU_CMD_REQ.0) as *const u8 as usize
    }
}

fn gpu_cmd_resp_addr() -> usize {
    unsafe {
        // SAFETY: Exposes the stable kernel virtual address of static DMA memory.
        core::ptr::addr_of!(GPU_CMD_RESP.0) as *const u8 as usize
    }
}

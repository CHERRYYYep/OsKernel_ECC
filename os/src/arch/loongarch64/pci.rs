//! Early PCI discovery helpers for QEMU LoongArch64 `virt`.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_bytes, write_volatile};
use core::sync::atomic::{fence, Ordering};
use ext4_view::{Ext4, Ext4Read, IoError};

use super::{paging, platform, trap, trap_context};
use crate::config::{PAGE_SIZE, TRAMPOLINE, TRAP_CONTEXT_BASE, USER_STACK_SIZE};
use crate::mm::ElfInfo;
use crate::mm::{MapPermission, MemorySet, VirtAddr};
use crate::sync::UPSafeCell;
use easy_fs::BlockDevice;

/// PCI ECAM base reported by the QEMU `virt` device tree.
pub const PCI_ECAM_BASE: usize = 0x2000_0000;

/// PCI ECAM size reported by the QEMU `virt` device tree.
pub const PCI_ECAM_SIZE: usize = 0x0800_0000;

/// First PCI bus number reported by the QEMU `virt` device tree.
pub const PCI_BUS_START: u8 = 0x00;

/// Last PCI bus number reported by the QEMU `virt` device tree.
pub const PCI_BUS_END: u8 = 0x7f;

/// PCI memory window base reported by the QEMU `virt` device tree.
pub const PCI_MMIO_BASE: usize = 0x4000_0000;

/// PCI memory window size reported by the QEMU `virt` device tree.
pub const PCI_MMIO_SIZE: usize = 0x4000_0000;

/// PCI I/O window base reported by the QEMU `virt` device tree.
pub const PCI_IO_BASE: usize = 0x1800_4000;

/// PCI I/O window size reported by the QEMU `virt` device tree.
pub const PCI_IO_SIZE: usize = 0x0000_c000;

const VIRTIO_VENDOR_ID: u16 = 0x1af4;
const VIRTIO_BLOCK_DEVICE_ID: u16 = 0x1001;
const PCI_CLASS_MASS_STORAGE: u8 = 0x01;
const PCI_SUBCLASS_BLOCK: u8 = 0x80;
const PCI_STATUS_CAPABILITIES: u16 = 1 << 4;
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
const VIRTIO_PCI_CAP_ISR_CFG: u8 = 3;
const VIRTIO_PCI_CAP_DEVICE_CFG: u8 = 4;
const VIRTIO_PCI_CAP_PCI_CFG: u8 = 5;
const EARLY_VIRTIO_BLK_BAR4_BASE: usize = PCI_MMIO_BASE;
const VIRTIO_COMMON_DEVICE_FEATURE_SELECT: usize = 0x00;
const VIRTIO_COMMON_DEVICE_FEATURE: usize = 0x04;
const VIRTIO_COMMON_DRIVER_FEATURE_SELECT: usize = 0x08;
const VIRTIO_COMMON_DRIVER_FEATURE: usize = 0x0c;
const VIRTIO_COMMON_QUEUE_SELECT: usize = 0x16;
const VIRTIO_COMMON_QUEUE_SIZE: usize = 0x18;
const VIRTIO_COMMON_QUEUE_ENABLE: usize = 0x1c;
const VIRTIO_COMMON_QUEUE_NOTIFY_OFF: usize = 0x1e;
const VIRTIO_COMMON_QUEUE_DESC: usize = 0x20;
const VIRTIO_COMMON_QUEUE_DRIVER: usize = 0x28;
const VIRTIO_COMMON_QUEUE_DEVICE: usize = 0x30;
const VIRTIO_COMMON_NUM_QUEUES: usize = 0x12;
const VIRTIO_COMMON_DEVICE_STATUS: usize = 0x14;
const VIRTIO_STATUS_ACKNOWLEDGE: u8 = 1;
const VIRTIO_STATUS_DRIVER: u8 = 2;
const VIRTIO_STATUS_FEATURES_OK: u8 = 8;
const VIRTIO_STATUS_DRIVER_OK: u8 = 4;
const VIRTIO_FEATURE_VERSION_1_LOW: u32 = 0;
const VIRTIO_FEATURE_VERSION_1_HIGH: u32 = 1;
const VIRTIO_BLK_CONFIG_CAPACITY: usize = 0x00;
const VIRTIO_BLK_T_IN: u32 = 0;
const VIRTIO_BLK_SECTOR_SIZE: usize = 512;
const EXT4_SUPERBLOCK_SECTOR: u64 = 2;
const EXT4_SUPERBLOCK_MAGIC_OFFSET_IN_SECTOR: usize = 0x38;
const EXT4_BLOCK_SECTORS: u64 = 8;
const MUSL_BASIC_EXIT_FIRST_EXT4_BLOCK: u64 = 652_047;
const MUSL_BASIC_EXIT_FIRST_SECTOR: u64 = MUSL_BASIC_EXIT_FIRST_EXT4_BLOCK * EXT4_BLOCK_SECTORS;
const MUSL_BASIC_EXIT_PATH: &str = "/musl/basic/exit";
const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const ELF_CLASS_64: u8 = 2;
const ELF_DATA_LSB: u8 = 1;
const ELF_HEADER_SIZE: usize = 64;
const ELF_MACHINE_LOONGARCH: u16 = 0x0102;
const ELF_MACHINE_OFFSET: usize = 0x12;
const ELF_ENTRY_OFFSET: usize = 0x18;
const ELF_PHOFF_OFFSET: usize = 0x20;
const ELF_PHENTSIZE_OFFSET: usize = 0x36;
const ELF_PHNUM_OFFSET: usize = 0x38;
const ELF_PHDR_SIZE: usize = 56;
const ELF_PHDR_TYPE_OFFSET: usize = 0x00;
const ELF_PHDR_OFFSET_OFFSET: usize = 0x08;
const ELF_PHDR_VADDR_OFFSET: usize = 0x10;
const ELF_PHDR_FLAGS_OFFSET: usize = 0x04;
const ELF_PHDR_FILESZ_OFFSET: usize = 0x20;
const ELF_PHDR_MEMSZ_OFFSET: usize = 0x28;
const ELF_PHDR_ALIGN_OFFSET: usize = 0x30;
const ELF_PT_LOAD: u32 = 1;
const ELF_PT_INTERP: u32 = 3;
const ELF_PT_TLS: u32 = 7;
const ELF_PF_X: u32 = 1;
const ELF_PF_W: u32 = 2;
const ELF_PF_R: u32 = 4;
const EARLY_ELF_LOAD_MAX: usize = 4;
const EARLY_ELF_LOAD_SAMPLE_SIZE: usize = 16;
const EARLY_ELF_LOAD_VERIFY_CHUNK: usize = 4096;
const EARLY_ELF_LOAD_DIGEST_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const EARLY_ELF_LOAD_DIGEST_PRIME: u64 = 0x0000_0100_0000_01b3;
const EARLY_INTERP_LOAD_BASE: u64 = 0x4000_0000;
const EARLY_INTERP_PATH_MAX: usize = 128;
const EARLY_USER_PAGE_SIZE: u64 = 4096;
const EARLY_USER_STACK_GAP: u64 = 0x0100_0000;
const EARLY_USER_STACK_SIZE: u64 = 256 * 1024;
const EARLY_STACK_WORD_SIZE: u64 = 8;
const EARLY_STACK_RANDOM_SIZE: u64 = 16;
const EARLY_STACK_ALIGN: u64 = 16;
const EARLY_AUXV_PAIR_COUNT: u64 = 15;
const EARLY_AT_NULL: u64 = 0;
const EARLY_AT_PHDR: u64 = 3;
const EARLY_AT_PHENT: u64 = 4;
const EARLY_AT_PHNUM: u64 = 5;
const EARLY_AT_PAGESZ: u64 = 6;
const EARLY_AT_BASE: u64 = 7;
const EARLY_AT_FLAGS: u64 = 8;
const EARLY_AT_ENTRY: u64 = 9;
const EARLY_AT_UID: u64 = 11;
const EARLY_AT_EUID: u64 = 12;
const EARLY_AT_GID: u64 = 13;
const EARLY_AT_EGID: u64 = 14;
const EARLY_AT_CLKTCK: u64 = 17;
const EARLY_AT_SECURE: u64 = 23;
const EARLY_AT_RANDOM: u64 = 25;
const EARLY_AUXV_CLKTCK: u64 = 100;
const EARLY_TLS_TP_OFFSET: u64 = 0;
const MUSL_LIB_PREFIX: &[u8] = b"/musl/lib/";
const MUSL_LIBC_PATH: &[u8] = b"/musl/lib/libc.so";
const EARLY_STACK_ARG0: &[u8] = b"/musl/basic/exit";
const EARLY_STACK_ENVS: [&[u8]; 4] = [
    b"PATH=.:/:/bin:/sbin:/usr/bin:/usr/sbin",
    b"HOME=/",
    b"TERM=vt100",
    b"LD_LIBRARY_PATH=/musl/lib:/glibc/lib:./lib:../lib",
];
const LIB64_PREFIX: &[u8] = b"/lib64/";
const LIB_PREFIX: &[u8] = b"/lib/";
const LOONGARCH_LD_NAME: &[u8] = b"ld-linux-loongarch-lp64d.so.1";
const VIRTQ_DESC_F_NEXT: u16 = 1;
const VIRTQ_DESC_F_WRITE: u16 = 2;
const EARLY_VIRTQ_SIZE: u16 = 8;
const EARLY_VIRTQ_POLL_LIMIT: usize = 100_000_000;

#[repr(C, align(4096))]
struct EarlyVirtqDescTable([u8; 16 * EARLY_VIRTQ_SIZE as usize]);

#[repr(C, align(4096))]
struct EarlyVirtqAvail([u8; 64]);

#[repr(C, align(4096))]
struct EarlyVirtqUsed([u8; 128]);

#[repr(C, align(16))]
struct EarlyVirtioBlockHeader([u8; 16]);

#[repr(C, align(512))]
struct EarlyVirtioBlockData([u8; VIRTIO_BLK_SECTOR_SIZE]);

#[repr(C, align(4096))]
struct EarlyUserStackBytes([u8; EARLY_USER_STACK_SIZE as usize]);

#[repr(C, align(4096))]
struct EarlyUserPageBytes([u8; EARLY_USER_PAGE_SIZE as usize]);

static mut EARLY_VIRTQ_DESC: EarlyVirtqDescTable =
    EarlyVirtqDescTable([0; 16 * EARLY_VIRTQ_SIZE as usize]);
static mut EARLY_VIRTQ_AVAIL: EarlyVirtqAvail = EarlyVirtqAvail([0; 64]);
static mut EARLY_VIRTQ_USED: EarlyVirtqUsed = EarlyVirtqUsed([0; 128]);
static mut EARLY_VIRTIO_BLK_HEADER: EarlyVirtioBlockHeader = EarlyVirtioBlockHeader([0; 16]);
static mut EARLY_VIRTIO_BLK_DATA: EarlyVirtioBlockData =
    EarlyVirtioBlockData([0; VIRTIO_BLK_SECTOR_SIZE]);
static mut EARLY_VIRTIO_BLK_STATUS: u8 = 0xff;
static mut EARLY_VIRTQ_AVAIL_IDX: u16 = 0;
static mut EARLY_USER_STACK_BYTES: EarlyUserStackBytes =
    EarlyUserStackBytes([0; EARLY_USER_STACK_SIZE as usize]);
static mut EARLY_USER_PAGE_BYTES: EarlyUserPageBytes =
    EarlyUserPageBytes([0; EARLY_USER_PAGE_SIZE as usize]);

/// User program image loaded from the LoongArch64 ext4 test disk.
pub struct EarlyUserImage {
    /// Application ELF bytes.
    pub app: Vec<u8>,
    /// Interpreter ELF bytes.
    pub interp: Vec<u8>,
    /// Application path used for argv[0].
    pub path: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PciDevice {
    bus: u8,
    device: u8,
    function: u8,
    vendor_id: u16,
    device_id: u16,
    class_code: u8,
    subclass: u8,
    prog_if: u8,
    header_type: u8,
    bars: [u32; 6],
    status: u16,
    capability_pointer: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct VirtioPciCapability {
    offset: u8,
    cfg_type: u8,
    bar: u8,
    id: u8,
    bar_offset: u32,
    length: u32,
    notify_multiplier: Option<u32>,
}

/// Report early PCI config-space visibility on LoongArch64 QEMU `virt`.
pub fn report_status() {
    platform::console_write_fmt(format_args!(
        "[kernel-la] pci ecam={:#x} size={:#x} bus={:#x}..={:#x} mmio={:#x}+{:#x} io={:#x}+{:#x}\n",
        PCI_ECAM_BASE,
        PCI_ECAM_SIZE,
        PCI_BUS_START,
        PCI_BUS_END,
        PCI_MMIO_BASE,
        PCI_MMIO_SIZE,
        PCI_IO_BASE,
        PCI_IO_SIZE
    ));
    let mut found_count = 0usize;
    let mut found_virtio_blk = false;
    for device in 0..32 {
        if let Some(info) = read_device(0, device, 0) {
            found_count += 1;
            let is_virtio_blk = info.vendor_id == VIRTIO_VENDOR_ID
                && (info.device_id == VIRTIO_BLOCK_DEVICE_ID
                    || (info.class_code == PCI_CLASS_MASS_STORAGE
                        && info.subclass == PCI_SUBCLASS_BLOCK));
            found_virtio_blk |= is_virtio_blk;
            platform::console_write_fmt(format_args!(
                "[kernel-la] pci dev {:02x}:{:02x}.{} vendor={:#06x} device={:#06x} class={:#04x}/{:#04x}/{:#04x} header={:#04x} bar0={:#010x} bar1={:#010x} virtio_blk={}\n",
                info.bus,
                info.device,
                info.function,
                info.vendor_id,
                info.device_id,
                info.class_code,
                info.subclass,
                info.prog_if,
                info.header_type,
                info.bars[0],
                info.bars[1],
                is_virtio_blk
            ));
            let mut capability_device = info;
            if is_virtio_blk {
                platform::console_write_fmt(format_args!(
                    "[kernel-la] virtio-blk bars [{:#010x}, {:#010x}, {:#010x}, {:#010x}, {:#010x}, {:#010x}]\n",
                    info.bars[0],
                    info.bars[1],
                    info.bars[2],
                    info.bars[3],
                    info.bars[4],
                    info.bars[5]
                ));
                capability_device = probe_virtio_block_bar(device, info);
            }
            if info.status & PCI_STATUS_CAPABILITIES != 0 {
                platform::console_write_fmt(format_args!(
                    "[kernel-la] pci caps {:02x}:{:02x}.{} ptr={:#04x}\n",
                    capability_device.bus,
                    capability_device.device,
                    capability_device.function,
                    capability_device.capability_pointer
                ));
                report_capabilities(capability_device);
            }
        }
    }
    platform::console_write_fmt(format_args!(
        "[kernel-la] pci scan bus0 devices={} virtio_blk={}\n",
        found_count, found_virtio_blk
    ));
}

/// Load `/musl/basic/exit` and its interpreter from the LoongArch64 disk.
pub fn load_basic_exit_image() -> Option<EarlyUserImage> {
    load_user_image(MUSL_BASIC_EXIT_PATH)
}

/// Load a LoongArch64 user ELF and its interpreter from the test disk.
pub fn load_user_image(path: &'static str) -> Option<EarlyUserImage> {
    let device = find_virtio_block_device()?;
    let device = probe_virtio_block_bar(device.device, device);
    let common = find_virtio_capability(device, VIRTIO_PCI_CAP_COMMON_CFG)?;
    let base = bar_base(device, common.bar);
    if base == 0 {
        return None;
    }
    let common_base = base.checked_add(common.bar_offset as usize)?;
    write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SELECT, 0);
    let queue0_size = read_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SIZE);
    let block = EarlyVirtioBlockDevice::start(device, common_base, queue0_size)?;
    let probe = probe_ext4_file_at(block, path)?;
    let _ = reset_virtio_device(common_base);
    Some(EarlyUserImage {
        app: probe.app_bytes,
        interp: probe.interp_bytes,
        path,
    })
}

/// Read a file from the LoongArch64 test disk through the early PCI block path.
/// Persistent LoongArch64 PCI virtio-blk device implementing `easy_fs::BlockDevice`.
pub struct PciVirtioBlockDevice {
    inner: UPSafeCell<EarlyVirtioBlockDevice>,
}

impl PciVirtioBlockDevice {
    /// Discover and initialize the QEMU `virt` PCI virtio-blk device once.
    pub fn new() -> Self {
        let device = find_virtio_block_device().expect("missing LoongArch64 PCI virtio-blk device");
        let device = configure_virtio_block_bar(device.device, device);
        let common = find_virtio_capability(device, VIRTIO_PCI_CAP_COMMON_CFG)
            .expect("missing virtio-pci common cfg capability");
        let base = bar_base(device, common.bar);
        assert!(base != 0, "virtio-pci common cfg BAR base is zero");
        let common_base = base
            .checked_add(common.bar_offset as usize)
            .expect("virtio-pci common cfg address overflow");
        write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SELECT, 0);
        let queue0_size = read_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SIZE);
        let block = EarlyVirtioBlockDevice::start(device, common_base, queue0_size)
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

/// Read an ext4 regular file from the LoongArch64 judge image.
pub fn read_file(path: &str) -> Option<Vec<u8>> {
    let device = find_virtio_block_device()?;
    let device = probe_virtio_block_bar(device.device, device);
    let common = find_virtio_capability(device, VIRTIO_PCI_CAP_COMMON_CFG)?;
    let base = bar_base(device, common.bar);
    if base == 0 {
        return None;
    }
    let common_base = base.checked_add(common.bar_offset as usize)?;
    write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SELECT, 0);
    let queue0_size = read_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SIZE);
    let block = EarlyVirtioBlockDevice::start(device, common_base, queue0_size)?;
    let fs = Ext4::load(Box::new(EarlyExt4Reader { block })).ok()?;
    let metadata = fs.metadata(path).ok()?;
    if !metadata.file_type().is_regular_file() || metadata.is_dir() {
        let _ = reset_virtio_device(common_base);
        return None;
    }
    let bytes = read_ext4_file(&fs, path, metadata.len())?;
    let _ = reset_virtio_device(common_base);
    Some(bytes)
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
    let bar4_size = probe_bar_size(info, 4);
    if bar4_size == 0 || bar4_size > PCI_MMIO_SIZE {
        return info;
    }
    write_bar(info, 4, EARLY_VIRTIO_BLK_BAR4_BASE as u32);
    enable_device_memory(info);
    read_device(info.bus, device, info.function).unwrap_or(info)
}

fn probe_virtio_block_bar(device: u8, info: PciDevice) -> PciDevice {
    let bar4_size = probe_bar_size(info, 4);
    platform::console_write_fmt(format_args!(
        "[kernel-la] virtio-blk bar4 size={:#x} planned_base={:#x}\n",
        bar4_size, EARLY_VIRTIO_BLK_BAR4_BASE
    ));
    if bar4_size == 0 || bar4_size > PCI_MMIO_SIZE {
        return info;
    }
    write_bar(info, 4, EARLY_VIRTIO_BLK_BAR4_BASE as u32);
    enable_device_memory(info);
    let updated = read_device(info.bus, device, info.function).unwrap();
    platform::console_write_fmt(format_args!(
        "[kernel-la] virtio-blk configured bar4={:#010x} command={:#06x}\n",
        updated.bars[4],
        read_command(updated)
    ));
    report_virtio_common_cfg(updated);
    updated
}

fn read_device(bus: u8, device: u8, function: u8) -> Option<PciDevice> {
    let id = read_config_u32(bus, device, function, 0x00);
    let vendor_id = (id & 0xffff) as u16;
    if vendor_id == 0xffff {
        return None;
    }
    let device_id = (id >> 16) as u16;
    let command_status = read_config_u32(bus, device, function, 0x04);
    let class = read_config_u32(bus, device, function, 0x08);
    let header = read_config_u32(bus, device, function, 0x0c);
    Some(PciDevice {
        bus,
        device,
        function,
        vendor_id,
        device_id,
        class_code: (class >> 24) as u8,
        subclass: (class >> 16) as u8,
        prog_if: (class >> 8) as u8,
        header_type: ((header >> 16) & 0xff) as u8,
        bars: [
            read_config_u32(bus, device, function, 0x10),
            read_config_u32(bus, device, function, 0x14),
            read_config_u32(bus, device, function, 0x18),
            read_config_u32(bus, device, function, 0x1c),
            read_config_u32(bus, device, function, 0x20),
            read_config_u32(bus, device, function, 0x24),
        ],
        status: (command_status >> 16) as u16,
        capability_pointer: read_config_u8(bus, device, function, PCI_CAP_POINTER_OFFSET) & !0x3,
    })
}

fn report_capabilities(device: PciDevice) {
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
        platform::console_write_fmt(format_args!(
            "[kernel-la] pci cap {:02x}:{:02x}.{} off={:#04x} id={:#04x} next={:#04x}\n",
            device.bus, device.device, device.function, offset, cap_id, next
        ));
        if cap_id == PCI_CAP_VENDOR_SPECIFIC {
            if let Some(cap) = read_virtio_capability(device, offset) {
                platform::console_write_fmt(format_args!(
                    "[kernel-la] virtio-pci cap type={}({}) bar={} base={:#x} id={} off={:#x} len={:#x} notify_mult={}\n",
                    cap.cfg_type,
                    virtio_cap_name(cap.cfg_type),
                    cap.bar,
                    bar_base(device, cap.bar),
                    cap.id,
                    cap.bar_offset,
                    cap.length,
                    NotifyMultiplier(cap.notify_multiplier)
                ));
            }
        }
        if next == 0 || next == offset {
            break;
        }
        offset = next;
        steps += 1;
    }
    if steps >= PCI_CAPABILITY_WALK_LIMIT {
        platform::console_write_fmt(format_args!(
            "[kernel-la] pci cap walk stopped at limit for {:02x}:{:02x}.{}\n",
            device.bus, device.device, device.function
        ));
    }
}

fn read_virtio_capability(device: PciDevice, offset: u8) -> Option<VirtioPciCapability> {
    let cfg_type = read_config_u8(
        device.bus,
        device.device,
        device.function,
        offset as usize + 3,
    );
    let bar = read_config_u8(
        device.bus,
        device.device,
        device.function,
        offset as usize + 4,
    );
    let id = read_config_u8(
        device.bus,
        device.device,
        device.function,
        offset as usize + 5,
    );
    let bar_offset = read_config_u32(
        device.bus,
        device.device,
        device.function,
        offset as usize + 8,
    );
    let length = read_config_u32(
        device.bus,
        device.device,
        device.function,
        offset as usize + 12,
    );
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
        offset,
        cfg_type,
        bar,
        id,
        bar_offset,
        length,
        notify_multiplier,
    })
}

fn report_virtio_common_cfg(device: PciDevice) {
    let Some(common) = find_virtio_capability(device, VIRTIO_PCI_CAP_COMMON_CFG) else {
        platform::console_write_str("[kernel-la] virtio-blk common cfg missing\n");
        return;
    };
    let base = bar_base(device, common.bar);
    if base == 0 {
        platform::console_write_str("[kernel-la] virtio-blk common cfg base unavailable\n");
        return;
    }
    let cfg_base = base + common.bar_offset as usize;
    write_mmio_u32(cfg_base + VIRTIO_COMMON_DEVICE_FEATURE_SELECT, 0);
    let features0 = read_mmio_u32(cfg_base + VIRTIO_COMMON_DEVICE_FEATURE);
    write_mmio_u32(cfg_base + VIRTIO_COMMON_DEVICE_FEATURE_SELECT, 1);
    let features1 = read_mmio_u32(cfg_base + VIRTIO_COMMON_DEVICE_FEATURE);
    let num_queues = read_mmio_u16(cfg_base + VIRTIO_COMMON_NUM_QUEUES);
    let status = read_mmio_u8(cfg_base + VIRTIO_COMMON_DEVICE_STATUS);
    write_mmio_u16(cfg_base + VIRTIO_COMMON_QUEUE_SELECT, 0);
    let queue0_size = read_mmio_u16(cfg_base + VIRTIO_COMMON_QUEUE_SIZE);
    let queue0_enable = read_mmio_u16(cfg_base + VIRTIO_COMMON_QUEUE_ENABLE);
    platform::console_write_fmt(format_args!(
        "[kernel-la] virtio-blk common base={:#x} features=({:#010x},{:#010x}) num_queues={} queue0_size={} queue0_enable={} status={:#04x}\n",
        cfg_base, features0, features1, num_queues, queue0_size, queue0_enable, status
    ));
    report_virtio_block_config(device);
    probe_virtio_block_read(device, cfg_base, queue0_size);
}

fn report_virtio_block_config(device: PciDevice) {
    let Some(config) = find_virtio_capability(device, VIRTIO_PCI_CAP_DEVICE_CFG) else {
        platform::console_write_str("[kernel-la] virtio-blk device cfg missing\n");
        return;
    };
    let base = bar_base(device, config.bar);
    if base == 0 {
        platform::console_write_str("[kernel-la] virtio-blk device cfg base unavailable\n");
        return;
    }
    let cfg_base = base + config.bar_offset as usize;
    let capacity = read_mmio_u64(cfg_base + VIRTIO_BLK_CONFIG_CAPACITY);
    platform::console_write_fmt(format_args!(
        "[kernel-la] virtio-blk device cfg base={:#x} capacity_sectors={} capacity_bytes={}\n",
        cfg_base,
        capacity,
        capacity.saturating_mul(512)
    ));
}

fn probe_virtio_block_read(device: PciDevice, common_base: usize, queue0_size: u16) {
    let Some(mut block) = EarlyVirtioBlockDevice::start(device, common_base, queue0_size) else {
        return;
    };
    let superblock_result = block.read_sector(EXT4_SUPERBLOCK_SECTOR);
    let exit_elf_result = block.read_sector(MUSL_BASIC_EXIT_FIRST_SECTOR);
    let reset_status = block.reset_status;
    let features_ok_status = block.features_ok_status;
    let accepted_version1 = block.accepted_version1();
    let driver_ok_status = block.driver_ok_status;
    let exit_probe = probe_ext4_file(block);
    let final_reset_status = reset_virtio_device(common_base);
    platform::console_write_fmt(format_args!(
        "[kernel-la] virtio-blk status reset={:#04x} features_ok={:#04x} accepted_version1={} driver_ok={:#04x} final_reset={:#04x}\n",
        reset_status,
        features_ok_status,
        accepted_version1,
        driver_ok_status,
        final_reset_status
    ));
    match superblock_result {
        Some(result) => platform::console_write_fmt(format_args!(
            "[kernel-la] virtio-blk read sector={} used_id={} used_len={} req_status={:#04x} ext4_magic={:#06x} first16={:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x} {:02x}\n",
            EXT4_SUPERBLOCK_SECTOR,
            result.used_id,
            result.used_len,
            result.status,
            result.ext4_magic,
            result.first16[0],
            result.first16[1],
            result.first16[2],
            result.first16[3],
            result.first16[4],
            result.first16[5],
            result.first16[6],
            result.first16[7],
            result.first16[8],
            result.first16[9],
            result.first16[10],
            result.first16[11],
            result.first16[12],
            result.first16[13],
            result.first16[14],
            result.first16[15]
        )),
        None => platform::console_write_fmt(format_args!(
            "[kernel-la] virtio-blk read sector={} timeout\n",
            EXT4_SUPERBLOCK_SECTOR
        )),
    }
    match exit_elf_result {
        Some(result) => platform::console_write_fmt(format_args!(
            "[kernel-la] virtio-blk read /musl/basic/exit sector={} used_id={} used_len={} req_status={:#04x} elf_magic={} elf_machine={:#06x} loongarch={}\n",
            MUSL_BASIC_EXIT_FIRST_SECTOR,
            result.used_id,
            result.used_len,
            result.status,
            ElfMagic(result.first16),
            result.elf_machine,
            result.elf_machine == ELF_MACHINE_LOONGARCH
        )),
        None => platform::console_write_fmt(format_args!(
            "[kernel-la] virtio-blk read /musl/basic/exit sector={} timeout\n",
            MUSL_BASIC_EXIT_FIRST_SECTOR
        )),
    }
    match exit_probe.as_ref() {
        Some(probe) => platform::console_write_fmt(format_args!(
            "[kernel-la] ext4 path read path={} len={} regular={} dir={} elf_magic={} elf_machine={:#06x} loongarch={} entry={:#x} phnum={} load_count={} interp={} max_load_end={:#x} loads={} tls={} load_plan={} load_pages={} load_pte={} load_data={} interp_path={} interp_len={} interp_entry={:#x} interp_phnum={} interp_load_count={} interp_max_load_end={:#x} interp_loads={} interp_tls={} interp_plan={} interp_pages={} interp_pte={} interp_data={} combined_plan={} stack_plan={} stack_image_plan={} stack_bytes_plan={} trap_context_plan={} layout_check={}\n",
            MUSL_BASIC_EXIT_PATH,
            probe.meta.len,
            probe.meta.is_regular,
            probe.meta.is_dir,
            ElfMagic(probe.first16),
            probe.elf_machine,
            probe.elf_machine == ELF_MACHINE_LOONGARCH,
            probe.elf.entry,
            probe.elf.ph_count,
            probe.elf.load_count,
            InterpPath(probe.elf.interp),
            probe.elf.max_load_end,
            ElfLoads(&probe.elf),
            ElfTls(probe.elf.tls),
            ElfLoadPlan {
                elf: &probe.elf,
                load_bias: 0,
                entry_bias: 0,
            },
            ElfLoadPages {
                elf: &probe.elf,
                load_bias: 0,
            },
            ElfLoadPtes {
                elf: &probe.elf,
                load_bias: 0,
            },
            ElfLoadData(&probe.load_data),
            InterpPath(probe.interp_path),
            probe.interp_len,
            probe.interp_elf.entry,
            probe.interp_elf.ph_count,
            probe.interp_elf.load_count,
            probe.interp_elf.max_load_end,
            ElfLoads(&probe.interp_elf),
            ElfTls(probe.interp_elf.tls),
            ElfLoadPlan {
                elf: &probe.interp_elf,
                load_bias: EARLY_INTERP_LOAD_BASE,
                entry_bias: EARLY_INTERP_LOAD_BASE,
            },
            ElfLoadPages {
                elf: &probe.interp_elf,
                load_bias: EARLY_INTERP_LOAD_BASE,
            },
            ElfLoadPtes {
                elf: &probe.interp_elf,
                load_bias: EARLY_INTERP_LOAD_BASE,
            },
            ElfLoadData(&probe.interp_load_data),
            ElfCombinedPlan(&probe),
            ElfStackPlan(&probe),
            ElfStackImagePlan(&probe),
            ElfStackBytesPlan(&probe),
            ElfTrapContextPlan(&probe),
            ElfLayoutCheck(&probe)
        )),
        None => platform::console_write_fmt(format_args!(
            "[kernel-la] ext4 path read path={} unavailable\n",
            MUSL_BASIC_EXIT_PATH
        )),
    }
    if let Some(probe) = exit_probe.as_ref() {
        report_user_memory_set_probe(probe);
    }
}

struct EarlyVirtioBlockDevice {
    notify_addr: usize,
    reset_status: u8,
    features_ok_status: u8,
    driver_ok_status: u8,
}

impl EarlyVirtioBlockDevice {
    fn start(device: PciDevice, common_base: usize, queue0_size: u16) -> Option<Self> {
        let Some(notify) = find_virtio_capability(device, VIRTIO_PCI_CAP_NOTIFY_CFG) else {
            platform::console_write_str("[kernel-la] virtio-blk notify cfg missing\n");
            return None;
        };
        let notify_base = bar_base(device, notify.bar);
        let notify_multiplier = notify.notify_multiplier.unwrap_or(0) as usize;
        if notify_base == 0 {
            platform::console_write_str("[kernel-la] virtio-blk notify base unavailable\n");
            return None;
        }
        write_mmio_u8(common_base + VIRTIO_COMMON_DEVICE_STATUS, 0);
        let reset_status = read_mmio_u8(common_base + VIRTIO_COMMON_DEVICE_STATUS);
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
            let final_reset_status = read_mmio_u8(common_base + VIRTIO_COMMON_DEVICE_STATUS);
            platform::console_write_fmt(format_args!(
                "[kernel-la] virtio-blk status reset={:#04x} features_ok={:#04x} accepted_version1={} final_reset={:#04x}\n",
                reset_status,
                features_ok_status,
                features_ok_status & VIRTIO_STATUS_FEATURES_OK != 0,
                final_reset_status
            ));
            return None;
        }
        write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SELECT, 0);
        write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_SIZE, EARLY_VIRTQ_SIZE);
        let queue_notify_off = read_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_NOTIFY_OFF);
        clear_early_virtq();
        let desc_addr = early_virtq_desc_addr();
        let avail_addr = early_virtq_avail_addr();
        let used_addr = early_virtq_used_addr();
        write_mmio_u64(common_base + VIRTIO_COMMON_QUEUE_DESC, desc_addr as u64);
        write_mmio_u64(common_base + VIRTIO_COMMON_QUEUE_DRIVER, avail_addr as u64);
        write_mmio_u64(common_base + VIRTIO_COMMON_QUEUE_DEVICE, used_addr as u64);
        write_mmio_u16(common_base + VIRTIO_COMMON_QUEUE_ENABLE, 1);
        write_mmio_u8(
            common_base + VIRTIO_COMMON_DEVICE_STATUS,
            VIRTIO_STATUS_ACKNOWLEDGE
                | VIRTIO_STATUS_DRIVER
                | VIRTIO_STATUS_FEATURES_OK
                | VIRTIO_STATUS_DRIVER_OK,
        );
        let driver_ok_status = read_mmio_u8(common_base + VIRTIO_COMMON_DEVICE_STATUS);
        let notify_addr = notify_base
            + notify.bar_offset as usize
            + queue_notify_off as usize * notify_multiplier;
        Some(Self {
            notify_addr,
            reset_status,
            features_ok_status,
            driver_ok_status,
        })
    }

    fn accepted_version1(&self) -> bool {
        self.features_ok_status & VIRTIO_STATUS_FEATURES_OK != 0
    }

    fn read_sector(&mut self, sector: u64) -> Option<EarlyBlockReadResult> {
        issue_virtio_block_read(self.notify_addr, sector)
    }

    fn read_sector_bytes(&mut self, sector: u64, dst: &mut [u8]) -> Option<()> {
        let result = issue_virtio_block_read(self.notify_addr, sector)?;
        if result.status != 0 {
            return None;
        }
        let n = dst.len().min(VIRTIO_BLK_SECTOR_SIZE);
        unsafe {
            // SAFETY: `issue_virtio_block_read` already completed the virtqueue
            // DMA transfer and executed an Acquire fence before returning.
            // `early_virtio_blk_data_addr()` points to a 512-byte static buffer
            // disjoint from `dst`.
            core::ptr::copy_nonoverlapping(
                early_virtio_blk_data_addr() as *const u8,
                dst.as_mut_ptr(),
                n,
            );
        }
        Some(())
    }
}

fn reset_virtio_device(common_base: usize) -> u8 {
    write_mmio_u8(common_base + VIRTIO_COMMON_DEVICE_STATUS, 0);
    read_mmio_u8(common_base + VIRTIO_COMMON_DEVICE_STATUS)
}

#[derive(Clone, Copy)]
struct EarlyExt4Meta {
    len: u64,
    is_regular: bool,
    is_dir: bool,
}

struct EarlyExt4FileProbe {
    meta: EarlyExt4Meta,
    app_bytes: Vec<u8>,
    elf_machine: u16,
    first16: [u8; 16],
    elf: EarlyElfProbe,
    load_data: EarlyElfLoadDataProbe,
    interp_path: Option<EarlyInterpPath>,
    interp_bytes: Vec<u8>,
    interp_len: u64,
    interp_elf: EarlyElfProbe,
    interp_load_data: EarlyElfLoadDataProbe,
}

#[derive(Clone, Copy)]
struct EarlyElfProbe {
    entry: u64,
    ph_offset: u64,
    ph_entry_size: u16,
    ph_count: u16,
    load_count: u16,
    max_load_end: u64,
    interp: Option<EarlyInterpPath>,
    loads: [EarlyElfLoad; EARLY_ELF_LOAD_MAX],
    tls: Option<EarlyElfTls>,
}

#[derive(Clone, Copy)]
struct EarlyElfLoad {
    offset: u64,
    vaddr: u64,
    file_size: u64,
    mem_size: u64,
    flags: u32,
}

impl EarlyElfLoad {
    const fn empty() -> Self {
        Self {
            offset: 0,
            vaddr: 0,
            file_size: 0,
            mem_size: 0,
            flags: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct EarlyElfLoadDataProbe {
    load_count: u16,
    file_bytes: u64,
    mem_bytes: u64,
    bss_bytes: u64,
    verified_bytes: u64,
    samples: [EarlyElfLoadSample; EARLY_ELF_LOAD_MAX],
    digests: [u64; EARLY_ELF_LOAD_MAX],
    page_images: [EarlyElfPageImageProbe; EARLY_ELF_LOAD_MAX],
    tail_page_images: [EarlyElfPageImageProbe; EARLY_ELF_LOAD_MAX],
}

#[derive(Clone, Copy)]
struct EarlyElfLoadSample {
    len: usize,
    bytes: [u8; EARLY_ELF_LOAD_SAMPLE_SIZE],
}

impl EarlyElfLoadSample {
    const fn empty() -> Self {
        Self {
            len: 0,
            bytes: [0; EARLY_ELF_LOAD_SAMPLE_SIZE],
        }
    }
}

#[derive(Clone, Copy)]
struct EarlyElfPageImageProbe {
    map_start: u64,
    copy_offset: u64,
    copy_len: u64,
    zero_start: u64,
    zero_len: u64,
    digest: u64,
    sample: EarlyElfLoadSample,
    copied_ok: bool,
    zero_ok: bool,
}

impl EarlyElfPageImageProbe {
    const fn empty() -> Self {
        Self {
            map_start: 0,
            copy_offset: 0,
            copy_len: 0,
            zero_start: 0,
            zero_len: 0,
            digest: 0,
            sample: EarlyElfLoadSample::empty(),
            copied_ok: false,
            zero_ok: false,
        }
    }
}

#[derive(Clone, Copy)]
struct EarlyElfTls {
    vaddr: u64,
    file_size: u64,
    mem_size: u64,
    align: u64,
}

#[derive(Clone, Copy)]
struct EarlyInterpPath {
    bytes: [u8; EARLY_INTERP_PATH_MAX],
    len: usize,
}

impl EarlyInterpPath {
    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

fn probe_ext4_file(block: EarlyVirtioBlockDevice) -> Option<EarlyExt4FileProbe> {
    probe_ext4_file_at(block, MUSL_BASIC_EXIT_PATH)
}

fn probe_ext4_file_at(
    block: EarlyVirtioBlockDevice,
    path: &'static str,
) -> Option<EarlyExt4FileProbe> {
    let fs = Ext4::load(Box::new(EarlyExt4Reader { block })).ok()?;
    let metadata = fs.metadata(path).ok()?;
    let app_bytes = read_ext4_file(&fs, path, metadata.len())?;
    let meta = EarlyExt4Meta {
        len: metadata.len(),
        is_regular: metadata.file_type().is_regular_file(),
        is_dir: metadata.is_dir(),
    };
    if !meta.is_regular || meta.is_dir {
        return None;
    }
    let mut header = [0u8; ELF_HEADER_SIZE];
    fs.read_at(path, 0, &mut header).ok()?;
    let mut first16 = [0u8; 16];
    first16.copy_from_slice(&header[..16]);
    let elf_machine = read_le_u16_from_bytes(&header, ELF_MACHINE_OFFSET)?;
    let elf = probe_elf_path(&fs, path)?;
    let load_data = probe_elf_load_data(&fs, path, &elf)?;
    let interp_path = map_interp_path(elf.interp?)?;
    let interp_metadata = fs.metadata(interp_path.as_bytes()).ok()?;
    if !interp_metadata.file_type().is_regular_file() || interp_metadata.is_dir() {
        return None;
    }
    let interp_bytes = read_ext4_file(&fs, interp_path.as_bytes(), interp_metadata.len())?;
    let interp_elf = probe_elf_path(&fs, interp_path.as_bytes())?;
    let interp_load_data = probe_elf_load_data(&fs, interp_path.as_bytes(), &interp_elf)?;
    Some(EarlyExt4FileProbe {
        meta,
        app_bytes,
        elf_machine,
        first16,
        elf,
        load_data,
        interp_path: Some(interp_path),
        interp_bytes,
        interp_len: interp_metadata.len(),
        interp_elf,
        interp_load_data,
    })
}

fn read_ext4_file<'p, P>(fs: &Ext4, path: P, len: u64) -> Option<Vec<u8>>
where
    P: Copy + TryInto<ext4_view::Path<'p>>,
{
    let len = usize::try_from(len).ok()?;
    let mut bytes = alloc::vec![0u8; len];
    fs.read_at(path, 0, &mut bytes).ok()?;
    Some(bytes)
}

fn boot_stack_top_addr() -> usize {
    extern "C" {
        fn boot_stack_top();
    }
    boot_stack_top as *const () as usize
}

fn copy_user_stack_image_to_memory_set(
    memory_set: &MemorySet,
    stack: &EarlyStackPlan,
    image: &[u8],
) -> bool {
    let Some(mut current) = usize::try_from(stack.ustack_base).ok() else {
        return false;
    };
    let Some(end) = usize::try_from(stack.ustack_top).ok() else {
        return false;
    };
    let base = current;
    while current < end {
        let page_offset = current & (PAGE_SIZE - 1);
        let copy_len = (end - current).min(PAGE_SIZE - page_offset);
        let image_offset = current - base;
        let Some(src) = image.get(image_offset..image_offset + copy_len) else {
            return false;
        };
        let Some(pte) = memory_set.translate(VirtAddr::from(current).floor())
        else {
            return false;
        };
        let dst = &mut pte.ppn().get_bytes_array()[page_offset..page_offset + copy_len];
        dst.copy_from_slice(src);
        current += copy_len;
    }
    true
}

fn read_user_stack_word(memory_set: &MemorySet, addr: u64) -> Option<u64> {
    let bytes = read_user_stack_bytes(memory_set, addr, EARLY_STACK_WORD_SIZE as usize)?;
    Some(u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ]))
}

fn read_user_stack_bytes(memory_set: &MemorySet, addr: u64, len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut copied = 0usize;
    let mut current = usize::try_from(addr).ok()?;
    while copied < len {
        let page_offset = current & (PAGE_SIZE - 1);
        let copy_len = (len - copied).min(PAGE_SIZE - page_offset);
        let pte = memory_set.translate(VirtAddr::from(current).floor())?;
        out.extend_from_slice(&pte.ppn().get_bytes_array()[page_offset..page_offset + copy_len]);
        copied += copy_len;
        current += copy_len;
    }
    Some(out)
}

fn report_user_memory_set_probe(probe: &EarlyExt4FileProbe) {
    let (memory_set, ustack_base, elf_info) =
        MemorySet::from_elf_with_interp(&probe.app_bytes, &probe.interp_bytes);
    let token = memory_set.token();
    let area_count = memory_set.areas.len();
    let mapped = UserMemorySetMapped::new(&memory_set, elf_info);
    let stack_matches = compute_stack_plan(probe)
        .and_then(|stack| usize::try_from(stack.ustack_base).ok())
        == Some(ustack_base);
    let task_probe = report_user_task_memory_probe(probe, memory_set, ustack_base, elf_info);
    platform::console_write_fmt(format_args!(
        "[kernel-la] user memory set probe token={token:#x} areas={area_count} ustack_plan_base={ustack_base:#x} entry={:#x} at_entry={:#x} at_base={:#x} phdr={:#x} phent={} phnum={} heap_bottom={:#x} tls_vaddr={:#x} tls_filesz={:#x} tls_memsz={:#x} tls_align={:#x} tls_base={:#x} mapped={} stack_plan_matches={} task_memory={}\n",
        elf_info.entry,
        elf_info.at_entry,
        elf_info.at_base,
        elf_info.phdr,
        elf_info.phent,
        elf_info.phnum,
        elf_info.heap_bottom,
        elf_info.tls_vaddr,
        elf_info.tls_filesz,
        elf_info.tls_memsz,
        elf_info.tls_align,
        elf_info.tls_base,
        mapped,
        stack_matches,
        task_probe
    ));
}

fn report_user_task_memory_probe(
    probe: &EarlyExt4FileProbe,
    mut memory_set: MemorySet,
    ustack_base: usize,
    elf_info: ElfInfo,
) -> UserTaskMemoryProbe {
    let tid = 0usize;
    let ustack_bottom = ustack_base + tid * (PAGE_SIZE + USER_STACK_SIZE);
    let ustack_top = ustack_bottom + USER_STACK_SIZE;
    let trap_cx_bottom = TRAP_CONTEXT_BASE - tid * PAGE_SIZE;
    let trap_cx_top = trap_cx_bottom + PAGE_SIZE;
    memory_set.insert_framed_area(
        ustack_bottom.into(),
        ustack_top.into(),
        MapPermission::R | MapPermission::W | MapPermission::U,
    );
    memory_set.insert_framed_area(
        trap_cx_bottom.into(),
        trap_cx_top.into(),
        MapPermission::R | MapPermission::W,
    );
    let stack_bottom_mapped = memory_set
        .translate(VirtAddr::from(ustack_bottom).floor())
        .is_some();
    let stack_top_mapped = memory_set
        .translate(VirtAddr::from(ustack_top - 1).floor())
        .is_some();
    let trap_cx_pte = memory_set.translate(VirtAddr::from(trap_cx_bottom).floor());
    let trap_cx_mapped = trap_cx_pte.is_some();
    let stack_plan = compute_stack_plan(probe);
    let stack_image = compute_stack_image_plan(probe);
    let stack_bytes = compute_stack_bytes_plan(probe);
    let mut stack_sp = ustack_top;
    let mut stack_image_written = false;
    let mut stack_argc_ok = false;
    let mut stack_argv0_ok = false;
    let mut stack_auxv_ok = false;
    if let (Some(stack), Some(image), Some(bytes_plan)) = (stack_plan, stack_image, stack_bytes) {
        stack_sp = usize::try_from(stack.sp).unwrap_or(ustack_top);
        let buffer = early_user_stack_bytes_mut();
        buffer.fill(0);
        if write_stack_bytes(buffer, &stack, &image).is_some()
            && copy_user_stack_image_to_memory_set(&memory_set, &stack, buffer)
        {
            stack_image_written = true;
            stack_argc_ok = read_user_stack_word(&memory_set, stack.sp) == Some(stack.argc);
            stack_argv0_ok = read_user_stack_bytes(
                &memory_set,
                stack.argv0,
                EARLY_STACK_ARG0.len(),
            )
            .as_deref()
                == Some(EARLY_STACK_ARG0);
            stack_auxv_ok = read_user_stack_word(
                &memory_set,
                image
                    .at_random_slot
                    .checked_add(EARLY_STACK_WORD_SIZE)
                    .unwrap_or(0),
            ) == Some(stack.random_addr)
                && read_user_stack_word(&memory_set, image.at_null_slot) == Some(EARLY_AT_NULL)
                && read_user_stack_word(
                    &memory_set,
                    image.at_null_slot.checked_add(EARLY_STACK_WORD_SIZE).unwrap_or(0),
                ) == Some(0)
                && bytes_plan.strings_ok
                && bytes_plan.words_ok
                && bytes_plan.random_ok
                && bytes_plan.bounds_ok;
        }
    }
    let mut trap_context_matches = false;
    let kernel_token = crate::mm::kernel_token();
    let kernel_sp = boot_stack_top_addr();
    let trap_handler = trap::trap_handler_addr();
    if let Some(pte) = trap_cx_pte {
        let context = trap_context::TrapContext::app_init_context(
            elf_info.entry,
            stack_sp,
            kernel_token,
            kernel_sp,
            trap_handler,
        );
        *pte.ppn().get_mut::<trap_context::TrapContext>() = context;
        let saved = *pte.ppn().get_mut::<trap_context::TrapContext>();
        trap_context_matches = saved.era == elf_info.entry
            && saved.r[trap_context::USER_SP_REG] == stack_sp
            && saved.prmd == context.prmd
            && saved.kernel_token == kernel_token
            && saved.kernel_sp == kernel_sp
            && saved.trap_handler == trap_handler;
    }
    let user_activation =
        UserActivationProbe::new(&memory_set, elf_info.entry, stack_sp, trap_cx_bottom);
    let areas_before_kernel_map = memory_set.areas.len();
    memory_set.map_kernel_linear_for_probe();
    let kernel_activation =
        UserActivationProbe::new(&memory_set, elf_info.entry, stack_sp, trap_cx_bottom);
    let token_probe = if kernel_activation.can_enable_paging {
        Some(paging::probe_install_restore_token(
            memory_set.token(),
            crate::mm::kernel_token(),
        ))
    } else {
        None
    };
    let paging_probe = if kernel_activation.can_enable_paging {
        Some(paging::probe_user_paging_window(
            memory_set.token(),
            crate::mm::kernel_token(),
            report_user_task_memory_probe as *const () as usize,
            elf_info.entry,
        ))
    } else {
        None
    };
    UserTaskMemoryProbe {
        areas: memory_set.areas.len(),
        areas_before_kernel_map,
        ustack_bottom,
        ustack_top,
        trap_cx_bottom,
        stack_bottom_mapped,
        stack_top_mapped,
        trap_cx_mapped,
        stack_image_written,
        stack_argc_ok,
        stack_argv0_ok,
        stack_auxv_ok,
        trap_context_matches,
        user_activation,
        kernel_activation,
        token_probe,
        paging_probe,
        kernel_token,
        kernel_sp,
        trap_handler,
    }
}

fn probe_elf_path<'p, P>(fs: &Ext4, path: P) -> Option<EarlyElfProbe>
where
    P: Copy + TryInto<ext4_view::Path<'p>>,
{
    let mut header = [0u8; ELF_HEADER_SIZE];
    fs.read_at(path, 0, &mut header).ok()?;
    if header[0..4] != ELF_MAGIC
        || header[4] != ELF_CLASS_64
        || header[5] != ELF_DATA_LSB
        || read_le_u16_from_bytes(&header, ELF_MACHINE_OFFSET)? != ELF_MACHINE_LOONGARCH
    {
        return None;
    }
    let entry = read_le_u64_from_bytes(&header, ELF_ENTRY_OFFSET)?;
    let phoff = read_le_u64_from_bytes(&header, ELF_PHOFF_OFFSET)?;
    let ph_entry_size = read_le_u16_from_bytes(&header, ELF_PHENTSIZE_OFFSET)?;
    let phentsize = ph_entry_size as usize;
    let ph_count = read_le_u16_from_bytes(&header, ELF_PHNUM_OFFSET)?;
    if phentsize < ELF_PHDR_SIZE || ph_count == 0 {
        return None;
    }
    let phdr_len = phentsize.checked_mul(ph_count as usize)?;
    let mut phdrs = alloc::vec![0u8; phdr_len];
    fs.read_at(path, phoff, &mut phdrs).ok()?;
    let mut load_count = 0u16;
    let mut max_load_end = 0u64;
    let mut interp = None;
    let mut loads = [EarlyElfLoad::empty(); EARLY_ELF_LOAD_MAX];
    let mut tls = None;
    for index in 0..ph_count as usize {
        let start = index.checked_mul(phentsize)?;
        let ph = phdrs.get(start..start.checked_add(ELF_PHDR_SIZE)?)?;
        match read_le_u32_from_bytes(ph, ELF_PHDR_TYPE_OFFSET)? {
            ELF_PT_LOAD => {
                let load = EarlyElfLoad {
                    offset: read_le_u64_from_bytes(ph, ELF_PHDR_OFFSET_OFFSET)?,
                    vaddr: read_le_u64_from_bytes(ph, ELF_PHDR_VADDR_OFFSET)?,
                    file_size: read_le_u64_from_bytes(ph, ELF_PHDR_FILESZ_OFFSET)?,
                    mem_size: read_le_u64_from_bytes(ph, ELF_PHDR_MEMSZ_OFFSET)?,
                    flags: read_le_u32_from_bytes(ph, ELF_PHDR_FLAGS_OFFSET)?,
                };
                if usize::from(load_count) < EARLY_ELF_LOAD_MAX {
                    loads[usize::from(load_count)] = load;
                }
                load_count = load_count.checked_add(1)?;
                let end = load.vaddr.checked_add(load.mem_size)?;
                max_load_end = max_load_end.max(end);
            }
            ELF_PT_INTERP => {
                let interp_offset = read_le_u64_from_bytes(ph, ELF_PHDR_OFFSET_OFFSET)?;
                let interp_len =
                    usize::try_from(read_le_u64_from_bytes(ph, ELF_PHDR_FILESZ_OFFSET)?).ok()?;
                if interp_len == 0 || interp_len > EARLY_INTERP_PATH_MAX {
                    return None;
                }
                let mut bytes = [0u8; EARLY_INTERP_PATH_MAX];
                fs.read_at(path, interp_offset, &mut bytes[..interp_len])
                    .ok()?;
                interp = Some(read_interp_path(&bytes[..interp_len])?);
            }
            ELF_PT_TLS => {
                tls = Some(EarlyElfTls {
                    vaddr: read_le_u64_from_bytes(ph, ELF_PHDR_VADDR_OFFSET)?,
                    file_size: read_le_u64_from_bytes(ph, ELF_PHDR_FILESZ_OFFSET)?,
                    mem_size: read_le_u64_from_bytes(ph, ELF_PHDR_MEMSZ_OFFSET)?,
                    align: read_le_u64_from_bytes(ph, ELF_PHDR_ALIGN_OFFSET)?,
                });
            }
            _ => {}
        }
    }
    Some(EarlyElfProbe {
        entry,
        ph_offset: phoff,
        ph_entry_size,
        ph_count,
        load_count,
        max_load_end,
        interp,
        loads,
        tls,
    })
}

fn probe_elf_load_data<'p, P>(
    fs: &Ext4,
    path: P,
    elf: &EarlyElfProbe,
) -> Option<EarlyElfLoadDataProbe>
where
    P: Copy + TryInto<ext4_view::Path<'p>>,
{
    let mut file_bytes = 0u64;
    let mut mem_bytes = 0u64;
    let mut bss_bytes = 0u64;
    let mut verified_bytes = 0u64;
    let mut samples = [EarlyElfLoadSample::empty(); EARLY_ELF_LOAD_MAX];
    let mut digests = [0u64; EARLY_ELF_LOAD_MAX];
    let mut page_images = [EarlyElfPageImageProbe::empty(); EARLY_ELF_LOAD_MAX];
    let mut tail_page_images = [EarlyElfPageImageProbe::empty(); EARLY_ELF_LOAD_MAX];
    let mut verify_buf = [0u8; EARLY_ELF_LOAD_VERIFY_CHUNK];
    let visible_count = usize::from(elf.load_count).min(EARLY_ELF_LOAD_MAX);
    for (index, load) in elf.loads.iter().take(visible_count).enumerate() {
        if load.mem_size < load.file_size {
            return None;
        }
        file_bytes = file_bytes.checked_add(load.file_size)?;
        mem_bytes = mem_bytes.checked_add(load.mem_size)?;
        bss_bytes = bss_bytes.checked_add(load.mem_size.checked_sub(load.file_size)?)?;
        let sample_len = usize::try_from(load.file_size)
            .ok()
            .map(|len| len.min(EARLY_ELF_LOAD_SAMPLE_SIZE))
            .unwrap_or(EARLY_ELF_LOAD_SAMPLE_SIZE);
        if sample_len != 0 {
            let mut sample = EarlyElfLoadSample::empty();
            fs.read_at(path, load.offset, &mut sample.bytes[..sample_len])
                .ok()?;
            sample.len = sample_len;
            samples[index] = sample;
        }
        page_images[index] = probe_elf_first_page_image(fs, path, load)?;
        tail_page_images[index] = probe_elf_tail_page_image(fs, path, load)?;
        let mut digest = EARLY_ELF_LOAD_DIGEST_OFFSET;
        let mut remaining = load.file_size;
        let mut offset = load.offset;
        while remaining != 0 {
            let chunk_len = usize::try_from(remaining)
                .ok()
                .map(|len| len.min(EARLY_ELF_LOAD_VERIFY_CHUNK))
                .unwrap_or(EARLY_ELF_LOAD_VERIFY_CHUNK);
            fs.read_at(path, offset, &mut verify_buf[..chunk_len])
                .ok()?;
            for byte in verify_buf.iter().take(chunk_len) {
                digest ^= u64::from(*byte);
                digest = digest.wrapping_mul(EARLY_ELF_LOAD_DIGEST_PRIME);
            }
            let chunk_len_u64 = chunk_len as u64;
            remaining = remaining.checked_sub(chunk_len_u64)?;
            offset = offset.checked_add(chunk_len_u64)?;
            verified_bytes = verified_bytes.checked_add(chunk_len_u64)?;
        }
        digests[index] = digest;
    }
    Some(EarlyElfLoadDataProbe {
        load_count: elf.load_count,
        file_bytes,
        mem_bytes,
        bss_bytes,
        verified_bytes,
        samples,
        digests,
        page_images,
        tail_page_images,
    })
}

fn probe_elf_first_page_image<'p, P>(
    fs: &Ext4,
    path: P,
    load: &EarlyElfLoad,
) -> Option<EarlyElfPageImageProbe>
where
    P: Copy + TryInto<ext4_view::Path<'p>>,
{
    probe_elf_page_image(fs, path, load, align_down(load.vaddr, EARLY_USER_PAGE_SIZE))
}

fn probe_elf_tail_page_image<'p, P>(
    fs: &Ext4,
    path: P,
    load: &EarlyElfLoad,
) -> Option<EarlyElfPageImageProbe>
where
    P: Copy + TryInto<ext4_view::Path<'p>>,
{
    let mem_end = load.vaddr.checked_add(load.mem_size)?;
    let last_byte = mem_end.checked_sub(1)?;
    probe_elf_page_image(fs, path, load, align_down(last_byte, EARLY_USER_PAGE_SIZE))
}

fn probe_elf_page_image<'p, P>(
    fs: &Ext4,
    path: P,
    load: &EarlyElfLoad,
    map_start: u64,
) -> Option<EarlyElfPageImageProbe>
where
    P: Copy + TryInto<ext4_view::Path<'p>>,
{
    let file_end = load.vaddr.checked_add(load.file_size)?;
    let mem_end = load.vaddr.checked_add(load.mem_size)?;
    if load.mem_size == 0 || mem_end < file_end {
        return None;
    }
    let page_end = map_start.checked_add(EARLY_USER_PAGE_SIZE)?;
    let copy_start = load.vaddr.max(map_start);
    let copy_end = file_end.min(page_end);
    let copy_len = copy_end.saturating_sub(copy_start);
    let copy_offset = copy_start.checked_sub(map_start)?;
    let zero_start = file_end.max(map_start);
    let zero_end = mem_end.min(page_end);
    let zero_len = zero_end.saturating_sub(zero_start);
    let page = early_user_page_bytes_mut();
    page.fill(0);
    let copy_len_usize = usize::try_from(copy_len).ok()?;
    let copy_offset_usize = usize::try_from(copy_offset).ok()?;
    let mut file_offset = 0;
    if copy_len_usize != 0 {
        file_offset = load
            .offset
            .checked_add(copy_start.checked_sub(load.vaddr)?)?;
        fs.read_at(
            path,
            file_offset,
            page.get_mut(copy_offset_usize..copy_offset_usize.checked_add(copy_len_usize)?)?,
        )
        .ok()?;
    }
    let mut sample = EarlyElfLoadSample::empty();
    let sample_len = copy_len_usize.min(EARLY_ELF_LOAD_SAMPLE_SIZE);
    if sample_len != 0 {
        sample.bytes[..sample_len]
            .copy_from_slice(page.get(copy_offset_usize..copy_offset_usize + sample_len)?);
        sample.len = sample_len;
    }
    let mut digest = EARLY_ELF_LOAD_DIGEST_OFFSET;
    for byte in page.iter() {
        digest ^= u64::from(*byte);
        digest = digest.wrapping_mul(EARLY_ELF_LOAD_DIGEST_PRIME);
    }
    let copied_ok = if copy_len_usize == 0 {
        true
    } else {
        let mut expected = [0u8; EARLY_USER_PAGE_SIZE as usize];
        fs.read_at(path, file_offset, &mut expected[..copy_len_usize])
            .ok()?;
        page.get(copy_offset_usize..copy_offset_usize.checked_add(copy_len_usize)?)?
            == &expected[..copy_len_usize]
    };
    let zero_ok = if zero_len == 0 {
        true
    } else {
        let zero_offset = usize::try_from(zero_start.checked_sub(map_start)?).ok()?;
        let zero_len = usize::try_from(zero_len).ok()?;
        page.get(zero_offset..zero_offset.checked_add(zero_len)?)?
            .iter()
            .all(|byte| *byte == 0)
    };
    Some(EarlyElfPageImageProbe {
        map_start,
        copy_offset,
        copy_len,
        zero_start,
        zero_len,
        digest,
        sample,
        copied_ok,
        zero_ok,
    })
}

fn early_user_page_bytes_mut() -> &'static mut [u8] {
    unsafe {
        // SAFETY: This static page image is private to the single-core
        // LoongArch64 early ELF probe. It is cleared and rebuilt
        // synchronously for one segment page at a time.
        core::slice::from_raw_parts_mut(
            core::ptr::addr_of_mut!(EARLY_USER_PAGE_BYTES.0) as *mut u8,
            EARLY_USER_PAGE_SIZE as usize,
        )
    }
}

fn read_interp_path(bytes: &[u8]) -> Option<EarlyInterpPath> {
    let len = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    if len == 0 || len > EARLY_INTERP_PATH_MAX {
        return None;
    }
    let mut out = EarlyInterpPath {
        bytes: [0; EARLY_INTERP_PATH_MAX],
        len,
    };
    out.bytes[..len].copy_from_slice(&bytes[..len]);
    Some(out)
}

fn map_interp_path(path: EarlyInterpPath) -> Option<EarlyInterpPath> {
    let src = path.as_bytes();
    if let Some(name) = src.strip_prefix(LIB64_PREFIX) {
        if name == LOONGARCH_LD_NAME {
            return interp_path_from_bytes(MUSL_LIBC_PATH);
        }
        return prefixed_interp_path(MUSL_LIB_PREFIX, name);
    }
    if let Some(name) = src.strip_prefix(LIB_PREFIX) {
        if name == LOONGARCH_LD_NAME {
            return interp_path_from_bytes(MUSL_LIBC_PATH);
        }
        return prefixed_interp_path(MUSL_LIB_PREFIX, name);
    }
    Some(path)
}

fn interp_path_from_bytes(bytes: &[u8]) -> Option<EarlyInterpPath> {
    if bytes.is_empty() || bytes.len() > EARLY_INTERP_PATH_MAX {
        return None;
    }
    let mut out = EarlyInterpPath {
        bytes: [0; EARLY_INTERP_PATH_MAX],
        len: bytes.len(),
    };
    out.bytes[..bytes.len()].copy_from_slice(bytes);
    Some(out)
}

fn prefixed_interp_path(prefix: &[u8], name: &[u8]) -> Option<EarlyInterpPath> {
    let len = prefix.len().checked_add(name.len())?;
    if len == 0 || len > EARLY_INTERP_PATH_MAX {
        return None;
    }
    let mut out = EarlyInterpPath {
        bytes: [0; EARLY_INTERP_PATH_MAX],
        len,
    };
    out.bytes[..prefix.len()].copy_from_slice(prefix);
    out.bytes[prefix.len()..len].copy_from_slice(name);
    Some(out)
}

fn align_down(value: u64, align: u64) -> u64 {
    value / align * align
}

fn align_up(value: u64, align: u64) -> Option<u64> {
    value
        .checked_add(align.checked_sub(1)?)?
        .checked_div(align)?
        .checked_mul(align)
}

#[derive(Debug)]
struct EarlyExt4IoError;

impl core::fmt::Display for EarlyExt4IoError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("early ext4 io error")
    }
}

impl IoError for EarlyExt4IoError {}

struct EarlyExt4Reader {
    block: EarlyVirtioBlockDevice,
}

impl Ext4Read for EarlyExt4Reader {
    fn read(&mut self, start_byte: u64, dst: &mut [u8]) -> Result<(), Box<dyn IoError>> {
        let mut pos = 0usize;
        while pos < dst.len() {
            let abs = start_byte
                .checked_add(pos as u64)
                .ok_or_else(|| Box::new(EarlyExt4IoError) as Box<dyn IoError>)?;
            let sector = abs / VIRTIO_BLK_SECTOR_SIZE as u64;
            let sector_off = (abs % VIRTIO_BLK_SECTOR_SIZE as u64) as usize;
            let mut sector_buf = [0u8; VIRTIO_BLK_SECTOR_SIZE];
            self.block
                .read_sector_bytes(sector, &mut sector_buf)
                .ok_or_else(|| Box::new(EarlyExt4IoError) as Box<dyn IoError>)?;
            let n = (dst.len() - pos).min(VIRTIO_BLK_SECTOR_SIZE - sector_off);
            dst[pos..pos + n].copy_from_slice(&sector_buf[sector_off..sector_off + n]);
            pos += n;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct EarlyBlockReadResult {
    used_id: u32,
    used_len: u32,
    status: u8,
    ext4_magic: u16,
    elf_machine: u16,
    first16: [u8; 16],
}

fn issue_virtio_block_read(notify_addr: usize, sector: u64) -> Option<EarlyBlockReadResult> {
    clear_early_virtio_request();
    let header_addr = early_virtio_blk_header_addr();
    let data_addr = early_virtio_blk_data_addr();
    let status_addr = early_virtio_blk_status_addr();
    write_le_u32(header_addr, VIRTIO_BLK_T_IN);
    write_le_u32(header_addr + 4, 0);
    write_le_u64(header_addr + 8, sector);
    write_virtq_desc(0, header_addr as u64, 16, VIRTQ_DESC_F_NEXT, 1);
    write_virtq_desc(
        1,
        data_addr as u64,
        VIRTIO_BLK_SECTOR_SIZE as u32,
        VIRTQ_DESC_F_NEXT | VIRTQ_DESC_F_WRITE,
        2,
    );
    write_virtq_desc(2, status_addr as u64, 1, VIRTQ_DESC_F_WRITE, 0);
    let avail_idx = next_early_virtq_avail_idx();
    let next_used_idx = avail_idx.wrapping_add(1);
    let ring_offset = 4 + (usize::from(avail_idx % EARLY_VIRTQ_SIZE)) * 2;
    write_le_u16(early_virtq_avail_addr() + ring_offset, 0);
    fence(Ordering::Release);
    write_le_u16(early_virtq_avail_addr() + 2, next_used_idx);
    fence(Ordering::Release);
    write_mmio_u16(notify_addr, 0);
    for _ in 0..EARLY_VIRTQ_POLL_LIMIT {
        fence(Ordering::Acquire);
        if read_le_u16(early_virtq_used_addr() + 2) == next_used_idx {
            let used_ring_index = usize::from(avail_idx % EARLY_VIRTQ_SIZE);
            let used_elem = early_virtq_used_addr() + 4 + used_ring_index * 8;
            let used_id = read_le_u32(used_elem);
            let used_len = read_le_u32(used_elem + 4);
            let status = read_mmio_u8(status_addr);
            let mut first16 = [0u8; 16];
            for (index, byte) in first16.iter_mut().enumerate() {
                *byte = read_mmio_u8(data_addr + index);
            }
            let ext4_magic = read_le_u16(data_addr + EXT4_SUPERBLOCK_MAGIC_OFFSET_IN_SECTOR);
            let elf_machine = read_le_u16(data_addr + ELF_MACHINE_OFFSET);
            return Some(EarlyBlockReadResult {
                used_id,
                used_len,
                status,
                ext4_magic,
                elf_machine,
                first16,
            });
        }
    }
    None
}

struct ElfMagic([u8; 16]);

impl core::fmt::Display for ElfMagic {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if self.0[0] == 0x7f && self.0[1] == b'E' && self.0[2] == b'L' && self.0[3] == b'F' {
            f.write_str("true")
        } else {
            f.write_str("false")
        }
    }
}

struct InterpPath(Option<EarlyInterpPath>);

impl core::fmt::Display for InterpPath {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Some(path) = self.0 else {
            return f.write_str("none");
        };
        for byte in path.bytes.iter().take(path.len) {
            f.write_str(core::str::from_utf8(core::slice::from_ref(byte)).unwrap_or("?"))?;
        }
        Ok(())
    }
}

struct ElfLoads<'a>(&'a EarlyElfProbe);

impl core::fmt::Display for ElfLoads<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("[")?;
        let visible_count = usize::from(self.0.load_count).min(EARLY_ELF_LOAD_MAX);
        for (index, load) in self.0.loads.iter().take(visible_count).enumerate() {
            if index != 0 {
                f.write_str(";")?;
            }
            write!(
                f,
                "#{index}:off={:#x},va={:#x},filesz={:#x},memsz={:#x},flags={}",
                load.offset,
                load.vaddr,
                load.file_size,
                load.mem_size,
                ElfFlags(load.flags)
            )?;
        }
        if usize::from(self.0.load_count) > EARLY_ELF_LOAD_MAX {
            write!(
                f,
                ";truncated={}",
                self.0.load_count - EARLY_ELF_LOAD_MAX as u16
            )?;
        }
        f.write_str("]")
    }
}

struct ElfFlags(u32);

impl core::fmt::Display for ElfFlags {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let read = if self.0 & ELF_PF_R != 0 { "r" } else { "-" };
        let write = if self.0 & ELF_PF_W != 0 { "w" } else { "-" };
        let exec = if self.0 & ELF_PF_X != 0 { "x" } else { "-" };
        write!(f, "{read}{write}{exec}")
    }
}

struct ElfTls(Option<EarlyElfTls>);

impl core::fmt::Display for ElfTls {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Some(tls) = self.0 else {
            return f.write_str("none");
        };
        write!(
            f,
            "vaddr={:#x},filesz={:#x},memsz={:#x},align={:#x}",
            tls.vaddr, tls.file_size, tls.mem_size, tls.align
        )
    }
}

struct ElfLoadData<'a>(&'a EarlyElfLoadDataProbe);

impl core::fmt::Display for ElfLoadData<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "loads={},file={:#x},mem={:#x},bss={:#x},verified={:#x},samples=[",
            self.0.load_count,
            self.0.file_bytes,
            self.0.mem_bytes,
            self.0.bss_bytes,
            self.0.verified_bytes
        )?;
        let visible_count = usize::from(self.0.load_count).min(EARLY_ELF_LOAD_MAX);
        for (index, sample) in self.0.samples.iter().take(visible_count).enumerate() {
            if index != 0 {
                f.write_str(";")?;
            }
            write!(f, "#{index}:")?;
            for byte in sample.bytes.iter().take(sample.len) {
                write!(f, "{byte:02x}")?;
            }
            write!(f, ",digest={:#x}", self.0.digests[index])?;
        }
        if usize::from(self.0.load_count) > EARLY_ELF_LOAD_MAX {
            write!(
                f,
                ";truncated={}",
                self.0.load_count - EARLY_ELF_LOAD_MAX as u16
            )?;
        }
        f.write_str("],page_images=")?;
        write_page_image_list(f, &self.0.page_images, visible_count)?;
        f.write_str(",tail_page_images=")?;
        write_page_image_list(f, &self.0.tail_page_images, visible_count)
    }
}

fn write_page_image_list(
    f: &mut core::fmt::Formatter<'_>,
    images: &[EarlyElfPageImageProbe; EARLY_ELF_LOAD_MAX],
    visible_count: usize,
) -> core::fmt::Result {
    f.write_str("[")?;
    for (index, image) in images.iter().take(visible_count).enumerate() {
        if index != 0 {
            f.write_str(";")?;
        }
        write!(
            f,
            "#{index}:map={:#x},copy_off={:#x},copy={:#x},zero={:#x}+{:#x},digest={:#x},sample=",
            image.map_start,
            image.copy_offset,
            image.copy_len,
            image.zero_start,
            image.zero_len,
            image.digest
        )?;
        write_sample(f, &image.sample.bytes[..image.sample.len])?;
        write!(f, ",copied={},zero={}", image.copied_ok, image.zero_ok)?;
    }
    f.write_str("]")
}

struct ElfLoadPages<'a> {
    elf: &'a EarlyElfProbe,
    load_bias: u64,
}

struct ElfLoadPtes<'a> {
    elf: &'a EarlyElfProbe,
    load_bias: u64,
}

impl core::fmt::Display for ElfLoadPages<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("[")?;
        let visible_count = usize::from(self.elf.load_count).min(EARLY_ELF_LOAD_MAX);
        for (index, load) in self.elf.loads.iter().take(visible_count).enumerate() {
            if index != 0 {
                f.write_str(";")?;
            }
            let Some(vaddr) = load.vaddr.checked_add(self.load_bias) else {
                return f.write_str("overflow");
            };
            let Some(file_end) = vaddr.checked_add(load.file_size) else {
                return f.write_str("overflow");
            };
            let Some(mem_end) = vaddr.checked_add(load.mem_size) else {
                return f.write_str("overflow");
            };
            if mem_end < file_end {
                return f.write_str("invalid");
            }
            let map_start = align_down(vaddr, EARLY_USER_PAGE_SIZE);
            let Some(map_end) = align_up(mem_end, EARLY_USER_PAGE_SIZE) else {
                return f.write_str("overflow");
            };
            let page_count = (map_end - map_start) / EARLY_USER_PAGE_SIZE;
            let copy_offset = vaddr - map_start;
            let zero_start = file_end;
            let zero_len = mem_end - file_end;
            write!(
                f,
                "#{index}:map={:#x}..{:#x},pages={},copy_off={:#x},copy={:#x},zero={:#x}+{:#x},perm={}U",
                map_start,
                map_end,
                page_count,
                copy_offset,
                load.file_size,
                zero_start,
                zero_len,
                ElfFlags(load.flags)
            )?;
        }
        if usize::from(self.elf.load_count) > EARLY_ELF_LOAD_MAX {
            write!(
                f,
                ";truncated={}",
                self.elf.load_count - EARLY_ELF_LOAD_MAX as u16
            )?;
        }
        f.write_str("]")
    }
}

impl core::fmt::Display for ElfLoadPtes<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("[")?;
        let visible_count = usize::from(self.elf.load_count).min(EARLY_ELF_LOAD_MAX);
        for (index, load) in self.elf.loads.iter().take(visible_count).enumerate() {
            if index != 0 {
                f.write_str(";")?;
            }
            let Some(vaddr) = load.vaddr.checked_add(self.load_bias) else {
                return f.write_str("overflow");
            };
            let map_start = align_down(vaddr, EARLY_USER_PAGE_SIZE);
            let Some(sample_ppn) = usize::try_from(map_start >> paging::PAGE_SIZE_BITS).ok() else {
                return f.write_str("overflow");
            };
            let flags = elf_load_generic_flags(load.flags);
            let pte = paging::pte_bits(sample_ppn, flags);
            write!(
                f,
                "#{index}:flags={:#04x},pte={:#x},roundtrip={:#04x}",
                flags,
                pte,
                paging::pte_flags(pte)
            )?;
        }
        if usize::from(self.elf.load_count) > EARLY_ELF_LOAD_MAX {
            write!(
                f,
                ";truncated={}",
                self.elf.load_count - EARLY_ELF_LOAD_MAX as u16
            )?;
        }
        f.write_str("]")
    }
}

struct ElfLoadPlan<'a> {
    elf: &'a EarlyElfProbe,
    load_bias: u64,
    entry_bias: u64,
}

struct ElfCombinedPlan<'a>(&'a EarlyExt4FileProbe);

struct ElfStackPlan<'a>(&'a EarlyExt4FileProbe);

struct ElfStackImagePlan<'a>(&'a EarlyExt4FileProbe);

struct ElfStackBytesPlan<'a>(&'a EarlyExt4FileProbe);

struct ElfTrapContextPlan<'a>(&'a EarlyExt4FileProbe);

struct ElfLayoutCheck<'a>(&'a EarlyExt4FileProbe);

struct UserMemorySetMapped {
    entry: bool,
    at_entry: bool,
    at_base: bool,
    phdr: bool,
}

struct UserTaskMemoryProbe {
    areas: usize,
    areas_before_kernel_map: usize,
    ustack_bottom: usize,
    ustack_top: usize,
    trap_cx_bottom: usize,
    stack_bottom_mapped: bool,
    stack_top_mapped: bool,
    trap_cx_mapped: bool,
    stack_image_written: bool,
    stack_argc_ok: bool,
    stack_argv0_ok: bool,
    stack_auxv_ok: bool,
    trap_context_matches: bool,
    user_activation: UserActivationProbe,
    kernel_activation: UserActivationProbe,
    token_probe: Option<paging::TokenInstallProbe>,
    paging_probe: Option<paging::UserPagingProbe>,
    kernel_token: usize,
    kernel_sp: usize,
    trap_handler: usize,
}

struct UserActivationProbe {
    token_root: usize,
    trampoline_mapped: bool,
    entry_mapped: bool,
    stack_sp_mapped: bool,
    trap_cx_mapped: bool,
    kernel_mapped: bool,
    uart_page_mapped: bool,
    uart_dmw_reachable: bool,
    probe_code_mapped: bool,
    can_install_token: bool,
    can_enable_paging: bool,
}

impl UserMemorySetMapped {
    fn new(memory_set: &MemorySet, elf_info: ElfInfo) -> Self {
        Self {
            entry: Self::is_mapped(memory_set, elf_info.entry),
            at_entry: Self::is_mapped(memory_set, elf_info.at_entry),
            at_base: elf_info.at_base != 0 && Self::is_mapped(memory_set, elf_info.at_base),
            phdr: Self::is_mapped(memory_set, elf_info.phdr),
        }
    }

    fn is_mapped(memory_set: &MemorySet, va: usize) -> bool {
        memory_set
            .translate(VirtAddr::from(va).floor())
            .is_some()
    }
}

impl UserActivationProbe {
    fn new(memory_set: &MemorySet, entry: usize, stack_sp: usize, trap_cx_bottom: usize) -> Self {
        let trampoline_mapped = UserMemorySetMapped::is_mapped(memory_set, TRAMPOLINE);
        let entry_mapped = UserMemorySetMapped::is_mapped(memory_set, entry);
        let stack_sp_mapped = stack_sp != 0 && UserMemorySetMapped::is_mapped(memory_set, stack_sp);
        let trap_cx_mapped = UserMemorySetMapped::is_mapped(memory_set, trap_cx_bottom);
        let kernel_mapped = UserMemorySetMapped::is_mapped(memory_set, platform::KERNEL_BASE);
        let uart_page_mapped = UserMemorySetMapped::is_mapped(memory_set, platform::UART_BASE);
        let uart_dmw_reachable = true;
        let probe_code_mapped = UserMemorySetMapped::is_mapped(
            memory_set,
            report_user_task_memory_probe as *const () as usize,
        );
        let can_install_token = trampoline_mapped && entry_mapped && stack_sp_mapped;
        let can_enable_paging =
            can_install_token && kernel_mapped && uart_dmw_reachable && probe_code_mapped;
        Self {
            token_root: paging::token_ppn(memory_set.token()) << paging::PAGE_SIZE_BITS,
            trampoline_mapped,
            entry_mapped,
            stack_sp_mapped,
            trap_cx_mapped,
            kernel_mapped,
            uart_page_mapped,
            uart_dmw_reachable,
            probe_code_mapped,
            can_install_token,
            can_enable_paging,
        }
    }
}

struct EarlyStackPlan {
    ustack_base: u64,
    ustack_top: u64,
    string_start: u64,
    random_addr: u64,
    auxv_start: u64,
    sp: u64,
    argc: u64,
    envc: u64,
    argv0: u64,
    env0: u64,
    aux_phdr: u64,
    aux_phent: u64,
    aux_phnum: u64,
    aux_pagesz: u64,
    aux_base: u64,
    aux_entry: u64,
    aux_random: u64,
    tp: u64,
}

struct EarlyLayoutCheck {
    ok: bool,
    entry_in_interp: bool,
    at_entry_in_app: bool,
    phdr_in_app: bool,
    stack_ok: bool,
    stack_image_ok: bool,
    stack_bytes_ok: bool,
    trap_context_ok: bool,
    data_verified: bool,
    pte_roundtrip: bool,
    app_pages: u64,
    interp_pages: u64,
}

struct EarlyStackImagePlan {
    word_count: u64,
    argc_addr: u64,
    argv_base: u64,
    argv_null: u64,
    envp_base: u64,
    envp_null: u64,
    auxv_start: u64,
    auxv_end: u64,
    at_random_slot: u64,
    at_null_slot: u64,
    words_end: u64,
    aux_keys: [u64; EARLY_AUXV_PAIR_COUNT as usize],
    argc_ok: bool,
    argv_ok: bool,
    envp_ok: bool,
    auxv_ok: bool,
    random_ok: bool,
    alignment_ok: bool,
}

struct EarlyStackBytesPlan {
    written_bytes: u64,
    digest: u64,
    argc_value: u64,
    argv0_value: u64,
    env0_value: u64,
    at_random_value: u64,
    at_null_key: u64,
    argv0_sample: [u8; EARLY_ELF_LOAD_SAMPLE_SIZE],
    argv0_sample_len: usize,
    env0_sample: [u8; EARLY_ELF_LOAD_SAMPLE_SIZE],
    env0_sample_len: usize,
    strings_ok: bool,
    words_ok: bool,
    random_ok: bool,
    bounds_ok: bool,
}

struct EarlyTrapContextPlan {
    pc: usize,
    sp: usize,
    tp: usize,
    prmd: usize,
    sp_reg: usize,
    tp_reg: usize,
    kernel_token: usize,
    kernel_sp: usize,
    trap_handler: usize,
    entry_ok: bool,
    sp_ok: bool,
    tp_ok: bool,
    kernel_meta_ok: bool,
    return_zero: bool,
}

impl core::fmt::Display for ElfStackPlan<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Some(plan) = compute_stack_plan(self.0) else {
            return f.write_str("unavailable");
        };
        write!(
            f,
            "ustack={:#x}..{:#x},sp={:#x},argc={},envc={},argv0={:#x},env0={:#x},strings={:#x}..{:#x},random={:#x},auxv={:#x},aux={{{}:{:#x},{}:{},{}:{},{}:{},{}:{:#x},{}:{:#x},{}:{:#x}}},tp={:#x}",
            plan.ustack_base,
            plan.ustack_top,
            plan.sp,
            plan.argc,
            plan.envc,
            plan.argv0,
            plan.env0,
            plan.string_start,
            plan.ustack_top,
            plan.random_addr,
            plan.auxv_start,
            EARLY_AT_PHDR,
            plan.aux_phdr,
            EARLY_AT_PHENT,
            plan.aux_phent,
            EARLY_AT_PHNUM,
            plan.aux_phnum,
            EARLY_AT_PAGESZ,
            plan.aux_pagesz,
            EARLY_AT_BASE,
            plan.aux_base,
            EARLY_AT_ENTRY,
            plan.aux_entry,
            EARLY_AT_RANDOM,
            plan.aux_random,
            plan.tp
        )
    }
}

impl core::fmt::Display for ElfStackImagePlan<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Some(plan) = compute_stack_image_plan(self.0) else {
            return f.write_str("unavailable");
        };
        write!(
            f,
            "words={},argc@{:#x},argv={:#x}..{:#x},envp={:#x}..{:#x},auxv={:#x}..{:#x},aux_keys={:?},at_random@{:#x},at_null@{:#x},end={:#x},checks=argc:{},argv:{},envp:{},auxv:{},random:{},align:{}",
            plan.word_count,
            plan.argc_addr,
            plan.argv_base,
            plan.argv_null,
            plan.envp_base,
            plan.envp_null,
            plan.auxv_start,
            plan.auxv_end,
            plan.aux_keys,
            plan.at_random_slot,
            plan.at_null_slot,
            plan.words_end,
            plan.argc_ok,
            plan.argv_ok,
            plan.envp_ok,
            plan.auxv_ok,
            plan.random_ok,
            plan.alignment_ok
        )
    }
}

impl core::fmt::Display for ElfStackBytesPlan<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Some(plan) = compute_stack_bytes_plan(self.0) else {
            return f.write_str("unavailable");
        };
        write!(
            f,
            "written={:#x},digest={:#x},argc={},argv0={:#x},env0={:#x},at_random={:#x},at_null={},argv0_sample=",
            plan.written_bytes,
            plan.digest,
            plan.argc_value,
            plan.argv0_value,
            plan.env0_value,
            plan.at_random_value,
            plan.at_null_key
        )?;
        write_sample(f, &plan.argv0_sample[..plan.argv0_sample_len])?;
        f.write_str(",env0_sample=")?;
        write_sample(f, &plan.env0_sample[..plan.env0_sample_len])?;
        write!(
            f,
            ",checks=strings:{},words:{},random:{},bounds:{}",
            plan.strings_ok, plan.words_ok, plan.random_ok, plan.bounds_ok
        )
    }
}

impl core::fmt::Display for ElfLayoutCheck<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Some(check) = compute_layout_check(self.0) else {
            return f.write_str("unavailable");
        };
        write!(
            f,
            "ok={},entry_interp={},at_entry_app={},phdr_app={},stack={},stack_image={},stack_bytes={},trap_context={},data_verified={},pte_roundtrip={},app_pages={},interp_pages={}",
            check.ok,
            check.entry_in_interp,
            check.at_entry_in_app,
            check.phdr_in_app,
            check.stack_ok,
            check.stack_image_ok,
            check.stack_bytes_ok,
            check.trap_context_ok,
            check.data_verified,
            check.pte_roundtrip,
            check.app_pages,
            check.interp_pages
        )
    }
}

impl core::fmt::Display for UserMemorySetMapped {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "entry={},at_entry={},at_base={},phdr={}",
            self.entry, self.at_entry, self.at_base, self.phdr
        )
    }
}

impl core::fmt::Display for UserTaskMemoryProbe {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "areas={}=>{},ustack={:#x}..{:#x},trap_cx={:#x},stack_bottom={},stack_top={},trap_cx={},stack_image={},argc={},argv0={},auxv={},context={},kernel_token={:#x},kernel_sp={:#x},trap_handler={:#x},user_activation={},kernel_activation={}",
            self.areas_before_kernel_map,
            self.areas,
            self.ustack_bottom,
            self.ustack_top,
            self.trap_cx_bottom,
            self.stack_bottom_mapped,
            self.stack_top_mapped,
            self.trap_cx_mapped,
            self.stack_image_written,
            self.stack_argc_ok,
            self.stack_argv0_ok,
            self.stack_auxv_ok,
            self.trap_context_matches,
            self.kernel_token,
            self.kernel_sp,
            self.trap_handler,
            self.user_activation,
            self.kernel_activation
        )?;
        match self.token_probe {
            Some(probe) => write!(f, ",token_probe={probe}"),
            None => f.write_str(",token_probe=skipped"),
        }?;
        match self.paging_probe {
            Some(probe) => write!(f, ",paging_probe={probe}"),
            None => f.write_str(",paging_probe=skipped"),
        }
    }
}

impl core::fmt::Display for UserActivationProbe {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "root={:#x},trampoline={},entry={},sp={},trap_cx={},kernel={},uart_page={},uart_dmw={},probe_code={},install_token={},enable_pg={}",
            self.token_root,
            self.trampoline_mapped,
            self.entry_mapped,
            self.stack_sp_mapped,
            self.trap_cx_mapped,
            self.kernel_mapped,
            self.uart_page_mapped,
            self.uart_dmw_reachable,
            self.probe_code_mapped,
            self.can_install_token,
            self.can_enable_paging
        )
    }
}

impl core::fmt::Display for paging::TokenInstallProbe {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "user_token={:#x},kernel_token={:#x},user_root={:#x},kernel_root={:#x},pgdl={:#x}->{:#x}->{:#x},user_match={},restored_match={},pg={}",
            self.user_token,
            self.kernel_token,
            self.user_root,
            self.kernel_root,
            self.before_pgdl,
            self.user_pgdl,
            self.restored_pgdl,
            self.user_match,
            self.restored_match,
            self.pg_enabled
        )
    }
}

impl core::fmt::Display for paging::UserPagingProbe {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "user_token={:#x},kernel_token={:#x},kernel_addr={:#x},user_addr={:#x},crmd={:#x}->{:#x}->{:#x},pgdl={:#x}->{:#x},bytes={:#x}/{:#x},refill={}->{}/{},last_badv={:#x},user_match={},restored_match={},pg={}",
            self.user_token,
            self.kernel_token,
            self.kernel_probe_addr,
            self.user_probe_addr,
            self.before_crmd,
            self.enabled_crmd,
            self.restored_crmd,
            self.user_pgdl,
            self.restored_pgdl,
            self.kernel_byte,
            self.user_byte,
            self.refill_before,
            self.refill_after_kernel,
            self.refill_after_user,
            self.refill_last_badv,
            self.user_match,
            self.restored_match,
            self.pg_enabled
        )
    }
}

impl core::fmt::Display for ElfTrapContextPlan<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Some(plan) = compute_trap_context_plan(self.0) else {
            return f.write_str("unavailable");
        };
        write!(
            f,
            "pc={:#x},sp={:#x},tp={:#x},prmd={:#x},sp_reg={},tp_reg={},kernel_token={:#x},kernel_sp={:#x},trap_handler={:#x},entry_ok={},sp_ok={},tp_ok={},kernel_meta_ok={},return_zero={}",
            plan.pc,
            plan.sp,
            plan.tp,
            plan.prmd,
            plan.sp_reg,
            plan.tp_reg,
            plan.kernel_token,
            plan.kernel_sp,
            plan.trap_handler,
            plan.entry_ok,
            plan.sp_ok,
            plan.tp_ok,
            plan.kernel_meta_ok,
            plan.return_zero
        )
    }
}

impl core::fmt::Display for ElfCombinedPlan<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let app_plan = ElfLoadPlan {
            elf: &self.0.elf,
            load_bias: 0,
            entry_bias: 0,
        };
        let Some(phdr) = app_plan.phdr_vaddr() else {
            return f.write_str("unavailable");
        };
        let Some(entry) = self.0.interp_elf.entry.checked_add(EARLY_INTERP_LOAD_BASE) else {
            return f.write_str("overflow");
        };
        let Some(interp_end) = self
            .0
            .interp_elf
            .max_load_end
            .checked_add(EARLY_INTERP_LOAD_BASE)
        else {
            return f.write_str("overflow");
        };
        let heap_bottom = self.0.elf.max_load_end.max(interp_end);
        write!(
            f,
            "entry={:#x},at_entry={:#x},at_base={:#x},phdr={:#x},phent={},phnum={},heap={:#x}",
            entry,
            self.0.elf.entry,
            EARLY_INTERP_LOAD_BASE,
            phdr,
            self.0.elf.ph_entry_size,
            self.0.elf.ph_count,
            heap_bottom
        )
    }
}

fn compute_stack_image_plan(probe: &EarlyExt4FileProbe) -> Option<EarlyStackImagePlan> {
    let stack = compute_stack_plan(probe)?;
    let argc_addr = stack.sp;
    let argv_base = argc_addr.checked_add(EARLY_STACK_WORD_SIZE)?;
    let argv_null = argv_base.checked_add(stack.argc.checked_mul(EARLY_STACK_WORD_SIZE)?)?;
    let envp_base = argv_null.checked_add(EARLY_STACK_WORD_SIZE)?;
    let envp_null = envp_base.checked_add(stack.envc.checked_mul(EARLY_STACK_WORD_SIZE)?)?;
    let auxv_start = envp_null.checked_add(EARLY_STACK_WORD_SIZE)?;
    let auxv_bytes = EARLY_AUXV_PAIR_COUNT
        .checked_mul(2)?
        .checked_mul(EARLY_STACK_WORD_SIZE)?;
    let auxv_end = auxv_start.checked_add(auxv_bytes)?;
    let at_random_slot =
        auxv_start.checked_add(13u64.checked_mul(2)?.checked_mul(EARLY_STACK_WORD_SIZE)?)?;
    let at_null_slot =
        auxv_start.checked_add(14u64.checked_mul(2)?.checked_mul(EARLY_STACK_WORD_SIZE)?)?;
    let word_count = 1u64
        .checked_add(stack.argc)?
        .checked_add(1)?
        .checked_add(stack.envc)?
        .checked_add(1)?
        .checked_add(EARLY_AUXV_PAIR_COUNT.checked_mul(2)?)?;
    let auxv = [
        (EARLY_AT_PHDR, stack.aux_phdr),
        (EARLY_AT_PHENT, stack.aux_phent),
        (EARLY_AT_PHNUM, stack.aux_phnum),
        (EARLY_AT_PAGESZ, stack.aux_pagesz),
        (EARLY_AT_BASE, stack.aux_base),
        (EARLY_AT_FLAGS, 0),
        (EARLY_AT_ENTRY, stack.aux_entry),
        (EARLY_AT_UID, 0),
        (EARLY_AT_EUID, 0),
        (EARLY_AT_GID, 0),
        (EARLY_AT_EGID, 0),
        (EARLY_AT_CLKTCK, EARLY_AUXV_CLKTCK),
        (EARLY_AT_SECURE, 0),
        (EARLY_AT_RANDOM, stack.aux_random),
        (EARLY_AT_NULL, 0),
    ];
    let mut aux_keys = [0u64; EARLY_AUXV_PAIR_COUNT as usize];
    let mut auxv_values_ok = true;
    for (index, (key, value)) in auxv.iter().enumerate() {
        aux_keys[index] = *key;
        auxv_values_ok &= match *key {
            EARLY_AT_PHDR => *value == stack.aux_phdr,
            EARLY_AT_PHENT => *value == stack.aux_phent,
            EARLY_AT_PHNUM => *value == stack.aux_phnum,
            EARLY_AT_PAGESZ => *value == EARLY_USER_PAGE_SIZE,
            EARLY_AT_BASE => *value == EARLY_INTERP_LOAD_BASE,
            EARLY_AT_FLAGS | EARLY_AT_UID | EARLY_AT_EUID | EARLY_AT_GID | EARLY_AT_EGID
            | EARLY_AT_SECURE | EARLY_AT_NULL => *value == 0,
            EARLY_AT_ENTRY => *value == probe.elf.entry,
            EARLY_AT_CLKTCK => *value == EARLY_AUXV_CLKTCK,
            EARLY_AT_RANDOM => *value == stack.random_addr,
            _ => false,
        };
    }
    Some(EarlyStackImagePlan {
        word_count,
        argc_addr,
        argv_base,
        argv_null,
        envp_base,
        envp_null,
        auxv_start,
        auxv_end,
        at_random_slot,
        at_null_slot,
        words_end: auxv_end,
        aux_keys,
        argc_ok: stack.argc == 1 && argc_addr == stack.sp,
        argv_ok: argv_base < argv_null
            && argv_null < envp_base
            && stack.argv0 >= stack.string_start
            && stack.argv0 < stack.ustack_top,
        envp_ok: envp_base < envp_null
            && envp_null < auxv_start
            && stack.env0 >= stack.string_start
            && stack.env0 < stack.ustack_top,
        auxv_ok: auxv_start == stack.auxv_start
            && auxv_end <= stack.random_addr
            && auxv_end
                == stack
                    .sp
                    .checked_add(word_count.checked_mul(EARLY_STACK_WORD_SIZE)?)?
            && stack.aux_phdr != 0
            && stack.aux_phent != 0
            && stack.aux_phnum != 0
            && stack.aux_pagesz == EARLY_USER_PAGE_SIZE
            && stack.aux_base == EARLY_INTERP_LOAD_BASE
            && stack.aux_entry == probe.elf.entry
            && auxv_values_ok,
        random_ok: at_random_slot < at_null_slot
            && at_null_slot.checked_add(EARLY_STACK_WORD_SIZE * 2)? <= auxv_end
            && stack.aux_random == stack.random_addr
            && stack.random_addr.checked_add(EARLY_STACK_RANDOM_SIZE)? <= stack.string_start,
        alignment_ok: stack.sp % EARLY_STACK_ALIGN == 0
            && auxv_start % EARLY_STACK_WORD_SIZE == 0
            && stack.random_addr % EARLY_STACK_WORD_SIZE == 4,
    })
}

fn compute_stack_bytes_plan(probe: &EarlyExt4FileProbe) -> Option<EarlyStackBytesPlan> {
    let stack = compute_stack_plan(probe)?;
    let image = compute_stack_image_plan(probe)?;
    if stack.ustack_top.checked_sub(stack.ustack_base)? != EARLY_USER_STACK_SIZE {
        return None;
    }
    let buffer = early_user_stack_bytes_mut();
    buffer.fill(0);
    write_stack_bytes(buffer, &stack, &image)?;
    let argc_value = read_stack_word(buffer, &stack, stack.sp)?;
    let argv0_value = read_stack_word(buffer, &stack, image.argv_base)?;
    let env0_value = read_stack_word(buffer, &stack, image.envp_base)?;
    let at_random_value = read_stack_word(
        buffer,
        &stack,
        image.at_random_slot.checked_add(EARLY_STACK_WORD_SIZE)?,
    )?;
    let at_null_key = read_stack_word(buffer, &stack, image.at_null_slot)?;
    let mut argv0_sample = [0u8; EARLY_ELF_LOAD_SAMPLE_SIZE];
    let argv0_sample_len = sample_stack_bytes(
        buffer,
        &stack,
        stack.argv0,
        EARLY_STACK_ARG0.len(),
        &mut argv0_sample,
    )?;
    let mut env0_sample = [0u8; EARLY_ELF_LOAD_SAMPLE_SIZE];
    let env0_sample_len = sample_stack_bytes(
        buffer,
        &stack,
        stack.env0,
        EARLY_STACK_ENVS[0].len(),
        &mut env0_sample,
    )?;
    let written_start = stack.sp.min(stack.string_start);
    let written_len = stack.ustack_top.checked_sub(written_start)?;
    let digest = digest_stack_range(buffer, &stack, written_start, written_len)?;
    Some(EarlyStackBytesPlan {
        written_bytes: written_len,
        digest,
        argc_value,
        argv0_value,
        env0_value,
        at_random_value,
        at_null_key,
        argv0_sample,
        argv0_sample_len,
        env0_sample,
        env0_sample_len,
        strings_ok: argc_value == stack.argc
            && argv0_value == stack.argv0
            && env0_value == stack.env0
            && stack_bytes_eq(buffer, &stack, stack.argv0, EARLY_STACK_ARG0)?
            && stack_cstr_terminated(buffer, &stack, stack.argv0, EARLY_STACK_ARG0.len())?
            && stack_bytes_eq(buffer, &stack, stack.env0, EARLY_STACK_ENVS[0])?
            && stack_cstr_terminated(buffer, &stack, stack.env0, EARLY_STACK_ENVS[0].len())?,
        words_ok: at_random_value == stack.random_addr
            && at_null_key == EARLY_AT_NULL
            && read_stack_word(
                buffer,
                &stack,
                image.at_null_slot.checked_add(EARLY_STACK_WORD_SIZE)?,
            )? == 0,
        random_ok: read_stack_byte(buffer, &stack, stack.random_addr)? == 0x5a
            && read_stack_byte(
                buffer,
                &stack,
                stack.random_addr.checked_add(EARLY_STACK_RANDOM_SIZE - 1)?,
            )? == 0x69,
        bounds_ok: image.words_end <= stack.random_addr
            && stack.random_addr.checked_add(EARLY_STACK_RANDOM_SIZE)? <= stack.string_start
            && stack.string_start <= stack.argv0
            && stack.argv0 < stack.ustack_top,
    })
}

fn compute_trap_context_plan(probe: &EarlyExt4FileProbe) -> Option<EarlyTrapContextPlan> {
    let stack = compute_stack_plan(probe)?;
    let entry =
        usize::try_from(probe.interp_elf.entry.checked_add(EARLY_INTERP_LOAD_BASE)?).ok()?;
    let sp = usize::try_from(stack.sp).ok()?;
    let tp = usize::try_from(stack.tp).ok()?;
    let kernel_token = crate::mm::kernel_token();
    let kernel_sp = boot_stack_top_addr();
    let trap_handler = trap::trap_handler_addr();
    let mut context = trap_context::TrapContext::app_init_context(
        entry,
        sp,
        kernel_token,
        kernel_sp,
        trap_handler,
    );
    context.set_thread_pointer(tp);
    Some(EarlyTrapContextPlan {
        pc: context.pc(),
        sp: context.r[trap_context::USER_SP_REG],
        tp: context.r[trap_context::THREAD_POINTER_REG],
        prmd: context.prmd,
        sp_reg: trap_context::USER_SP_REG,
        tp_reg: trap_context::THREAD_POINTER_REG,
        kernel_token: context.kernel_token,
        kernel_sp: context.kernel_sp,
        trap_handler: context.trap_handler,
        entry_ok: context.pc() == entry,
        sp_ok: context.r[trap_context::USER_SP_REG] == sp,
        tp_ok: context.r[trap_context::THREAD_POINTER_REG] == tp,
        kernel_meta_ok: context.kernel_token == kernel_token
            && context.kernel_sp == kernel_sp
            && context.trap_handler == trap_handler,
        return_zero: context.return_value() == 0,
    })
}

fn write_stack_bytes(
    buffer: &mut [u8],
    stack: &EarlyStackPlan,
    image: &EarlyStackImagePlan,
) -> Option<()> {
    let mut cursor = stack.ustack_top;
    cursor = cursor.checked_sub((EARLY_STACK_ARG0.len() as u64).checked_add(1)?)?;
    write_stack_bytes_at(buffer, stack, cursor, EARLY_STACK_ARG0)?;
    write_stack_byte(
        buffer,
        stack,
        cursor.checked_add(EARLY_STACK_ARG0.len() as u64)?,
        0,
    )?;
    let mut env_addrs = [0u64; EARLY_STACK_ENVS.len()];
    for (reverse_index, env) in EARLY_STACK_ENVS.iter().rev().enumerate() {
        cursor = cursor.checked_sub((env.len() as u64).checked_add(1)?)?;
        let env_index = EARLY_STACK_ENVS.len().checked_sub(1 + reverse_index)?;
        env_addrs[env_index] = cursor;
        write_stack_bytes_at(buffer, stack, cursor, env)?;
        write_stack_byte(buffer, stack, cursor.checked_add(env.len() as u64)?, 0)?;
    }
    for index in 0..EARLY_STACK_RANDOM_SIZE {
        write_stack_byte(
            buffer,
            stack,
            stack.random_addr.checked_add(index)?,
            0x5au8.wrapping_add(index as u8),
        )?;
    }
    write_stack_word(buffer, stack, stack.sp, stack.argc)?;
    write_stack_word(buffer, stack, image.argv_base, stack.argv0)?;
    write_stack_word(buffer, stack, image.argv_null, 0)?;
    let mut envp_slot = image.envp_base;
    for env_addr in env_addrs {
        write_stack_word(buffer, stack, envp_slot, env_addr)?;
        envp_slot = envp_slot.checked_add(EARLY_STACK_WORD_SIZE)?;
    }
    write_stack_word(buffer, stack, image.envp_null, 0)?;
    let auxv = [
        (EARLY_AT_PHDR, stack.aux_phdr),
        (EARLY_AT_PHENT, stack.aux_phent),
        (EARLY_AT_PHNUM, stack.aux_phnum),
        (EARLY_AT_PAGESZ, stack.aux_pagesz),
        (EARLY_AT_BASE, stack.aux_base),
        (EARLY_AT_FLAGS, 0),
        (EARLY_AT_ENTRY, stack.aux_entry),
        (EARLY_AT_UID, 0),
        (EARLY_AT_EUID, 0),
        (EARLY_AT_GID, 0),
        (EARLY_AT_EGID, 0),
        (EARLY_AT_CLKTCK, EARLY_AUXV_CLKTCK),
        (EARLY_AT_SECURE, 0),
        (EARLY_AT_RANDOM, stack.aux_random),
        (EARLY_AT_NULL, 0),
    ];
    let mut auxv_slot = image.auxv_start;
    for (key, value) in auxv {
        write_stack_word(buffer, stack, auxv_slot, key)?;
        write_stack_word(
            buffer,
            stack,
            auxv_slot.checked_add(EARLY_STACK_WORD_SIZE)?,
            value,
        )?;
        auxv_slot = auxv_slot.checked_add(EARLY_STACK_WORD_SIZE * 2)?;
    }
    Some(())
}

fn early_user_stack_bytes_mut() -> &'static mut [u8] {
    unsafe {
        // SAFETY: This static byte image is private to the single-core
        // LoongArch64 early ELF probe. It is cleared and rebuilt
        // synchronously before each readback check.
        core::slice::from_raw_parts_mut(
            core::ptr::addr_of_mut!(EARLY_USER_STACK_BYTES.0) as *mut u8,
            EARLY_USER_STACK_SIZE as usize,
        )
    }
}

fn stack_offset(stack: &EarlyStackPlan, addr: u64, len: usize) -> Option<usize> {
    let len = len as u64;
    let end = addr.checked_add(len)?;
    if addr < stack.ustack_base || end > stack.ustack_top {
        return None;
    }
    usize::try_from(addr.checked_sub(stack.ustack_base)?).ok()
}

fn write_stack_byte(buffer: &mut [u8], stack: &EarlyStackPlan, addr: u64, value: u8) -> Option<()> {
    let offset = stack_offset(stack, addr, 1)?;
    *buffer.get_mut(offset)? = value;
    Some(())
}

fn read_stack_byte(buffer: &[u8], stack: &EarlyStackPlan, addr: u64) -> Option<u8> {
    let offset = stack_offset(stack, addr, 1)?;
    buffer.get(offset).copied()
}

fn write_stack_bytes_at(
    buffer: &mut [u8],
    stack: &EarlyStackPlan,
    addr: u64,
    bytes: &[u8],
) -> Option<()> {
    let offset = stack_offset(stack, addr, bytes.len())?;
    buffer
        .get_mut(offset..offset.checked_add(bytes.len())?)?
        .copy_from_slice(bytes);
    Some(())
}

fn write_stack_word(
    buffer: &mut [u8],
    stack: &EarlyStackPlan,
    addr: u64,
    value: u64,
) -> Option<()> {
    write_stack_bytes_at(buffer, stack, addr, &value.to_le_bytes())
}

fn read_stack_word(buffer: &[u8], stack: &EarlyStackPlan, addr: u64) -> Option<u64> {
    let offset = stack_offset(stack, addr, EARLY_STACK_WORD_SIZE as usize)?;
    let data = buffer.get(offset..offset.checked_add(EARLY_STACK_WORD_SIZE as usize)?)?;
    Some(u64::from_le_bytes([
        data[0], data[1], data[2], data[3], data[4], data[5], data[6], data[7],
    ]))
}

fn stack_bytes_eq(
    buffer: &[u8],
    stack: &EarlyStackPlan,
    addr: u64,
    expected: &[u8],
) -> Option<bool> {
    let offset = stack_offset(stack, addr, expected.len())?;
    Some(buffer.get(offset..offset.checked_add(expected.len())?)? == expected)
}

fn stack_cstr_terminated(
    buffer: &[u8],
    stack: &EarlyStackPlan,
    addr: u64,
    len: usize,
) -> Option<bool> {
    Some(read_stack_byte(buffer, stack, addr.checked_add(len as u64)?)? == 0)
}

fn sample_stack_bytes(
    buffer: &[u8],
    stack: &EarlyStackPlan,
    addr: u64,
    len: usize,
    out: &mut [u8; EARLY_ELF_LOAD_SAMPLE_SIZE],
) -> Option<usize> {
    let sample_len = len.min(EARLY_ELF_LOAD_SAMPLE_SIZE);
    let offset = stack_offset(stack, addr, sample_len)?;
    out[..sample_len].copy_from_slice(buffer.get(offset..offset.checked_add(sample_len)?)?);
    Some(sample_len)
}

fn digest_stack_range(buffer: &[u8], stack: &EarlyStackPlan, addr: u64, len: u64) -> Option<u64> {
    let len = usize::try_from(len).ok()?;
    let offset = stack_offset(stack, addr, len)?;
    let mut digest = EARLY_ELF_LOAD_DIGEST_OFFSET;
    for byte in buffer.get(offset..offset.checked_add(len)?)? {
        digest ^= u64::from(*byte);
        digest = digest.wrapping_mul(EARLY_ELF_LOAD_DIGEST_PRIME);
    }
    Some(digest)
}

fn write_sample(f: &mut core::fmt::Formatter<'_>, bytes: &[u8]) -> core::fmt::Result {
    for byte in bytes {
        write!(f, "{byte:02x}")?;
    }
    Ok(())
}

fn compute_stack_plan(probe: &EarlyExt4FileProbe) -> Option<EarlyStackPlan> {
    let app_plan = ElfLoadPlan {
        elf: &probe.elf,
        load_bias: 0,
        entry_bias: 0,
    };
    let phdr = app_plan.phdr_vaddr()?;
    let interp_end = probe
        .interp_elf
        .max_load_end
        .checked_add(EARLY_INTERP_LOAD_BASE)?;
    let heap_bottom = probe.elf.max_load_end.max(interp_end);
    let ustack_base = align_up(
        heap_bottom.checked_add(EARLY_USER_STACK_GAP)?,
        EARLY_USER_PAGE_SIZE,
    )?;
    let ustack_top = ustack_base.checked_add(EARLY_USER_STACK_SIZE)?;
    let mut cursor = ustack_top;
    cursor = cursor.checked_sub((EARLY_STACK_ARG0.len() as u64).checked_add(1)?)?;
    let argv0 = cursor;
    let mut env0 = 0;
    for (index, env) in EARLY_STACK_ENVS.iter().rev().enumerate() {
        cursor = cursor.checked_sub((env.len() as u64).checked_add(1)?)?;
        if index + 1 == EARLY_STACK_ENVS.len() {
            env0 = cursor;
        }
    }
    let string_start = cursor;
    cursor = cursor.checked_sub(EARLY_STACK_RANDOM_SIZE)?;
    let random_addr = cursor;
    cursor = align_down(cursor, EARLY_STACK_ALIGN);
    let pointer_words = 1u64
        .checked_add(1)?
        .checked_add(1)?
        .checked_add(EARLY_STACK_ENVS.len() as u64)?
        .checked_add(1)?
        .checked_add(EARLY_AUXV_PAIR_COUNT.checked_mul(2)?)?;
    let stack_bytes = pointer_words.checked_mul(EARLY_STACK_WORD_SIZE)?;
    let auxv_start = cursor.checked_sub(
        EARLY_AUXV_PAIR_COUNT
            .checked_mul(2)?
            .checked_mul(EARLY_STACK_WORD_SIZE)?,
    )?;
    let sp = align_down(cursor.checked_sub(stack_bytes)?, EARLY_STACK_ALIGN);
    let tp = match probe.elf.tls {
        Some(tls) => tls.vaddr.checked_add(EARLY_TLS_TP_OFFSET)?,
        None => 0,
    };
    Some(EarlyStackPlan {
        ustack_base,
        ustack_top,
        string_start,
        random_addr,
        auxv_start,
        sp,
        argc: 1,
        envc: EARLY_STACK_ENVS.len() as u64,
        argv0,
        env0,
        aux_phdr: phdr,
        aux_phent: probe.elf.ph_entry_size as u64,
        aux_phnum: probe.elf.ph_count as u64,
        aux_pagesz: EARLY_USER_PAGE_SIZE,
        aux_base: EARLY_INTERP_LOAD_BASE,
        aux_entry: probe.elf.entry,
        aux_random: random_addr,
        tp,
    })
}

fn compute_layout_check(probe: &EarlyExt4FileProbe) -> Option<EarlyLayoutCheck> {
    let app_plan = ElfLoadPlan {
        elf: &probe.elf,
        load_bias: 0,
        entry_bias: 0,
    };
    let stack = compute_stack_plan(probe)?;
    let phdr = app_plan.phdr_vaddr()?;
    let entry = probe.interp_elf.entry.checked_add(EARLY_INTERP_LOAD_BASE)?;
    let app_range = load_covered_range(&probe.elf, 0)?;
    let interp_range = load_covered_range(&probe.interp_elf, EARLY_INTERP_LOAD_BASE)?;
    let entry_in_interp = addr_in_range(entry, interp_range);
    let at_entry_in_app = addr_in_range(probe.elf.entry, app_range);
    let phdr_in_app = addr_in_range(phdr, app_range);
    let stack_ok = stack.ustack_base >= interp_range.1
        && stack.ustack_top > stack.ustack_base
        && stack.sp >= stack.ustack_base
        && stack.sp < stack.ustack_top
        && stack.random_addr >= stack.sp
        && stack.random_addr < stack.ustack_top
        && stack.auxv_start >= stack.sp
        && stack.auxv_start < stack.random_addr
        && stack.string_start > stack.random_addr
        && stack.string_start < stack.ustack_top
        && stack.aux_random == stack.random_addr
        && stack.argv0 >= stack.string_start
        && stack.argv0 < stack.ustack_top
        && stack.env0 >= stack.string_start
        && stack.env0 < stack.ustack_top;
    let stack_image = compute_stack_image_plan(probe)?;
    let stack_image_ok = stack_image.argc_ok
        && stack_image.argv_ok
        && stack_image.envp_ok
        && stack_image.auxv_ok
        && stack_image.random_ok
        && stack_image.alignment_ok;
    let stack_bytes = compute_stack_bytes_plan(probe)?;
    let stack_bytes_ok = stack_bytes.strings_ok
        && stack_bytes.words_ok
        && stack_bytes.random_ok
        && stack_bytes.bounds_ok;
    let trap_context = compute_trap_context_plan(probe)?;
    let trap_context_ok = trap_context.entry_ok
        && trap_context.sp_ok
        && trap_context.tp_ok
        && trap_context.kernel_meta_ok
        && trap_context.return_zero;
    let data_verified = probe.load_data.verified_bytes == probe.load_data.file_bytes
        && probe.interp_load_data.verified_bytes == probe.interp_load_data.file_bytes
        && load_page_images_ok(&probe.load_data)
        && load_page_images_ok(&probe.interp_load_data);
    let pte_roundtrip = load_pte_roundtrip_ok(&probe.elf, 0)?
        && load_pte_roundtrip_ok(&probe.interp_elf, EARLY_INTERP_LOAD_BASE)?;
    let app_pages = load_page_count(&probe.elf, 0)?;
    let interp_pages = load_page_count(&probe.interp_elf, EARLY_INTERP_LOAD_BASE)?;
    let ok = entry_in_interp
        && at_entry_in_app
        && phdr_in_app
        && stack_ok
        && stack_image_ok
        && stack_bytes_ok
        && trap_context_ok
        && data_verified
        && pte_roundtrip;
    Some(EarlyLayoutCheck {
        ok,
        entry_in_interp,
        at_entry_in_app,
        phdr_in_app,
        stack_ok,
        stack_image_ok,
        stack_bytes_ok,
        trap_context_ok,
        data_verified,
        pte_roundtrip,
        app_pages,
        interp_pages,
    })
}

fn load_covered_range(elf: &EarlyElfProbe, load_bias: u64) -> Option<(u64, u64)> {
    let mut start = u64::MAX;
    let mut end = 0u64;
    let visible_count = usize::from(elf.load_count).min(EARLY_ELF_LOAD_MAX);
    for load in elf.loads.iter().take(visible_count) {
        let load_start = load.vaddr.checked_add(load_bias)?;
        let load_end = load_start.checked_add(load.mem_size)?;
        start = start.min(load_start);
        end = end.max(load_end);
    }
    if start == u64::MAX || start >= end {
        return None;
    }
    Some((start, end))
}

fn load_page_count(elf: &EarlyElfProbe, load_bias: u64) -> Option<u64> {
    let mut pages = 0u64;
    let visible_count = usize::from(elf.load_count).min(EARLY_ELF_LOAD_MAX);
    for load in elf.loads.iter().take(visible_count) {
        let load_start = load.vaddr.checked_add(load_bias)?;
        let load_end = load_start.checked_add(load.mem_size)?;
        let map_start = align_down(load_start, EARLY_USER_PAGE_SIZE);
        let map_end = align_up(load_end, EARLY_USER_PAGE_SIZE)?;
        pages = pages.checked_add((map_end - map_start) / EARLY_USER_PAGE_SIZE)?;
    }
    Some(pages)
}

fn elf_load_generic_flags(elf_flags: u32) -> usize {
    let mut flags = 1usize << 0;
    if elf_flags & ELF_PF_R != 0 {
        flags |= 1 << 1;
    }
    if elf_flags & ELF_PF_W != 0 {
        flags |= 1 << 2;
    }
    if elf_flags & ELF_PF_X != 0 {
        flags |= 1 << 3;
    }
    flags | (1 << 4)
}

fn load_pte_roundtrip_ok(elf: &EarlyElfProbe, load_bias: u64) -> Option<bool> {
    let visible_count = usize::from(elf.load_count).min(EARLY_ELF_LOAD_MAX);
    for load in elf.loads.iter().take(visible_count) {
        let vaddr = load.vaddr.checked_add(load_bias)?;
        let map_start = align_down(vaddr, EARLY_USER_PAGE_SIZE);
        let sample_ppn = usize::try_from(map_start >> paging::PAGE_SIZE_BITS).ok()?;
        let flags = elf_load_generic_flags(load.flags);
        let pte = paging::pte_bits(sample_ppn, flags);
        if paging::pte_flags(pte) as usize != flags {
            return Some(false);
        }
    }
    Some(true)
}

fn load_page_images_ok(data: &EarlyElfLoadDataProbe) -> bool {
    let visible_count = usize::from(data.load_count).min(EARLY_ELF_LOAD_MAX);
    let first_pages_ok = data
        .page_images
        .iter()
        .take(visible_count)
        .all(|image| image.copied_ok && image.zero_ok);
    let tail_pages_ok = data
        .tail_page_images
        .iter()
        .take(visible_count)
        .all(|image| image.copied_ok && image.zero_ok);
    first_pages_ok && tail_pages_ok
}

fn addr_in_range(addr: u64, range: (u64, u64)) -> bool {
    addr >= range.0 && addr < range.1
}

impl core::fmt::Display for ElfLoadPlan<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Some(phdr) = self.phdr_vaddr() else {
            return f.write_str("unavailable");
        };
        let Some(entry) = self.elf.entry.checked_add(self.entry_bias) else {
            return f.write_str("overflow");
        };
        let Some(at_entry) = self.elf.entry.checked_add(self.load_bias) else {
            return f.write_str("overflow");
        };
        let Some(heap_bottom) = self.elf.max_load_end.checked_add(self.load_bias) else {
            return f.write_str("overflow");
        };
        write!(
            f,
            "entry={:#x},at_entry={:#x},at_base={:#x},phdr={:#x},phent={},phnum={},heap={:#x}",
            entry,
            at_entry,
            self.load_bias,
            phdr,
            self.elf.ph_entry_size,
            self.elf.ph_count,
            heap_bottom
        )
    }
}

impl ElfLoadPlan<'_> {
    fn phdr_vaddr(&self) -> Option<u64> {
        let ph_offset = self.elf.ph_offset;
        for load in self
            .elf
            .loads
            .iter()
            .take(usize::from(self.elf.load_count).min(EARLY_ELF_LOAD_MAX))
        {
            let file_end = load.offset.checked_add(load.file_size)?;
            if ph_offset >= load.offset && ph_offset < file_end {
                let offset_in_segment = ph_offset.checked_sub(load.offset)?;
                return load
                    .vaddr
                    .checked_add(offset_in_segment)?
                    .checked_add(self.load_bias);
            }
        }
        None
    }
}

fn clear_early_virtq() {
    unsafe {
        // SAFETY: These static buffers are private to the single-core
        // LoongArch64 early virtio probe and are not shared with other code.
        write_bytes(
            core::ptr::addr_of_mut!(EARLY_VIRTQ_DESC.0) as *mut u8,
            0,
            16 * EARLY_VIRTQ_SIZE as usize,
        );
        write_bytes(
            core::ptr::addr_of_mut!(EARLY_VIRTQ_AVAIL.0) as *mut u8,
            0,
            64,
        );
        write_bytes(
            core::ptr::addr_of_mut!(EARLY_VIRTQ_USED.0) as *mut u8,
            0,
            128,
        );
        write_bytes(
            core::ptr::addr_of_mut!(EARLY_VIRTIO_BLK_HEADER.0) as *mut u8,
            0,
            16,
        );
        write_bytes(
            core::ptr::addr_of_mut!(EARLY_VIRTIO_BLK_DATA.0) as *mut u8,
            0,
            VIRTIO_BLK_SECTOR_SIZE,
        );
        write_volatile(core::ptr::addr_of_mut!(EARLY_VIRTIO_BLK_STATUS), 0xff);
        EARLY_VIRTQ_AVAIL_IDX = 0;
    }
}

fn clear_early_virtio_request() {
    unsafe {
        // SAFETY: These request buffers are private to the single-core
        // LoongArch64 early virtio probe and are not shared with other code.
        write_bytes(
            core::ptr::addr_of_mut!(EARLY_VIRTQ_DESC.0) as *mut u8,
            0,
            16 * EARLY_VIRTQ_SIZE as usize,
        );
        write_bytes(
            core::ptr::addr_of_mut!(EARLY_VIRTIO_BLK_HEADER.0) as *mut u8,
            0,
            16,
        );
        write_bytes(
            core::ptr::addr_of_mut!(EARLY_VIRTIO_BLK_DATA.0) as *mut u8,
            0,
            VIRTIO_BLK_SECTOR_SIZE,
        );
        write_volatile(core::ptr::addr_of_mut!(EARLY_VIRTIO_BLK_STATUS), 0xff);
    }
}

fn next_early_virtq_avail_idx() -> u16 {
    unsafe {
        // SAFETY: The index is private to the single-core LoongArch64 early
        // virtio probe and is advanced only while issuing synchronous reads.
        let idx = EARLY_VIRTQ_AVAIL_IDX;
        EARLY_VIRTQ_AVAIL_IDX = EARLY_VIRTQ_AVAIL_IDX.wrapping_add(1);
        idx
    }
}

fn write_virtq_desc(index: usize, addr: u64, len: u32, flags: u16, next: u16) {
    let desc = early_virtq_desc_addr() + index * 16;
    write_le_u64(desc, addr);
    write_le_u32(desc + 8, len);
    write_le_u16(desc + 12, flags);
    write_le_u16(desc + 14, next);
}

fn early_virtq_desc_addr() -> usize {
    unsafe {
        // SAFETY: The early virtqueue buffer is private to this single-core
        // probe; this helper only exposes its stable physical address.
        core::ptr::addr_of!(EARLY_VIRTQ_DESC.0) as *const u8 as usize
    }
}

fn early_virtq_avail_addr() -> usize {
    unsafe {
        // SAFETY: The early virtqueue buffer is private to this single-core
        // probe; this helper only exposes its stable physical address.
        core::ptr::addr_of!(EARLY_VIRTQ_AVAIL.0) as *const u8 as usize
    }
}

fn early_virtq_used_addr() -> usize {
    unsafe {
        // SAFETY: The early virtqueue buffer is private to this single-core
        // probe; this helper only exposes its stable physical address.
        core::ptr::addr_of!(EARLY_VIRTQ_USED.0) as *const u8 as usize
    }
}

fn early_virtio_blk_header_addr() -> usize {
    unsafe {
        // SAFETY: The request header is private to this single-core probe;
        // this helper only exposes its stable physical address.
        core::ptr::addr_of!(EARLY_VIRTIO_BLK_HEADER.0) as *const u8 as usize
    }
}

fn early_virtio_blk_data_addr() -> usize {
    unsafe {
        // SAFETY: The request data buffer is private to this single-core
        // probe; this helper only exposes its stable physical address.
        core::ptr::addr_of!(EARLY_VIRTIO_BLK_DATA.0) as *const u8 as usize
    }
}

fn early_virtio_blk_status_addr() -> usize {
    core::ptr::addr_of!(EARLY_VIRTIO_BLK_STATUS) as *const u8 as usize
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

fn valid_capability_offset(offset: u8) -> bool {
    offset >= PCI_CAPABILITY_MIN_OFFSET && (offset as usize + 16) <= PCI_CONFIG_SPACE_SIZE
}

fn virtio_cap_name(cfg_type: u8) -> &'static str {
    match cfg_type {
        VIRTIO_PCI_CAP_COMMON_CFG => "common",
        VIRTIO_PCI_CAP_NOTIFY_CFG => "notify",
        VIRTIO_PCI_CAP_ISR_CFG => "isr",
        VIRTIO_PCI_CAP_DEVICE_CFG => "device",
        VIRTIO_PCI_CAP_PCI_CFG => "pci",
        _ => "unknown",
    }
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

struct NotifyMultiplier(Option<u32>);

impl core::fmt::Display for NotifyMultiplier {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.0 {
            Some(value) => write!(f, "{value}"),
            None => f.write_str("n/a"),
        }
    }
}

fn read_config_u8(bus: u8, device: u8, function: u8, offset: usize) -> u8 {
    let aligned = read_config_u32(bus, device, function, offset & !0x3);
    ((aligned >> ((offset & 0x3) * 8)) & 0xff) as u8
}

fn read_config_u32(bus: u8, device: u8, function: u8, offset: usize) -> u32 {
    let addr = PCI_ECAM_BASE
        + ((bus as usize) << 20)
        + ((device as usize) << 15)
        + ((function as usize) << 12)
        + offset;
    unsafe {
        // SAFETY: `addr` is inside the QEMU `virt` ECAM window described by
        // the device tree, and PCI config space requires volatile accesses.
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
    let addr = PCI_ECAM_BASE
        + ((bus as usize) << 20)
        + ((device as usize) << 15)
        + ((function as usize) << 12)
        + offset;
    unsafe {
        // SAFETY: `addr` is inside the QEMU `virt` ECAM window described by
        // the device tree, and PCI config space requires volatile accesses.
        write_volatile(addr as *mut u32, value);
    }
}

fn read_mmio_u8(addr: usize) -> u8 {
    unsafe {
        // SAFETY: The address comes from a probed PCI BAR and virtio-pci
        // capability offset, and MMIO requires volatile accesses.
        read_volatile(addr as *const u8)
    }
}

fn read_mmio_u16(addr: usize) -> u16 {
    unsafe {
        // SAFETY: The address comes from a probed PCI BAR and virtio-pci
        // capability offset, and MMIO requires volatile accesses.
        read_volatile(addr as *const u16)
    }
}

fn read_mmio_u32(addr: usize) -> u32 {
    unsafe {
        // SAFETY: The address comes from a probed PCI BAR and virtio-pci
        // capability offset, and MMIO requires volatile accesses.
        read_volatile(addr as *const u32)
    }
}

fn read_mmio_u64(addr: usize) -> u64 {
    unsafe {
        // SAFETY: The address comes from a probed PCI BAR and virtio-pci
        // capability offset, and MMIO requires volatile accesses.
        read_volatile(addr as *const u64)
    }
}

fn write_mmio_u8(addr: usize, value: u8) {
    unsafe {
        // SAFETY: The address comes from a probed PCI BAR and virtio-pci
        // capability offset, and MMIO requires volatile accesses.
        write_volatile(addr as *mut u8, value);
    }
}

fn write_mmio_u16(addr: usize, value: u16) {
    unsafe {
        // SAFETY: The address comes from a probed PCI BAR and virtio-pci
        // capability offset, and MMIO requires volatile accesses.
        write_volatile(addr as *mut u16, value);
    }
}

fn write_mmio_u32(addr: usize, value: u32) {
    unsafe {
        // SAFETY: The address comes from a probed PCI BAR and virtio-pci
        // capability offset, and MMIO requires volatile accesses.
        write_volatile(addr as *mut u32, value);
    }
}

fn write_mmio_u64(addr: usize, value: u64) {
    unsafe {
        // SAFETY: The address comes from a probed PCI BAR and virtio-pci
        // capability offset, and MMIO requires volatile accesses.
        write_volatile(addr as *mut u64, value);
    }
}

fn read_le_u16(addr: usize) -> u16 {
    read_mmio_u16(addr).to_le()
}

fn read_le_u16_from_bytes(bytes: &[u8], offset: usize) -> Option<u16> {
    let data = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes([data[0], data[1]]))
}

fn read_le_u32_from_bytes(bytes: &[u8], offset: usize) -> Option<u32> {
    let data = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
}

fn read_le_u64_from_bytes(bytes: &[u8], offset: usize) -> Option<u64> {
    let data = bytes.get(offset..offset.checked_add(8)?)?;
    Some(u64::from_le_bytes([
        data[0], data[1], data[2], data[3], data[4], data[5], data[6], data[7],
    ]))
}

fn read_le_u32(addr: usize) -> u32 {
    read_mmio_u32(addr).to_le()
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

//! Early PCI discovery helpers for QEMU LoongArch64 `virt`.

use core::ptr::read_volatile;

use super::platform;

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
    bar0: u32,
    bar1: u32,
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
                info.bar0,
                info.bar1,
                is_virtio_blk
            ));
        }
    }
    platform::console_write_fmt(format_args!(
        "[kernel-la] pci scan bus0 devices={} virtio_blk={}\n",
        found_count, found_virtio_blk
    ));
}

fn read_device(bus: u8, device: u8, function: u8) -> Option<PciDevice> {
    let id = read_config_u32(bus, device, function, 0x00);
    let vendor_id = (id & 0xffff) as u16;
    if vendor_id == 0xffff {
        return None;
    }
    let device_id = (id >> 16) as u16;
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
        bar0: read_config_u32(bus, device, function, 0x10),
        bar1: read_config_u32(bus, device, function, 0x14),
    })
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

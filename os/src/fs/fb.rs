//! Standard Linux `/dev/fb0` framebuffer ABI definitions (`<linux/fb.h>`).
//!
//! All `#[repr(C)]` layouts match LP64 Linux (`riscv64` and `loongarch64`):
//! - `sizeof(FbFixScreenInfo) == 80`
//! - `sizeof(FbVarScreenInfo) == 160`

use crate::drivers::GpuDevice;

/// Linux `ioctl`: query variable screen info (`struct fb_var_screeninfo`).
pub const FBIOGET_VSCREENINFO: usize = 0x4600;
/// Linux `ioctl`: set/validate variable screen info (`struct fb_var_screeninfo`).
pub const FBIOPUT_VSCREENINFO: usize = 0x4601;
/// Linux `ioctl`: query fixed screen info (`struct fb_fix_screeninfo`).
pub const FBIOGET_FSCREENINFO: usize = 0x4602;
/// Linux `ioctl`: pan display / flush linear framebuffer to host scanout.
pub const FBIOPAN_DISPLAY: usize = 0x4606;

/// `fb_fix_screeninfo::fb_type` value for packed pixels (`FB_TYPE_PACKED_PIXELS`).
pub const FB_TYPE_PACKED_PIXELS: u32 = 0;
/// `fb_fix_screeninfo::visual` value for truecolor (`FB_VISUAL_TRUECOLOR`).
pub const FB_VISUAL_TRUECOLOR: u32 = 2;

/// Linux `struct fb_bitfield` describing one color channel inside a 32-bit pixel.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FbBitfield {
    /// Bit offset from LSB inside each pixel word.
    pub offset: u32,
    /// Channel width in bits.
    pub length: u32,
    /// Non-zero if MSB is on the right (always 0 for standard BGRA8888).
    pub msb_right: u32,
}

/// Linux 64-bit `struct fb_fix_screeninfo` (`80` bytes on LP64).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FbFixScreenInfo {
    /// Null-padded driver identifier string.
    pub id: [u8; 16],
    /// Physical start address of framebuffer memory.
    pub smem_start: usize,
    /// Length of framebuffer memory in bytes.
    pub smem_len: u32,
    /// Framebuffer pixel organization (`FB_TYPE_PACKED_PIXELS`).
    pub fb_type: u32,
    /// Auxiliary type information (0).
    pub type_aux: u32,
    /// Visual model (`FB_VISUAL_TRUECOLOR`).
    pub visual: u32,
    /// Horizontal pan step (0 = none).
    pub xpanstep: u16,
    /// Vertical pan step (0 = none).
    pub ypanstep: u16,
    /// Vertical wrap step (0 = none).
    pub ywrapstep: u16,
    /// Scanline stride in bytes (`width * 4`).
    pub line_length: u32,
    /// Physical start address of MMIO registers (0).
    pub mmio_start: usize,
    /// Length of MMIO registers (0).
    pub mmio_len: u32,
    /// Accelerator identifier (0 = none).
    pub accel: u32,
    /// Capability flags (0).
    pub capabilities: u16,
    /// Reserved fields for ABI compatibility.
    pub reserved: [u16; 2],
}

/// Linux 64-bit `struct fb_var_screeninfo` (`160` bytes on LP64).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FbVarScreenInfo {
    /// Visible horizontal resolution in pixels.
    pub xres: u32,
    /// Visible vertical resolution in pixels.
    pub yres: u32,
    /// Virtual horizontal resolution in pixels.
    pub xres_virtual: u32,
    /// Virtual vertical resolution in pixels.
    pub yres_virtual: u32,
    /// Horizontal offset from virtual to visible resolution.
    pub xoffset: u32,
    /// Vertical offset from virtual to visible resolution.
    pub yoffset: u32,
    /// Bits per pixel (`32` for `B8G8R8A8`).
    pub bits_per_pixel: u32,
    /// `0` = color.
    pub grayscale: u32,
    /// Red channel bitfield (bits 16..24 in little-endian `B8G8R8A8`).
    pub red: FbBitfield,
    /// Green channel bitfield (bits 8..16 in little-endian `B8G8R8A8`).
    pub green: FbBitfield,
    /// Blue channel bitfield (bits 0..8 in little-endian `B8G8R8A8`).
    pub blue: FbBitfield,
    /// Alpha/transparency channel bitfield (bits 24..32 in little-endian `B8G8R8A8`).
    pub transp: FbBitfield,
    /// Non-standard pixel format flag (`0`).
    pub nonstd: u32,
    /// Activation flags (`0` = `FB_ACTIVATE_NOW`).
    pub activate: u32,
    /// Physical panel height in mm (`u32::MAX` = unknown).
    pub height: u32,
    /// Physical panel width in mm (`u32::MAX` = unknown).
    pub width: u32,
    /// Obsolete accelerator flags (`0`).
    pub accel_flags: u32,
    /// Pixel clock in picoseconds.
    pub pixclock: u32,
    /// Left margin.
    pub left_margin: u32,
    /// Right margin.
    pub right_margin: u32,
    /// Upper margin.
    pub upper_margin: u32,
    /// Lower margin.
    pub lower_margin: u32,
    /// Horizontal sync length.
    pub hsync_len: u32,
    /// Vertical sync length.
    pub vsync_len: u32,
    /// Sync flags.
    pub sync: u32,
    /// Video mode flags (`0` = non-interlaced).
    pub vmode: u32,
    /// Rotation angle (`0` = upright).
    pub rotate: u32,
    /// Colorspace (`0`).
    pub colorspace: u32,
    /// Reserved fields for ABI compatibility.
    pub reserved: [u32; 4],
}

const _: () = assert!(core::mem::size_of::<FbBitfield>() == 12);
const _: () = assert!(core::mem::size_of::<FbFixScreenInfo>() == 80);
const _: () = assert!(core::mem::size_of::<FbVarScreenInfo>() == 160);

/// Build the Linux `fb_fix_screeninfo` snapshot for the active GPU device.
pub fn fb_fix_screeninfo(gpu: &dyn GpuDevice) -> FbFixScreenInfo {
    let (w, _h) = gpu.resolution();
    let mut id = [0u8; 16];
    let name = b"virtio-gpu";
    id[..name.len()].copy_from_slice(name);
    FbFixScreenInfo {
        id,
        smem_start: gpu.framebuffer_pa(),
        smem_len: gpu.framebuffer_len() as u32,
        fb_type: FB_TYPE_PACKED_PIXELS,
        type_aux: 0,
        visual: FB_VISUAL_TRUECOLOR,
        xpanstep: 0,
        ypanstep: 0,
        ywrapstep: 0,
        line_length: w.saturating_mul(4),
        mmio_start: 0,
        mmio_len: 0,
        accel: 0,
        capabilities: 0,
        reserved: [0; 2],
    }
}

/// Build the Linux `fb_var_screeninfo` snapshot for the active GPU device.
pub fn fb_var_screeninfo(gpu: &dyn GpuDevice) -> FbVarScreenInfo {
    let (w, h) = gpu.resolution();
    FbVarScreenInfo {
        xres: w,
        yres: h,
        xres_virtual: w,
        yres_virtual: h,
        xoffset: 0,
        yoffset: 0,
        bits_per_pixel: 32,
        grayscale: 0,
        red: FbBitfield {
            offset: 16,
            length: 8,
            msb_right: 0,
        },
        green: FbBitfield {
            offset: 8,
            length: 8,
            msb_right: 0,
        },
        blue: FbBitfield {
            offset: 0,
            length: 8,
            msb_right: 0,
        },
        transp: FbBitfield {
            offset: 24,
            length: 8,
            msb_right: 0,
        },
        height: u32::MAX,
        width: u32::MAX,
        ..FbVarScreenInfo::default()
    }
}

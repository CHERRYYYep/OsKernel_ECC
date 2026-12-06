//! Hardware device drivers (VirtIO block and VirtIO GPU).

pub mod block;
pub mod gpu;

pub use block::BLOCK_DEVICE;
pub use gpu::{gpu_device, GpuDevice};

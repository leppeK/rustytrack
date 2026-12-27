//! Native V4L2 backend written directly against the kernel ABI.

pub(crate) mod clock;
mod device;
mod stream;
mod sys;

pub use device::list_devices;
pub(crate) use stream::Camera;

use rt_core::PixelFormat;

pub(crate) fn bytes_per_pixel(format: PixelFormat) -> u32 {
    match format {
        PixelFormat::Gray8 => 1,
        PixelFormat::Yuyv => 2,
    }
}

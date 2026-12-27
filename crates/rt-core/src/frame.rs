use std::time::Instant;

/// Pixel layout of a [`Frame`]. Trackers only need luminance; sources should
/// prefer delivering `Gray8` and convert if the device does not support it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    /// 8-bit luminance, one byte per pixel.
    Gray8,
    /// Packed YUYV 4:2:2; luminance is every even byte.
    Yuyv,
}

/// A borrowed camera frame. Valid until the next call to
/// [`crate::FrameSource::next_frame`]; sources must not allocate per frame.
#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    pub width: u32,
    pub height: u32,
    /// Bytes per row (may exceed `width * bytes_per_pixel`).
    pub stride: u32,
    pub format: PixelFormat,
    pub data: &'a [u8],
    pub timestamp: Instant,
    /// Monotonic frame counter from the source.
    pub sequence: u64,
}

impl Frame<'_> {
    /// Luminance of pixel `(x, y)`. Panics on out-of-bounds in debug builds.
    #[inline]
    pub fn luma(&self, x: u32, y: u32) -> u8 {
        let row = (y * self.stride) as usize;
        match self.format {
            PixelFormat::Gray8 => self.data[row + x as usize],
            PixelFormat::Yuyv => self.data[row + 2 * x as usize],
        }
    }
}

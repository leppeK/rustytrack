//! Device description types returned by [`crate::list_devices`] and
//! [`crate::Camera::controls`].

use std::time::Duration;

/// A capture device and the formats it advertises.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceInfo {
    /// Device node, e.g. `/dev/video0`.
    pub path: String,
    pub name: String,
    pub driver: String,
    pub bus: String,
    pub formats: Vec<FormatInfo>,
    /// Controls with their valid ranges (empty if they couldn't be queried).
    pub controls: Vec<ControlInfo>,
}

impl DeviceInfo {
    pub fn control(&self, id: u32) -> Option<&ControlInfo> {
        self.controls.iter().find(|c| c.id == id)
    }
}

/// V4L2 control IDs used by rustytrack (`linux/v4l2-controls.h`).
pub mod cid {
    pub const GAIN: u32 = 0x0098_0913;
    pub const EXPOSURE_AUTO: u32 = 0x009a_0901;
    pub const EXPOSURE_ABSOLUTE: u32 = 0x009a_0902;
    /// `V4L2_CID_EXPOSURE_AUTO_PRIORITY` (`exposure_dynamic_framerate`).
    pub const EXPOSURE_AUTO_PRIORITY: u32 = 0x009a_0903;
}

/// A pixel format (fourcc) offered by a device.
#[derive(Debug, Clone, PartialEq)]
pub struct FormatInfo {
    pub fourcc: [u8; 4],
    pub description: String,
    /// Frame sizes. For stepwise/continuous ranges this lists the minimum,
    /// maximum and the common sizes in between.
    pub sizes: Vec<SizeInfo>,
}

/// A frame size with its supported frame intervals.
#[derive(Debug, Clone, PartialEq)]
pub struct SizeInfo {
    pub width: u32,
    pub height: u32,
    pub intervals: Vec<FrameInterval>,
}

/// A frame interval in seconds as `numerator / denominator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameInterval {
    pub numerator: u32,
    pub denominator: u32,
}

impl FrameInterval {
    /// Frames per second, or 0.0 for a zero numerator.
    pub fn fps(&self) -> f64 {
        if self.numerator == 0 {
            0.0
        } else {
            self.denominator as f64 / self.numerator as f64
        }
    }
}

/// A camera control (V4L2 user or camera class).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlInfo {
    pub id: u32,
    pub name: String,
    pub min: i64,
    pub max: i64,
    pub step: u64,
    pub default: i64,
    pub value: i64,
}

/// Delay between the driver timestamping a frame and it being dequeued,
/// accumulated since the camera was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LatencyStats {
    /// Frames with a usable (monotonic) kernel timestamp.
    pub frames: u64,
    pub total: Duration,
    pub max: Duration,
    /// Buffers discarded because a newer one was already waiting.
    pub stale: u64,
}

impl LatencyStats {
    pub fn avg(&self) -> Duration {
        match u32::try_from(self.frames) {
            Ok(0) => Duration::ZERO,
            Ok(n) => self.total / n,
            Err(_) => Duration::from_secs_f64(self.total.as_secs_f64() / self.frames as f64),
        }
    }

    pub fn record(&mut self, delay: Duration) {
        self.frames += 1;
        self.total += delay;
        self.max = self.max.max(delay);
    }
}

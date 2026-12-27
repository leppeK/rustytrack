//! Device description types returned by [`crate::list_devices`] and
//! [`crate::Camera::controls`].

/// A capture device and the formats it advertises.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceInfo {
    /// Device node, e.g. `/dev/video0`.
    pub path: String,
    pub name: String,
    pub driver: String,
    pub bus: String,
    pub formats: Vec<FormatInfo>,
}

/// A pixel format (fourcc) offered by a device.
#[derive(Debug, Clone, PartialEq)]
pub struct FormatInfo {
    pub fourcc: [u8; 4],
    pub description: String,
    /// Discrete frame sizes. Stepwise/continuous sizes are not enumerated.
    pub sizes: Vec<SizeInfo>,
}

/// A discrete frame size with its supported frame intervals.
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

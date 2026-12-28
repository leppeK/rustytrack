//! Pipeline contracts. Implementations must not allocate in the per-frame
//! hot path (`next_frame`, `poll`, `filter`, `write`) after warm-up.

use crate::{Error, Frame, Pose, Result, TimedPose};
use std::time::Duration;

/// A camera or other image source.
pub trait FrameSource: Send {
    /// Human-readable device name.
    fn name(&self) -> &str;
    /// Start streaming. Idempotent.
    fn start(&mut self) -> Result<()>;
    /// Stop streaming. Idempotent.
    fn stop(&mut self) -> Result<()>;
    /// Block until the next frame or `timeout` (returns `Error::Timeout`).
    fn next_frame(&mut self, timeout: Duration) -> Result<Frame<'_>>;
    /// Set a manual exposure in device units (V4L2: 100 µs). Takes effect a
    /// frame or two later.
    fn set_exposure(&mut self, _value: i32) -> Result<()> {
        Err(Error::Unsupported("exposure control".into()))
    }
    /// Set a camera control by its V4L2 id while the source is running,
    /// clamped to the device's range.
    fn set_control(&mut self, _id: u32, _value: i64) -> Result<()> {
        Err(Error::Unsupported("camera controls".into()))
    }
    /// The range software auto-exposure may use, or `None` if it must leave
    /// exposure alone (no control, or the user chose a setting). The upper
    /// bound should not exceed the frame period.
    fn exposure_range(&self) -> Option<(i32, i32)> {
        None
    }
    /// The exposure currently in effect, if known.
    fn exposure(&self) -> Option<i32> {
        None
    }
}

/// Anything that produces raw head poses: point tracker, TrackIR, UDP input,
/// face tracker, IMU. The pose is raw (unfiltered, uncentred).
pub trait PoseSource: Send {
    fn name(&self) -> &str;
    fn start(&mut self) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    /// Block until a new pose is available or `timeout` elapses.
    /// `Ok(None)` = ran normally but no valid pose (e.g. points lost).
    fn poll(&mut self, timeout: Duration) -> Result<Option<TimedPose>>;
    /// Access to the concrete source, for settings that only some have.
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        None
    }
}

/// A smoothing filter. `dt` is seconds since the previous call (> 0).
pub trait Filter: Send {
    fn filter(&mut self, input: &Pose, dt: f64) -> Pose;
    /// Forget history; next call passes input through.
    fn reset(&mut self);
}

/// A sink that delivers the final pose to games or other consumers.
pub trait Output: Send {
    fn name(&self) -> &str;
    fn write(&mut self, pose: &Pose) -> Result<()>;
}

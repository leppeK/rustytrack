//! Pipeline contracts. Implementations must not allocate in the per-frame
//! hot path (`next_frame`, `poll`, `filter`, `write`) after warm-up.

use crate::{Frame, Pose, Result, TimedPose};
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

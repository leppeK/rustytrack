//! Core types and pipeline contracts shared by every rustytrack crate.
//!
//! Conventions (all crates MUST follow these):
//! - Rotations are in **degrees**, translations in **centimetres**.
//! - Yaw positive = head turns right, pitch positive = head looks up,
//!   roll positive = head tilts right (right ear towards right shoulder).
//! - X positive = right, Y positive = up, Z positive = towards the screen/camera.
//! - Camera frame (for PnP): X right, Y down, Z forward (OpenCV convention), units cm.
//! - Time is `std::time::Instant` for in-process, seconds as `f64` for `dt`.

pub mod error;
pub mod frame;
pub mod geometry;
pub mod pose;
pub mod traits;

pub use error::{Error, Result};
pub use frame::{Frame, PixelFormat};
pub use geometry::{CameraIntrinsics, Mat3, Point2, RigidTransform, Vec3};
pub use pose::{Axis, Pose, TimedPose};
pub use traits::{Filter, FrameSource, Output, PoseSource};

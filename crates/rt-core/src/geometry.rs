//! Minimal dependency-free geometry types. Algorithm crates may convert these
//! to/from `nalgebra` internally; these are the interchange types.

use serde::{Deserialize, Serialize};

pub type Vec3 = [f64; 3];
/// Row-major 3x3 matrix: `m[row][col]`.
pub type Mat3 = [[f64; 3]; 3];

/// A 2D image point (pixels, origin top-left, +y down) with blob metadata.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Point2 {
    pub x: f64,
    pub y: f64,
    /// Blob area in pixels (or brightness sum; 0 if unknown).
    pub weight: f64,
}

impl Point2 {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y, weight: 0.0 }
    }
}

/// Pinhole intrinsics in pixels. Lens distortion is ignored for now.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CameraIntrinsics {
    pub width: u32,
    pub height: u32,
    pub fx: f64,
    pub fy: f64,
    pub cx: f64,
    pub cy: f64,
}

impl CameraIntrinsics {
    /// Build intrinsics from a horizontal field of view in degrees,
    /// square pixels and a centred principal point.
    pub fn from_hfov(width: u32, height: u32, hfov_deg: f64) -> Self {
        let f = (width as f64 / 2.0) / (hfov_deg.to_radians() / 2.0).tan();
        Self {
            width,
            height,
            fx: f,
            fy: f,
            cx: width as f64 / 2.0,
            cy: height as f64 / 2.0,
        }
    }

    /// Pixel -> normalized image coordinates (z = 1 plane).
    pub fn normalize(&self, p: Point2) -> [f64; 2] {
        [(p.x - self.cx) / self.fx, (p.y - self.cy) / self.fy]
    }

    /// Camera-space point (cm, OpenCV axes) -> pixel.
    pub fn project(&self, v: Vec3) -> Point2 {
        Point2::new(
            self.fx * v[0] / v[2] + self.cx,
            self.fy * v[1] / v[2] + self.cy,
        )
    }
}

/// Rigid transform mapping model coordinates into camera coordinates:
/// `p_cam = rotation * p_model + translation`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RigidTransform {
    pub rotation: Mat3,
    pub translation: Vec3,
}

impl RigidTransform {
    pub const IDENTITY: Self = Self {
        rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [0.0; 3],
    };

    pub fn apply(&self, p: Vec3) -> Vec3 {
        let r = &self.rotation;
        let t = &self.translation;
        [
            r[0][0] * p[0] + r[0][1] * p[1] + r[0][2] * p[2] + t[0],
            r[1][0] * p[0] + r[1][1] * p[1] + r[1][2] * p[2] + t[1],
            r[2][0] * p[0] + r[2][1] * p[1] + r[2][2] * p[2] + t[2],
        ]
    }
}

impl Default for RigidTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

use serde::{Deserialize, Serialize};
use std::ops::{Index, IndexMut};
use std::time::Instant;

/// The six tracked axes, in the canonical storage order of [`Pose`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    Yaw = 0,
    Pitch = 1,
    Roll = 2,
    X = 3,
    Y = 4,
    Z = 5,
}

impl Axis {
    pub const ALL: [Axis; 6] = [
        Axis::Yaw,
        Axis::Pitch,
        Axis::Roll,
        Axis::X,
        Axis::Y,
        Axis::Z,
    ];

    pub const fn is_rotation(self) -> bool {
        (self as usize) < 3
    }
}

/// Head pose: yaw/pitch/roll in degrees, x/y/z in centimetres.
/// See crate docs for sign conventions.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Pose(pub [f64; 6]);

impl Pose {
    pub const ZERO: Pose = Pose([0.0; 6]);

    pub const fn new(yaw: f64, pitch: f64, roll: f64, x: f64, y: f64, z: f64) -> Self {
        Pose([yaw, pitch, roll, x, y, z])
    }

    pub fn yaw(&self) -> f64 {
        self.0[0]
    }
    pub fn pitch(&self) -> f64 {
        self.0[1]
    }
    pub fn roll(&self) -> f64 {
        self.0[2]
    }
    pub fn x(&self) -> f64 {
        self.0[3]
    }
    pub fn y(&self) -> f64 {
        self.0[4]
    }
    pub fn z(&self) -> f64 {
        self.0[5]
    }
}

impl Index<Axis> for Pose {
    type Output = f64;
    fn index(&self, a: Axis) -> &f64 {
        &self.0[a as usize]
    }
}

impl IndexMut<Axis> for Pose {
    fn index_mut(&mut self, a: Axis) -> &mut f64 {
        &mut self.0[a as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimedPose {
    pub pose: Pose,
    pub timestamp: Instant,
    /// How far the source trusts this pose, 0..=1. Sources without a quality
    /// measure report 1.
    pub confidence: f32,
}

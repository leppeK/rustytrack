//! rt-core pose (degrees, cm) to linuxtrack pose (degrees, mm).
//!
//! linuxtrack's signs are not documented in its header; they follow from how
//! its own consumers use the values:
//!
//! - `xlinuxtrack9.c` negates heading and roll, keeps pitch, and scales
//!   translations by 1e-3 into X-Plane's metres (x right, y up, z back).
//! - `wine_bridge/client/NPClient_main.c` passes yaw, roll, y and z through to
//!   TrackIR (left/left/up/back positive) and negates pitch and x.
//!
//! So linuxtrack is: heading + left, pitch + up, roll + left, x + right,
//! y + up, z + away from the screen, translations in millimetres.

use rt_core::Pose;

const MM_PER_CM: f64 = 10.0;

/// A pose in linuxtrack units and signs.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LtrValues {
    pub heading: f32,
    pub pitch: f32,
    pub roll: f32,
    pub tx: f32,
    pub ty: f32,
    pub tz: f32,
}

/// Convert an rt-core pose. Non-finite components become zero.
pub fn to_linuxtrack(p: &Pose) -> LtrValues {
    let f = |v: f64| {
        let v = v as f32;
        if v.is_finite() { v } else { 0.0 }
    };
    LtrValues {
        heading: f(-p.yaw()),
        pitch: f(p.pitch()),
        roll: f(-p.roll()),
        tx: f(p.x() * MM_PER_CM),
        ty: f(p.y() * MM_PER_CM),
        tz: f(-p.z() * MM_PER_CM),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_and_units() {
        let v = to_linuxtrack(&Pose::new(10.0, 20.0, 30.0, 1.0, 2.0, 3.0));
        assert_eq!(
            v,
            LtrValues {
                heading: -10.0,
                pitch: 20.0,
                roll: -30.0,
                tx: 10.0,
                ty: 20.0,
                tz: -30.0,
            }
        );
    }

    #[test]
    fn non_finite_becomes_zero() {
        let v = to_linuxtrack(&Pose::new(f64::NAN, f64::INFINITY, 0.0, 1e300, 0.0, 0.0));
        assert_eq!((v.heading, v.pitch, v.tx), (0.0, 0.0, 0.0));
    }
}

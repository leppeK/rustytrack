//! Pure conversions from rustytrack poses to FreeTrack and TrackIR units.
//!
//! rt-core uses opentrack's conventions (yaw right+, pitch up+, roll right+,
//! degrees and centimetres). Like opentrack's `proto-ft`, FreeTrack gets yaw
//! and pitch negated and roll unchanged, in radians, and translations in
//! millimetres. NPClient rescales FreeTrack values to ±16383, where full scale
//! is ±180° or ±500 mm.

use rt_core::Pose;

use crate::abi::{FtData, TirData};

pub const NP_AXIS_MAX: f64 = 16383.0;
pub const NP_STATUS_OK: i16 = 0;
pub const NP_STATUS_DISABLED: i16 = 1;
const NP_TRANSLATION_MAX_MM: f64 = 500.0;

/// FreeTrack values in order yaw, pitch, roll (radians), x, y, z (mm).
pub fn freetrack_pose(pose: &Pose) -> [f32; 6] {
    [
        (-pose.yaw()).to_radians() as f32,
        (-pose.pitch()).to_radians() as f32,
        pose.roll().to_radians() as f32,
        (pose.x() * 10.0) as f32,
        (pose.y() * 10.0) as f32,
        (pose.z() * 10.0) as f32,
    ]
}

pub fn ft_data(pose: &Pose, data_id: u32) -> FtData {
    let values = freetrack_pose(pose);
    FtData {
        data_id,
        cam_width: 100,
        cam_height: 250,
        pose: values,
        raw: values,
        points: [0.0; 8],
    }
}

/// A complete, checksummed, unencrypted `tir_data_t`.
pub fn tir_data(pose: &Pose, frame: u16, tracking: bool) -> TirData {
    let ft = freetrack_pose(pose);
    let angle = |i: usize| scale(f64::from(ft[i]), std::f64::consts::PI);
    let shift = |i: usize| scale(f64::from(ft[i]), NP_TRANSLATION_MAX_MM);
    let mut data = TirData {
        status: if tracking {
            NP_STATUS_OK
        } else {
            NP_STATUS_DISABLED
        },
        frame: frame as i16,
        cksum: 0,
        yaw: angle(0),
        pitch: angle(1),
        roll: angle(2),
        tx: shift(3),
        ty: shift(4),
        tz: shift(5),
        padding: [0.0; 9],
    };
    data.cksum = checksum(&tir_bytes(&data));
    data
}

fn scale(value: f64, full_scale: f64) -> f32 {
    (value * NP_AXIS_MAX / full_scale).clamp(-NP_AXIS_MAX, NP_AXIS_MAX) as f32
}

fn tir_bytes(d: &TirData) -> [u8; 68] {
    let mut out = [0u8; 68];
    out[0..2].copy_from_slice(&d.status.to_le_bytes());
    out[2..4].copy_from_slice(&d.frame.to_le_bytes());
    out[4..8].copy_from_slice(&d.cksum.to_le_bytes());
    let floats = [d.roll, d.pitch, d.yaw, d.tx, d.ty, d.tz];
    for (chunk, v) in out[8..]
        .chunks_exact_mut(4)
        .zip(floats.iter().chain(&d.padding))
    {
        chunk.copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// The TrackIR 5 packet checksum, ported from opentrack's `npclient.c` (ISC).
/// Only handles lengths that are a multiple of four, which `tir_data_t` is.
fn checksum(bytes: &[u8; 68]) -> u32 {
    let mut c = bytes.len() as i32;
    for w in bytes.chunks_exact(4) {
        let a0 = i32::from(i16::from_le_bytes([w[0], w[1]]));
        let mut a2 = i32::from(i16::from_le_bytes([w[2], w[3]]));
        c = c.wrapping_add(a0);
        a2 ^= c.wrapping_shl(5);
        a2 = a2.wrapping_shl(11);
        c ^= a2;
        c = c.wrapping_add(c >> 11);
    }
    c ^= c.wrapping_shl(3);
    c = c.wrapping_add(c >> 5);
    c ^= c.wrapping_shl(4);
    c = c.wrapping_add(c >> 17);
    c ^= c.wrapping_shl(25);
    c = c.wrapping_add(c >> 6);
    c as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    #[test]
    fn freetrack_signs_and_units() {
        let v = freetrack_pose(&Pose::new(90.0, 90.0, 90.0, 1.0, 2.0, 3.0));
        assert_eq!(v, [-FRAC_PI_2, -FRAC_PI_2, FRAC_PI_2, 10.0, 20.0, 30.0]);
    }

    #[test]
    fn tir_scaling() {
        let d = tir_data(&Pose::new(90.0, -45.0, 18.0, 25.0, -5.0, 50.0), 7, true);
        let near = |a: f32, b: f64| assert!((f64::from(a) - b).abs() < 0.01, "{a} != {b}");
        near(d.yaw, -16383.0 / 2.0);
        near(d.pitch, 16383.0 / 4.0);
        near(d.roll, 1638.3);
        near(d.tx, 16383.0 / 2.0);
        near(d.ty, -1638.3);
        near(d.tz, 16383.0);
        assert_eq!((d.status, d.frame), (NP_STATUS_OK, 7));
    }

    #[test]
    fn tir_clamps() {
        let d = tir_data(&Pose::new(720.0, -720.0, 720.0, 1e6, -1e6, 1e6), 0, false);
        assert_eq!((d.yaw, d.pitch, d.roll), (-16383.0, 16383.0, 16383.0));
        assert_eq!((d.tx, d.ty, d.tz), (16383.0, -16383.0, 16383.0));
        assert_eq!(d.status, NP_STATUS_DISABLED);
    }

    #[test]
    fn checksum_matches_reference_c() {
        let mut bytes = [0u8; 68];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (i * 37 + 11) as u8;
        }
        assert_eq!(checksum(&bytes), REFERENCE);
    }

    /// Output of opentrack's C `cksum` for the same input.
    const REFERENCE: u32 = 1_205_512_305;
}

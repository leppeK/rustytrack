use crate::config::{AxisConfig, MappingConfig};
use crate::curve::CompiledCurve;
use rt_core::{Axis, Mat3, Pose, Vec3};

type Mapped = Pose;

struct CompiledAxis {
    enabled: bool,
    invert: bool,
    pos: CompiledCurve,
    neg: Option<CompiledCurve>,
    offset: f64,
    limit: Option<f64>,
}

impl CompiledAxis {
    fn new(c: &AxisConfig) -> Self {
        Self {
            enabled: c.enabled,
            invert: c.invert,
            pos: c.curve.compile(),
            neg: c.curve_neg.as_ref().map(|n| n.compile()),
            offset: c.offset,
            limit: c.limit.map(f64::abs),
        }
    }

    fn apply(&self, v: f64) -> f64 {
        if !self.enabled {
            return 0.0;
        }
        let v = if self.invert { -v } else { v };
        let out = if v >= 0.0 {
            self.pos.eval(v)
        } else {
            match &self.neg {
                Some(neg) => -neg.eval(-v),
                None => -self.pos.eval(-v),
            }
        };
        let out = out + self.offset;
        match self.limit {
            Some(l) => out.clamp(-l, l),
            None => out,
        }
    }
}

/// Applies centering, relative translation and per-axis mapping to raw poses.
///
/// Call [`Mapper::center`] to set the zero pose. Until then, the identity
/// (no offset) is used. `map` does not allocate.
pub struct Mapper {
    config: MappingConfig,
    axes: [CompiledAxis; 6],
    center_rot: Mat3,
    center_pos: Vec3,
}

impl Mapper {
    pub fn new(config: MappingConfig) -> Self {
        let axes = Axis::ALL.map(|a| CompiledAxis::new(config.axis(a)));
        Self {
            config,
            axes,
            center_rot: IDENTITY,
            center_pos: [0.0; 3],
        }
    }

    /// Replace curves/limits while keeping the current centre.
    pub fn set_config(&mut self, config: MappingConfig) {
        self.axes = Axis::ALL.map(|a| CompiledAxis::new(config.axis(a)));
        self.config = config;
    }

    pub fn config(&self) -> &MappingConfig {
        &self.config
    }

    /// Sets the current raw pose as the zero reference.
    pub fn center(&mut self, raw: &Pose) {
        self.center_rot = rot_from_angles(raw.yaw(), raw.pitch(), raw.roll());
        self.center_pos = [raw.x(), raw.y(), raw.z()];
    }

    pub fn map(&self, raw: &Pose) -> Mapped {
        let r_raw = rot_from_angles(raw.yaw(), raw.pitch(), raw.roll());
        // World-frame delta: turning after centring while looking slightly
        // down stays a pure yaw instead of leaking into roll.
        let r_rel = mat_mul(&r_raw, &transpose(&self.center_rot));
        let (yaw, pitch, roll) = angles_from_rot(&r_rel);

        let t = [
            raw.x() - self.center_pos[0],
            raw.y() - self.center_pos[1],
            raw.z() - self.center_pos[2],
        ];
        let t = if self.config.relative_translation {
            // The rotation helpers use forward = -Z, rt-core uses forward = +Z.
            let m = mat_mul(&rot_y(-yaw), &rot_x(pitch));
            let r = mat_vec(&transpose(&m), &[t[0], t[1], -t[2]]);
            [r[0], r[1], -r[2]]
        } else {
            t
        };

        let values = [yaw, pitch, roll, t[0], t[1], t[2]];
        let mut out = [0.0; 6];
        for (i, o) in out.iter_mut().enumerate() {
            *o = self.axes[i].apply(values[i]);
        }
        // Uses the output yaw: what the game shows, after curves.
        out[Axis::X as usize] *= self.config.rear_view_x.factor(out[Axis::Yaw as usize]);
        Pose(out)
    }
}

const IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn rot_x(angle_deg: f64) -> Mat3 {
    let (s, c) = angle_deg.to_radians().sin_cos();
    [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]
}

/// Rotation about Y by an angle in degrees.
fn rot_y(angle_deg: f64) -> Mat3 {
    let (s, c) = angle_deg.to_radians().sin_cos();
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

fn rot_z(angle_deg: f64) -> Mat3 {
    let (s, c) = angle_deg.to_radians().sin_cos();
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
}

/// `R = Ry(-yaw) * Rx(pitch) * Rz(-roll)`, the YXZ intrinsic convention with
/// the sign conventions documented in the crate root.
fn rot_from_angles(yaw: f64, pitch: f64, roll: f64) -> Mat3 {
    mat_mul(&mat_mul(&rot_y(-yaw), &rot_x(pitch)), &rot_z(-roll))
}

/// Inverse of [`rot_from_angles`] (yaw, pitch, roll in degrees).
fn angles_from_rot(r: &Mat3) -> (f64, f64, f64) {
    let pitch = (-r[1][2]).clamp(-1.0, 1.0).asin().to_degrees();
    let yaw = -r[0][2].atan2(r[2][2]).to_degrees();
    let roll = -r[1][0].atan2(r[1][1]).to_degrees();
    (yaw, pitch, roll)
}

fn mat_mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, o) in row.iter_mut().enumerate() {
            *o = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

fn transpose(a: &Mat3) -> Mat3 {
    [
        [a[0][0], a[1][0], a[2][0]],
        [a[0][1], a[1][1], a[2][1]],
        [a[0][2], a[1][2], a[2][2]],
    ]
}

fn mat_vec(a: &Mat3, v: &Vec3) -> Vec3 {
    [
        a[0][0] * v[0] + a[0][1] * v[1] + a[0][2] * v[2],
        a[1][0] * v[0] + a[1][1] * v[1] + a[1][2] * v[2],
        a[2][0] * v[0] + a[2][1] * v[1] + a[2][2] * v[2],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::Curve;

    fn assert_pose_near(a: &Pose, b: &Pose, eps: f64) {
        for i in 0..6 {
            assert!((a.0[i] - b.0[i]).abs() < eps, "axis {i}: {a:?} vs {b:?}");
        }
    }

    #[test]
    fn angles_roundtrip() {
        for &(y, p, r) in &[(30.0, 10.0, -20.0), (-170.0, -45.0, 80.0), (0.0, 0.0, 0.0)] {
            let (yy, pp, rr) = angles_from_rot(&rot_from_angles(y, p, r));
            assert!((yy - y).abs() < 1e-9 && (pp - p).abs() < 1e-9 && (rr - r).abs() < 1e-9);
        }
    }

    #[test]
    fn centering_pure_yaw_is_subtraction() {
        let mut m = Mapper::new(MappingConfig::default());
        m.center(&Pose::new(30.0, 0.0, 0.0, 0.0, 0.0, 0.0));
        let out = m.map(&Pose::new(50.0, 0.0, 0.0, 0.0, 0.0, 0.0));
        assert!((out.yaw() - 20.0).abs() < 1e-9);
        assert!(out.pitch().abs() < 1e-9 && out.roll().abs() < 1e-9);
    }

    #[test]
    fn centering_while_pitched_keeps_yaw_pure() {
        let mut m = Mapper::new(MappingConfig::default());
        m.center(&Pose::new(10.0, 5.0, 0.0, 0.0, 0.0, 0.0));
        let out = m.map(&Pose::new(35.0, 5.0, 0.0, 0.0, 0.0, 0.0));
        assert_pose_near(&out, &Pose::new(25.0, 0.0, 0.0, 0.0, 0.0, 0.0), 1e-9);
    }

    #[test]
    fn centering_combined_angles_is_zero_at_center() {
        let mut m = Mapper::new(MappingConfig::default());
        let center = Pose::new(25.0, -12.0, 8.0, 3.0, -4.0, 10.0);
        m.center(&center);
        let out = m.map(&center);
        assert_pose_near(&out, &Pose::ZERO, 1e-9);
    }

    #[test]
    fn uncentered_passes_through() {
        let m = Mapper::new(MappingConfig::default());
        let p = Pose::new(10.0, -5.0, 2.0, 1.0, 2.0, 3.0);
        assert_pose_near(&m.map(&p), &p, 1e-9);
    }

    #[test]
    fn relative_translation_rotates_into_head_frame() {
        let cfg = MappingConfig {
            relative_translation: true,
            ..Default::default()
        };
        let mut m = Mapper::new(cfg);
        m.center(&Pose::ZERO);
        // Head turned 90 degrees right; a world-space +X (right) move then lies
        // along the head's forward axis (+Z in rt-core).
        let out = m.map(&Pose::new(90.0, 0.0, 0.0, 5.0, 0.0, 0.0));
        assert!(out.x().abs() < 1e-9);
        assert!((out.z() - 5.0).abs() < 1e-9, "{out:?}");
    }

    #[test]
    fn relative_translation_forward_stays_forward() {
        let cfg = MappingConfig {
            relative_translation: true,
            ..Default::default()
        };
        let m = Mapper::new(cfg);
        // Looking up 90 degrees: moving the head up is moving along the gaze.
        let out = m.map(&Pose::new(0.0, 90.0, 0.0, 0.0, 5.0, 0.0));
        assert!(out.y().abs() < 1e-9);
        assert!((out.z() - 5.0).abs() < 1e-9, "{out:?}");
    }

    #[test]
    fn rear_view_x_uses_output_yaw() {
        use crate::RearView;
        let mut cfg = MappingConfig {
            rear_view_x: RearView::Flip,
            ..Default::default()
        };
        // 4x yaw: 30 degrees of head turn is 120 degrees in game.
        cfg.yaw.curve = Curve::new(vec![[0.0, 0.0], [45.0, 180.0]]);
        let m = Mapper::new(cfg.clone());
        let x = |m: &Mapper, yaw| m.map(&Pose::new(yaw, 0.0, 0.0, 2.0, 0.0, 0.0)).x();
        assert_eq!(x(&m, 0.0), 2.0);
        assert_eq!(x(&m, 20.0), 2.0); // 80 degrees in game
        assert_eq!(x(&m, 30.0), -2.0); // 120 degrees in game
        assert_eq!(x(&m, -30.0), -2.0);

        cfg.rear_view_x = RearView::Smooth;
        let m = Mapper::new(cfg.clone());
        assert!((x(&m, 22.5) - 0.0).abs() < 1e-9); // 90 degrees in game
        assert!((x(&m, 45.0) + 2.0).abs() < 1e-9); // 180 degrees in game

        cfg.rear_view_x = RearView::Off;
        assert_eq!(x(&Mapper::new(cfg), 45.0), 2.0);
    }

    #[test]
    fn disabled_axis_is_zero() {
        let mut cfg = MappingConfig::default();
        cfg.yaw.enabled = false;
        let m = Mapper::new(cfg);
        assert_eq!(m.map(&Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0)).yaw(), 0.0);
    }

    #[test]
    fn invert_flips_sign() {
        let mut cfg = MappingConfig::default();
        cfg.pitch.invert = true;
        let m = Mapper::new(cfg);
        assert!((m.map(&Pose::new(0.0, 7.0, 0.0, 0.0, 0.0, 0.0)).pitch() + 7.0).abs() < 1e-9);
    }

    #[test]
    fn curve_applies_with_sign_and_offset() {
        let mut cfg = MappingConfig::default();
        cfg.yaw.curve = Curve::new(vec![[0.0, 0.0], [10.0, 20.0]]);
        cfg.yaw.offset = 1.0;
        let m = Mapper::new(cfg);
        let pos = m.map(&Pose::new(5.0, 0.0, 0.0, 0.0, 0.0, 0.0)).yaw();
        let neg = m.map(&Pose::new(-5.0, 0.0, 0.0, 0.0, 0.0, 0.0)).yaw();
        assert!((pos - 11.0).abs() < 1e-9);
        assert!((neg + 9.0).abs() < 1e-9);
    }

    #[test]
    fn asymmetric_curve() {
        let mut cfg = MappingConfig::default();
        cfg.roll.curve = Curve::new(vec![[0.0, 0.0], [10.0, 10.0]]);
        cfg.roll.curve_neg = Some(Curve::new(vec![[0.0, 0.0], [10.0, 5.0]]));
        let m = Mapper::new(cfg);
        let pos = m.map(&Pose::new(0.0, 0.0, 10.0, 0.0, 0.0, 0.0)).roll();
        let neg = m.map(&Pose::new(0.0, 0.0, -10.0, 0.0, 0.0, 0.0)).roll();
        assert!((pos - 10.0).abs() < 1e-9);
        assert!((neg + 5.0).abs() < 1e-9);
    }

    #[test]
    fn limit_clamps_both_sides() {
        let mut cfg = MappingConfig::default();
        cfg.x.limit = Some(4.0);
        let m = Mapper::new(cfg);
        assert_eq!(m.map(&Pose::new(0.0, 0.0, 0.0, 9.0, 0.0, 0.0)).x(), 4.0);
        assert_eq!(m.map(&Pose::new(0.0, 0.0, 0.0, -9.0, 0.0, 0.0)).x(), -4.0);
    }

    #[test]
    fn toml_roundtrip() {
        let mut cfg = MappingConfig {
            relative_translation: true,
            ..Default::default()
        };
        cfg.yaw.curve = Curve::new(vec![[0.0, 0.0], [45.0, 60.0]]);
        cfg.yaw.curve_neg = Some(Curve::new(vec![[0.0, 0.0], [45.0, 30.0]]));
        cfg.pitch.invert = true;
        cfg.z.limit = Some(5.0);
        cfg.z.offset = 1.5;
        let text = toml::to_string(&cfg).unwrap();
        let back: MappingConfig = toml::from_str(&text).unwrap();
        assert_eq!(back, cfg);
    }

    #[test]
    fn toml_defaults_fill_missing_axes() {
        let cfg: MappingConfig = toml::from_str("[yaw]\ninvert = true\n").unwrap();
        assert!(cfg.yaw.invert && cfg.yaw.enabled);
        assert!(cfg.pitch.enabled);
    }
}

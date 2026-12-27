//! Accela filter, ported from opentrack's `filter-accela`.
//!
//! Original: Copyright (c) 2012-2016 Stanislaw Halik, ISC licence
//! (<https://github.com/opentrack/opentrack/blob/master/filter-accela/ftnoir_filter_accela.cpp>).
//!
//! Per update, each axis group (rotation or translation) takes the change
//! since the last output, subtracts a deadzone, divides by a smoothing
//! factor, and feeds the vector length into a speed-gain curve. The gain is
//! split across the group's axes in proportion to their absolute deltas and
//! multiplied by `dt`. Deviation: the gain curve is interpolated linearly
//! between the same control points opentrack uses, not with its spline.

use crate::{axis_delta, sign, wrap_deg};
use rt_core::{Filter, Pose};
use serde::{Deserialize, Serialize};

/// Speed-gain control points `(|delta| / smoothing, gain)`, ascending in x.
const ROT_GAINS: [(f64, f64); 7] = [
    (0.5, 0.4),
    (1.0, 1.5),
    (1.5, 8.0),
    (2.5, 35.0),
    (5.0, 100.0),
    (8.0, 200.0),
    (9.0, 300.0),
];

const POS_GAINS: [(f64, f64); 11] = [
    (0.0, 0.0),
    (0.33, 0.375),
    (0.66, 0.75),
    (1.33, 2.25),
    (1.66, 4.5),
    (2.0, 7.5),
    (3.0, 24.0),
    (5.0, 60.0),
    (7.0, 110.0),
    (8.0, 150.0),
    (9.0, 200.0),
];

/// Smoothing and deadzone for one axis group.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccelaAxisConfig {
    /// Divisor applied to the delta; larger values respond more slowly.
    pub smoothing: f64,
    /// Change below this magnitude is ignored (same units as the axis).
    pub deadzone: f64,
}

/// Accela configuration; defaults match opentrack.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccelaConfig {
    pub rot: AccelaAxisConfig,
    pub pos: AccelaAxisConfig,
}

impl Default for AccelaAxisConfig {
    fn default() -> Self {
        Self {
            smoothing: 1.0,
            deadzone: 0.1,
        }
    }
}

impl Default for AccelaConfig {
    fn default() -> Self {
        Self {
            rot: AccelaAxisConfig {
                smoothing: 1.5,
                deadzone: 0.03,
            },
            pos: AccelaAxisConfig::default(),
        }
    }
}

pub struct Accela {
    config: AccelaConfig,
    last: Pose,
    initialized: bool,
}

impl Accela {
    pub fn new(config: AccelaConfig) -> Self {
        Self {
            config,
            last: Pose::ZERO,
            initialized: false,
        }
    }
}

/// Piecewise-linear lookup over ascending `(x, y)` points, clamped at both ends.
fn interpolate(table: &[(f64, f64)], x: f64) -> f64 {
    let (first, last) = (table[0], table[table.len() - 1]);
    if x <= first.0 {
        return first.1;
    }
    if x >= last.0 {
        return last.1;
    }
    for w in table.windows(2) {
        let (x0, y0) = w[0];
        let (x1, y1) = w[1];
        if x <= x1 {
            let t = (x - x0) / (x1 - x0);
            return y0 + t * (y1 - y0);
        }
    }
    last.1
}

/// Applies the gain for one axis group. `deltas` are already dead-zoned and
/// scaled; the returned values are per-axis speeds (before `dt`).
fn group_speeds(deltas: &[f64], table: &[(f64, f64)], out: &mut [f64]) {
    let dist = deltas.iter().map(|d| d * d).sum::<f64>().sqrt();
    let gain = interpolate(table, dist);
    let mut norm = [0.0; 3];
    let mut total = 0.0;
    if dist > 1e-6 {
        for (n, d) in norm.iter_mut().zip(deltas) {
            *n = (d.abs() / dist).clamp(0.0, 1.0);
            total += *n;
        }
    }
    for ((o, n), d) in out.iter_mut().zip(norm).zip(deltas) {
        *o = if total > 1e-6 {
            sign(*d) * (n / total) * gain
        } else {
            0.0
        };
    }
}

impl Filter for Accela {
    fn filter(&mut self, input: &Pose, dt: f64) -> Pose {
        if !self.initialized {
            self.last = *input;
            self.initialized = true;
            return self.last;
        }

        let mut deltas = [0.0; 3];
        let mut speeds = [0.0; 3];
        let groups = [
            (0usize, self.config.rot, &ROT_GAINS[..]),
            (3usize, self.config.pos, &POS_GAINS[..]),
        ];
        let mut raw = [0.0; 3];
        let mut out = self.last;
        for (start, cfg, table) in groups {
            for (k, dk) in deltas.iter_mut().enumerate() {
                let i = start + k;
                let d = if i < 3 {
                    axis_delta(i, self.last.0[i], input.0[i])
                } else {
                    input.0[i] - self.last.0[i]
                };
                raw[k] = d;
                let d = if d.abs() > cfg.deadzone {
                    d - sign(d) * cfg.deadzone
                } else {
                    0.0
                };
                *dk = d / cfg.smoothing;
            }
            group_speeds(&deltas, table, &mut speeds);
            for (k, speed) in speeds.iter().enumerate() {
                let i = start + k;
                // Never step past the input (avoids oscillation at low rates).
                let step = (speed * dt).clamp(-raw[k].abs(), raw[k].abs());
                out.0[i] = self.last.0[i] + step;
                if i < 3 {
                    out.0[i] = wrap_deg(out.0[i]);
                }
            }
        }
        self.last = out;
        out
    }

    fn reset(&mut self) {
        self.initialized = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_converges() {
        let mut f = Accela::new(AccelaConfig::default());
        f.filter(&Pose::ZERO, 0.01);
        let input = Pose::new(10.0, 0.0, 0.0, 5.0, 0.0, 0.0);
        let mut out = Pose::ZERO;
        for _ in 0..3000 {
            out = f.filter(&input, 0.01);
        }
        assert!((out.yaw() - 10.0).abs() < 0.15, "yaw {}", out.yaw());
        assert!((out.x() - 5.0).abs() < 0.15, "x {}", out.x());
    }

    #[test]
    fn constant_input_stays_constant() {
        let mut f = Accela::new(AccelaConfig::default());
        let p = Pose::new(-170.0, 3.0, 4.0, 1.0, 2.0, 3.0);
        for _ in 0..100 {
            assert_eq!(f.filter(&p, 0.01), p);
        }
    }

    #[test]
    fn deadzone_holds_small_jitter() {
        let mut f = Accela::new(AccelaConfig::default());
        let base = Pose::new(5.0, 2.0, -1.0, 1.0, 1.0, 1.0);
        let first = f.filter(&base, 0.01);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        for _ in 0..1000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let j = (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0;
            let jittered = Pose::new(
                base.yaw() + 0.02 * j,
                base.pitch() - 0.02 * j,
                base.roll() + 0.02 * j,
                base.x() + 0.05 * j,
                base.y() - 0.05 * j,
                base.z() + 0.05 * j,
            );
            assert_eq!(f.filter(&jittered, 0.01), first);
        }
    }

    #[test]
    fn rotation_wraps_at_180() {
        let mut f = Accela::new(AccelaConfig::default());
        f.filter(&Pose::new(179.0, 0.0, 0.0, 0.0, 0.0, 0.0), 0.01);
        let out = f.filter(&Pose::new(-179.0, 0.0, 0.0, 0.0, 0.0, 0.0), 0.01);
        assert!(out.yaw().abs() > 178.0, "yaw {}", out.yaw());
    }

    #[test]
    fn larger_dt_makes_more_progress() {
        let input = Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let mut small = Accela::new(AccelaConfig::default());
        let mut big = Accela::new(AccelaConfig::default());
        small.filter(&Pose::ZERO, 0.01);
        big.filter(&Pose::ZERO, 0.01);
        assert!(big.filter(&input, 0.1).yaw() > small.filter(&input, 0.01).yaw());
    }

    #[test]
    fn reset_passes_input_through() {
        let mut f = Accela::new(AccelaConfig::default());
        f.filter(&Pose::ZERO, 0.01);
        f.filter(&Pose::new(5.0, 0.0, 0.0, 0.0, 0.0, 0.0), 0.01);
        f.reset();
        let p = Pose::new(42.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        assert_eq!(f.filter(&p, 0.01), p);
    }
}

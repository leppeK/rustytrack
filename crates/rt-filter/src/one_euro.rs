//! One Euro filter (Casiez, Roussel & Vogel, CHI 2012), applied per axis.

use rt_core::{Filter, Pose};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

/// Parameters for one group of axes (rotation or translation).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OneEuroParams {
    /// Minimum cutoff frequency in Hz; lower means more smoothing at rest.
    pub min_cutoff: f64,
    /// Speed coefficient; higher reduces lag during fast movement.
    pub beta: f64,
    /// Cutoff frequency in Hz for the derivative estimate.
    pub d_cutoff: f64,
}

impl Default for OneEuroParams {
    fn default() -> Self {
        Self {
            min_cutoff: 1.0,
            beta: 0.1,
            d_cutoff: 1.0,
        }
    }
}

/// One Euro configuration with separate parameters for rotation and translation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OneEuroConfig {
    pub rot: OneEuroParams,
    pub pos: OneEuroParams,
}

pub struct OneEuro {
    config: OneEuroConfig,
    x: Pose,
    dx: [f64; 6],
    initialized: bool,
}

impl OneEuro {
    pub fn new(config: OneEuroConfig) -> Self {
        Self {
            config,
            x: Pose::ZERO,
            dx: [0.0; 6],
            initialized: false,
        }
    }
}

/// Smoothing factor of a first-order low-pass with cutoff `cutoff` Hz.
fn smoothing_factor(cutoff: f64, dt: f64) -> f64 {
    let tau = 1.0 / (TAU * cutoff.max(1e-9));
    1.0 / (1.0 + tau / dt)
}

impl Filter for OneEuro {
    fn filter(&mut self, input: &Pose, dt: f64) -> Pose {
        if !self.initialized {
            self.x = *input;
            self.dx = [0.0; 6];
            self.initialized = true;
            return self.x;
        }
        let dt = dt.max(1e-9);
        for i in 0..6 {
            let p = if i < 3 {
                self.config.rot
            } else {
                self.config.pos
            };
            let raw_dx = crate::axis_delta(i, self.x.0[i], input.0[i]) / dt;
            let a_d = smoothing_factor(p.d_cutoff, dt);
            let dx = a_d * raw_dx + (1.0 - a_d) * self.dx[i];
            self.dx[i] = dx;
            let cutoff = p.min_cutoff + p.beta * dx.abs();
            let a = smoothing_factor(cutoff, dt);
            let v = self.x.0[i] + a * crate::axis_delta(i, self.x.0[i], input.0[i]);
            self.x.0[i] = if i < 3 { crate::wrap_deg(v) } else { v };
        }
        self.x
    }

    fn reset(&mut self) {
        self.initialized = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic xorshift64* generator with Box-Muller Gaussian samples.
    struct Rng(u64);

    impl Rng {
        fn uniform(&mut self) -> f64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            let v = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D);
            (v >> 11) as f64 / (1u64 << 53) as f64
        }

        fn gauss(&mut self) -> f64 {
            let u1 = self.uniform().max(1e-12);
            let u2 = self.uniform();
            (-2.0 * u1.ln()).sqrt() * (TAU * u2).cos()
        }
    }

    fn filter_with(config: OneEuroConfig) -> OneEuro {
        OneEuro::new(config)
    }

    #[test]
    fn step_converges() {
        let mut f = filter_with(OneEuroConfig::default());
        f.filter(&Pose::ZERO, 0.01);
        let input = Pose::new(10.0, 0.0, 0.0, 5.0, 0.0, 0.0);
        let mut out = Pose::ZERO;
        for _ in 0..2000 {
            out = f.filter(&input, 0.01);
        }
        assert!((out.yaw() - 10.0).abs() < 1e-3);
        assert!((out.x() - 5.0).abs() < 1e-3);
    }

    #[test]
    fn constant_input_stays_constant() {
        let mut f = filter_with(OneEuroConfig::default());
        let p = Pose::new(179.0, -20.0, 5.0, 1.0, -2.0, 3.0);
        for _ in 0..100 {
            let out = f.filter(&p, 0.01);
            for i in 0..6 {
                assert!((out.0[i] - p.0[i]).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn noise_is_reduced() {
        let mut f = filter_with(OneEuroConfig {
            rot: OneEuroParams {
                min_cutoff: 0.5,
                beta: 0.0,
                d_cutoff: 1.0,
            },
            pos: OneEuroParams::default(),
        });
        let mut rng = Rng(0x1234_5678_9abc_def1);
        let n = 3000;
        let (mut raw_sq, mut out_sq) = (0.0, 0.0);
        for k in 0..n {
            let noise = rng.gauss();
            let input = Pose::new(noise, 0.0, 0.0, 0.0, 0.0, 0.0);
            let out = f.filter(&input, 0.01);
            if k > 200 {
                raw_sq += noise * noise;
                out_sq += out.yaw() * out.yaw();
            }
        }
        let m = (n - 201) as f64;
        assert!((out_sq / m).sqrt() < 0.5 * (raw_sq / m).sqrt());
    }

    #[test]
    fn reset_passes_input_through() {
        let mut f = filter_with(OneEuroConfig::default());
        f.filter(&Pose::ZERO, 0.01);
        f.filter(&Pose::new(5.0, 0.0, 0.0, 0.0, 0.0, 0.0), 0.01);
        f.reset();
        let p = Pose::new(42.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        assert_eq!(f.filter(&p, 0.01), p);
    }

    #[test]
    fn larger_dt_makes_more_progress() {
        let input = Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let mut small = filter_with(OneEuroConfig::default());
        let mut big = filter_with(OneEuroConfig::default());
        small.filter(&Pose::ZERO, 0.01);
        big.filter(&Pose::ZERO, 0.01);
        let a = small.filter(&input, 0.01);
        let b = big.filter(&input, 0.1);
        assert!(b.yaw() > a.yaw());
    }
}

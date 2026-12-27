use rt_core::{Filter, Pose};
use serde::{Deserialize, Serialize};

/// Sample interval the `alpha_*` weights refer to.
const REFERENCE_DT: f64 = 0.01;

/// Exponential moving average configuration.
///
/// `alpha_*` is the blend weight for one 10 ms (100 Hz) step. The weight is
/// scaled to the actual `dt`, so a longer step makes proportionally more
/// progress towards the input.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EwmaConfig {
    pub alpha_rot: f64,
    pub alpha_pos: f64,
}

impl Default for EwmaConfig {
    fn default() -> Self {
        Self {
            alpha_rot: 0.5,
            alpha_pos: 0.5,
        }
    }
}

pub struct Ewma {
    config: EwmaConfig,
    state: Pose,
    initialized: bool,
}

impl Ewma {
    pub fn new(config: EwmaConfig) -> Self {
        Self {
            config,
            state: Pose::ZERO,
            initialized: false,
        }
    }
}

impl Filter for Ewma {
    fn filter(&mut self, input: &Pose, dt: f64) -> Pose {
        if !self.initialized {
            self.state = *input;
            self.initialized = true;
            return self.state;
        }
        for i in 0..6 {
            let alpha = if i < 3 {
                self.config.alpha_rot
            } else {
                self.config.alpha_pos
            };
            let alpha = alpha.clamp(0.0, 1.0);
            let k = 1.0 - (1.0 - alpha).powf(dt / REFERENCE_DT);
            let d = crate::axis_delta(i, self.state.0[i], input.0[i]);
            let v = self.state.0[i] + k * d;
            self.state.0[i] = if i < 3 { crate::wrap_deg(v) } else { v };
        }
        self.state
    }

    fn reset(&mut self) {
        self.initialized = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step_response(f: &mut Ewma, dt: f64, steps: usize) -> Pose {
        let input = Pose::new(10.0, 0.0, 0.0, 5.0, 0.0, 0.0);
        f.filter(&Pose::ZERO, dt);
        let mut out = Pose::ZERO;
        for _ in 0..steps {
            out = f.filter(&input, dt);
        }
        out
    }

    #[test]
    fn step_converges() {
        let mut f = Ewma::new(EwmaConfig::default());
        let out = step_response(&mut f, 0.01, 200);
        assert!((out.yaw() - 10.0).abs() < 1e-6);
        assert!((out.x() - 5.0).abs() < 1e-6);
    }

    #[test]
    fn constant_input_stays_constant() {
        let mut f = Ewma::new(EwmaConfig::default());
        let p = Pose::new(-170.0, 3.0, 4.0, 1.0, 2.0, 3.0);
        for _ in 0..50 {
            assert_eq!(f.filter(&p, 0.01), p);
        }
    }

    #[test]
    fn larger_dt_makes_more_progress() {
        let mut small = Ewma::new(EwmaConfig::default());
        let mut big = Ewma::new(EwmaConfig::default());
        let a = step_response(&mut small, 0.01, 1);
        let b = step_response(&mut big, 0.05, 1);
        assert!(b.yaw() > a.yaw());
    }

    #[test]
    fn reset_passes_input_through() {
        let mut f = Ewma::new(EwmaConfig::default());
        f.filter(&Pose::ZERO, 0.01);
        f.reset();
        let p = Pose::new(42.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        assert_eq!(f.filter(&p, 0.01), p);
    }
}

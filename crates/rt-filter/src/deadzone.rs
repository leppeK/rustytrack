use crate::{axis_delta, sign, wrap_deg};
use rt_core::{Filter, Pose};
use serde::{Deserialize, Serialize};

/// Deadzone configuration. Changes smaller than the deadzone are ignored;
/// larger changes are reduced by the deadzone so output has no jump at the edge.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeadzoneConfig {
    /// Rotation deadzone in degrees.
    pub rot: f64,
    /// Translation deadzone in centimetres.
    pub pos: f64,
}

impl Default for DeadzoneConfig {
    fn default() -> Self {
        Self {
            rot: 0.03,
            pos: 0.1,
        }
    }
}

pub struct Deadzone {
    config: DeadzoneConfig,
    last: Pose,
    initialized: bool,
}

impl Deadzone {
    pub fn new(config: DeadzoneConfig) -> Self {
        Self {
            config,
            last: Pose::ZERO,
            initialized: false,
        }
    }
}

impl Filter for Deadzone {
    fn filter(&mut self, input: &Pose, _dt: f64) -> Pose {
        if !self.initialized {
            self.last = *input;
            self.initialized = true;
            return self.last;
        }
        for i in 0..6 {
            let dz = if i < 3 {
                self.config.rot
            } else {
                self.config.pos
            };
            let d = axis_delta(i, self.last.0[i], input.0[i]);
            if d.abs() > dz {
                let v = self.last.0[i] + d - sign(d) * dz;
                self.last.0[i] = if i < 3 { wrap_deg(v) } else { v };
            }
        }
        self.last
    }

    fn reset(&mut self) {
        self.initialized = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_changes_are_ignored() {
        let mut f = Deadzone::new(DeadzoneConfig { rot: 0.5, pos: 1.0 });
        f.filter(&Pose::ZERO, 0.01);
        let out = f.filter(&Pose::new(0.4, -0.4, 0.0, 0.9, 0.0, 0.0), 0.01);
        assert_eq!(out, Pose::ZERO);
    }

    #[test]
    fn large_changes_are_shifted_by_deadzone() {
        let mut f = Deadzone::new(DeadzoneConfig { rot: 0.5, pos: 1.0 });
        f.filter(&Pose::ZERO, 0.01);
        let out = f.filter(&Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0), 0.01);
        assert!((out.yaw() - 9.5).abs() < 1e-12);
    }

    #[test]
    fn reset_passes_input_through() {
        let mut f = Deadzone::new(DeadzoneConfig::default());
        f.filter(&Pose::ZERO, 0.01);
        f.reset();
        let p = Pose::new(7.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        assert_eq!(f.filter(&p, 0.01), p);
    }
}

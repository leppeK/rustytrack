//! Pose smoothing filters for rustytrack.
//!
//! All filters implement [`rt_core::Filter`]. Rotations are in degrees and
//! translations in centimetres; rotation deltas wrap at ±180°. Filters keep
//! fixed-size state and do not allocate per call after construction.

mod accela;
mod config;
mod deadzone;
mod ewma;
mod one_euro;

pub use accela::{Accela, AccelaAxisConfig, AccelaConfig};
pub use config::{FilterConfig, build};
pub use deadzone::{Deadzone, DeadzoneConfig};
pub use ewma::{Ewma, EwmaConfig};
pub use one_euro::{OneEuro, OneEuroConfig, OneEuroParams};

use rt_core::{Filter, Pose};

/// Runs filters in sequence; each filter's output is the next one's input.
/// An empty chain passes input through unchanged.
#[derive(Default)]
pub struct FilterChain(pub Vec<Box<dyn Filter>>);

impl Filter for FilterChain {
    fn filter(&mut self, input: &Pose, dt: f64) -> Pose {
        let mut pose = *input;
        for f in &mut self.0 {
            pose = f.filter(&pose, dt);
        }
        pose
    }

    fn reset(&mut self) {
        for f in &mut self.0 {
            f.reset();
        }
    }
}

/// Number of leading rotation axes in [`Pose`] (yaw, pitch, roll).
const ROT_AXES: usize = 3;

/// Wraps an angle in degrees into `[-180, 180)`.
pub(crate) fn wrap_deg(a: f64) -> f64 {
    (a + 180.0).rem_euclid(360.0) - 180.0
}

/// Signed difference `to - from` for axis `i`, wrapped for rotations.
pub(crate) fn axis_delta(i: usize, from: f64, to: f64) -> f64 {
    let d = to - from;
    if i < ROT_AXES { wrap_deg(d) } else { d }
}

/// Sign of `x` as -1.0, 0.0 or 1.0 (unlike `f64::signum`, zero maps to zero).
pub(crate) fn sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

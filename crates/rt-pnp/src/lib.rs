//! Pose estimation for 3-4 point IR models (DelanClip, TrackClip, caps).
//!
//! Nothing here allocates on the heap.
//!
//! # Model frame
//!
//! [`solve`] (without a previous pose) and [`transform_to_pose`] assume the
//! model is defined in a right-handed head frame, in cm:
//!
//! - +X: the wearer's **left** (image right in an unmirrored camera),
//! - +Y: up,
//! - +Z: forward, out of the face.
//!
//! A head looking straight into the camera therefore has the rotation
//! `diag(1, -1, -1)`.

// Negated comparisons are deliberate: NaN must take the rejecting branch.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

mod p3p;
mod pose;
mod refine;

pub use p3p::p3p;
pub use pose::transform_to_pose;
pub use refine::{refine, reprojection_rms};

use arrayvec::ArrayVec;
use nalgebra::{Matrix3, Vector3};
use rt_core::{RigidTransform, Vec3};

const SOLVE_ITERS: usize = 20;
/// Largest RMS (normalized units, ~5 px at f = 500) accepted when falling back
/// to the previous pose because P3P found nothing.
const FALLBACK_MAX_RMS: f64 = 0.01;

/// Estimate the pose of a 3+ point model from its normalized image points.
/// `bearings[i]` is the observation of `model[i]`.
///
/// P3P runs on the first three points; then one candidate is chosen:
///
/// - 4+ points: each candidate is refined on all points and the one with the
///   smallest reprojection error wins.
/// - 3 points with `prev`: the smallest rotation angle to `prev` wins.
/// - 3 points without `prev`: the candidate whose model front faces the camera
///   best wins, i.e. whose rotated model +Z axis has the most negative camera Z
///   component. This is only a heuristic: it picks the wrong mirror solution
///   for some strongly turned poses, so pass `prev` whenever possible.
///
/// If P3P finds nothing (noise near a double root), `prev` is refined instead
/// and returned if it explains the observations.
///
/// Returns `None` for fewer than 3 points, mismatched lengths or degenerate
/// input.
pub fn solve(
    model: &[Vec3],
    bearings: &[[f64; 2]],
    prev: Option<&RigidTransform>,
) -> Option<RigidTransform> {
    if model.len() < 3 || model.len() != bearings.len() {
        return None;
    }
    let m3 = [model[0], model[1], model[2]];
    if p3p::is_collinear(&m3) {
        return None;
    }
    let candidates = p3p(&m3, &[bearings[0], bearings[1], bearings[2]]);
    let run = |init: &RigidTransform| refine(model, bearings, init, SOLVE_ITERS);

    let best = if model.len() > 3 {
        let refined: ArrayVec<(f64, RigidTransform), 4> = candidates
            .iter()
            .map(|c| {
                let t = run(c);
                (reprojection_rms(model, bearings, &t), t)
            })
            .collect();
        refined
            .into_iter()
            .filter(|(e, _)| e.is_finite())
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, t)| t)
    } else if let Some(prev) = prev {
        // trace(R * Rprev^T) grows as the angle between them shrinks.
        let p = matrix(&prev.rotation);
        let closeness = |c: &RigidTransform| matrix(&c.rotation).dot(&p);
        candidates
            .iter()
            .max_by(|a, b| closeness(a).total_cmp(&closeness(b)))
            .map(run)
    } else {
        candidates
            .iter()
            .min_by(|a, b| a.rotation[2][2].total_cmp(&b.rotation[2][2]))
            .map(run)
    };

    best.or_else(|| {
        let t = run(prev?);
        (reprojection_rms(model, bearings, &t) < FALLBACK_MAX_RMS).then_some(t)
    })
}

fn vector(v: &Vec3) -> Vector3<f64> {
    Vector3::new(v[0], v[1], v[2])
}

fn matrix(m: &rt_core::Mat3) -> Matrix3<f64> {
    Matrix3::from_fn(|r, c| m[r][c])
}

fn transform(r: &Matrix3<f64>, t: &Vector3<f64>) -> RigidTransform {
    RigidTransform {
        rotation: std::array::from_fn(|i| std::array::from_fn(|j| r[(i, j)])),
        translation: [t.x, t.y, t.z],
    }
}

#[cfg(test)]
mod tests;

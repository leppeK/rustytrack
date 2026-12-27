//! Levenberg-Marquardt on reprojection error in normalized image coordinates.

use rt_core::{RigidTransform, Vec3};

use crate::math::{Mat3, Vec3 as V3, solve_spd6};
use crate::transform;

/// Root mean square 2D distance between the projected model and `bearings`, in
/// normalized units (multiply by the focal length for pixels).
///
/// Infinite for empty or mismatched input and for points behind the camera.
pub fn reprojection_rms(model: &[Vec3], bearings: &[[f64; 2]], t: &RigidTransform) -> f64 {
    if model.is_empty() || model.len() != bearings.len() {
        return f64::INFINITY;
    }
    let c = cost(model, bearings, &Mat3(t.rotation), V3(t.translation));
    (c / model.len() as f64).sqrt()
}

/// Sum of squared residuals.
fn cost(model: &[Vec3], bearings: &[[f64; 2]], r: &Mat3, t: V3) -> f64 {
    let mut sum = 0.0;
    for (m, b) in model.iter().zip(bearings) {
        let [x, y, z] = (*r * V3(*m) + t).0;
        if !(z > 0.0) {
            return f64::INFINITY;
        }
        let (du, dv) = (x / z - b[0], y / z - b[1]);
        sum += du * du + dv * dv;
    }
    sum
}

/// `JᵀJ` (lower triangle only) and `Jᵀr` of the reprojection residuals.
#[inline]
fn normal_equations(
    model: &[Vec3],
    bearings: &[[f64; 2]],
    r: &Mat3,
    t: V3,
) -> ([[f64; 6]; 6], [f64; 6]) {
    let mut jtj = [[0.0; 6]; 6];
    let mut jtr = [0.0; 6];
    for (m, b) in model.iter().zip(bearings) {
        // Rotation update is R' = exp(ω) R, so dp/dω = -[R m]x, dp/dt = I.
        let rm = *r * V3(*m);
        let [x, y, z] = (rm + t).0;
        let iz = 1.0 / z;
        let (u, v) = (x * iz, y * iz);
        let proj = [V3::new(iz, 0.0, -u * iz), V3::new(0.0, iz, -v * iz)];
        for (dp, res) in proj.into_iter().zip([u - b[0], v - b[1]]) {
            let [a, b, c] = rm.cross(dp).0;
            let [d, e, f] = dp.0;
            let jac = [a, b, c, d, e, f];
            for i in 0..6 {
                for j in 0..=i {
                    jtj[i][j] += jac[i] * jac[j];
                }
                jtr[i] += jac[i] * res;
            }
        }
    }
    (jtj, jtr)
}

/// Refine `init` by minimizing reprojection error, for at most `max_iters`
/// iterations. Needs at least 3 points.
///
/// Returns `init` unchanged if the input is too small or mismatched, or if
/// `init` puts a point behind the camera.
pub fn refine(
    model: &[Vec3],
    bearings: &[[f64; 2]],
    init: &RigidTransform,
    max_iters: usize,
) -> RigidTransform {
    if model.len() < 3 || model.len() != bearings.len() {
        return *init;
    }
    let mut r = Mat3(init.rotation);
    let mut t = V3(init.translation);
    let mut current = cost(model, bearings, &r, t);
    if !current.is_finite() {
        return *init;
    }
    let mut damping = 1e-4;

    // Only recomputed after an accepted step.
    let mut system = None;

    for _ in 0..max_iters {
        let (jtj, jtr) = *system.get_or_insert_with(|| normal_equations(model, bearings, &r, t));

        let mut a = jtj;
        for i in 0..6 {
            a[i][i] += damping * jtj[i][i].max(1e-12);
        }
        let Some(solution) = solve_spd6(a, jtr) else {
            damping *= 10.0;
            continue;
        };
        let step = solution.map(|v| -v);
        let next_r = Mat3::exp(V3::new(step[0], step[1], step[2])) * r;
        let next_t = t + V3::new(step[3], step[4], step[5]);
        let next = cost(model, bearings, &next_r, next_t);
        if next < current {
            r = next_r;
            t = next_t;
            current = next;
            system = None;
            damping = (damping * 0.1).max(1e-9);
            if step.iter().map(|v| v * v).sum::<f64>().sqrt() < 1e-10 {
                break;
            }
        } else {
            damping *= 10.0;
            if damping > 1e9 {
                break;
            }
        }
    }
    transform(&r.orthonormalize(), t)
}

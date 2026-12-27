//! Levenberg-Marquardt on reprojection error in normalized image coordinates.

use nalgebra::{Matrix3, Matrix6, Rotation3, SMatrix, Vector2, Vector3, Vector6};
use rt_core::{RigidTransform, Vec3};

use crate::{matrix, transform, vector};

/// Root mean square 2D distance between the projected model and `bearings`, in
/// normalized units (multiply by the focal length for pixels).
///
/// Infinite for empty or mismatched input and for points behind the camera.
pub fn reprojection_rms(model: &[Vec3], bearings: &[[f64; 2]], t: &RigidTransform) -> f64 {
    if model.is_empty() || model.len() != bearings.len() {
        return f64::INFINITY;
    }
    let c = cost(
        model,
        bearings,
        &matrix(&t.rotation),
        &vector(&t.translation),
    );
    (c / model.len() as f64).sqrt()
}

/// Sum of squared residuals.
fn cost(model: &[Vec3], bearings: &[[f64; 2]], r: &Matrix3<f64>, t: &Vector3<f64>) -> f64 {
    let mut sum = 0.0;
    for (m, b) in model.iter().zip(bearings) {
        let p = r * vector(m) + t;
        if !(p.z > 0.0) {
            return f64::INFINITY;
        }
        sum += (Vector2::new(p.x / p.z - b[0], p.y / p.z - b[1])).norm_squared();
    }
    sum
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
    let mut r = matrix(&init.rotation);
    let mut t = vector(&init.translation);
    let mut current = cost(model, bearings, &r, &t);
    if !current.is_finite() {
        return *init;
    }
    let mut damping = 1e-4;

    for _ in 0..max_iters {
        let mut jtj = Matrix6::<f64>::zeros();
        let mut jtr = Vector6::<f64>::zeros();
        for (m, b) in model.iter().zip(bearings) {
            // Rotation update is R' = exp(ω) R, so dp/dω = -[R m]x, dp/dt = I.
            let rm = r * vector(m);
            let p = rm + t;
            let iz = 1.0 / p.z;
            let (u, v) = (p.x * iz, p.y * iz);
            let proj = SMatrix::<f64, 2, 3>::new(iz, 0.0, -u * iz, 0.0, iz, -v * iz);
            let mut jac = SMatrix::<f64, 2, 6>::zeros();
            jac.fixed_view_mut::<2, 3>(0, 0)
                .copy_from(&(-proj * rm.cross_matrix()));
            jac.fixed_view_mut::<2, 3>(0, 3).copy_from(&proj);
            jtj += jac.transpose() * jac;
            jtr += jac.transpose() * Vector2::new(u - b[0], v - b[1]);
        }

        let mut a = jtj;
        for i in 0..6 {
            a[(i, i)] += damping * jtj[(i, i)].max(1e-12);
        }
        let Some(chol) = a.cholesky() else {
            damping *= 10.0;
            continue;
        };
        let step = -chol.solve(&jtr);
        let omega = Vector3::new(step[0], step[1], step[2]);
        let next_r = Rotation3::new(omega).matrix() * r;
        let next_t = t + Vector3::new(step[3], step[4], step[5]);
        let next = cost(model, bearings, &next_r, &next_t);
        if next < current {
            r = next_r;
            t = next_t;
            current = next;
            damping = (damping * 0.1).max(1e-9);
            if step.norm() < 1e-10 {
                break;
            }
        } else {
            damping *= 10.0;
            if damping > 1e9 {
                break;
            }
        }
    }
    transform(&r, &t)
}

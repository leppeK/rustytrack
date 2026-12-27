//! Lambda Twist P3P (Persson & Nordberg, ECCV 2018).
//!
//! With unit bearings `y_i`, the unknown depths `λ` satisfy
//! `λi² + λj² - 2 (y_i·y_j) λi λj = |x_i - x_j|²`, i.e. `λᵀ M_ij λ = a_ij`.
//! Eliminating the right-hand sides gives two homogeneous conics `D1`, `D2`.
//! A degenerate member `D0 = D1 + γ D2` of that pencil (γ a root of a cubic)
//! factors into two planes, and intersecting each with a conic yields `λ`.

use arrayvec::ArrayVec;
use nalgebra::{Matrix3, Vector3};
use rt_core::{RigidTransform, Vec3};

use crate::{transform, vector};

/// Sine of the smallest triangle angle below which a model counts as a line.
const COLLINEAR_SIN: f64 = 1e-6;
/// Largest distance-equation residual, relative to the model size.
const MAX_RESIDUAL: f64 = 1e-6;

pub(crate) fn is_collinear(model: &[Vec3; 3]) -> bool {
    let a = vector(&model[1]) - vector(&model[0]);
    let b = vector(&model[2]) - vector(&model[0]);
    // Written so that NaN counts as degenerate.
    !(a.cross(&b).norm() > COLLINEAR_SIN * a.norm() * b.norm())
}

/// All camera poses (at most four) that place `model[i]` on the ray through
/// `bearings[i]` (normalized image coordinates, z = 1) at positive depth.
///
/// Returns an empty list for collinear or non-finite input.
pub fn p3p(model: &[Vec3; 3], bearings: &[[f64; 2]; 3]) -> ArrayVec<RigidTransform, 4> {
    let mut out = ArrayVec::new();
    if is_collinear(model) || bearings.iter().flatten().any(|v| !v.is_finite()) {
        return out;
    }

    let x = model.map(|p| vector(&p));
    let y = bearings.map(|b| Vector3::new(b[0], b[1], 1.0).normalize());
    let eq = Equations {
        a: [
            (x[0] - x[1]).norm_squared(),
            (x[0] - x[2]).norm_squared(),
            (x[1] - x[2]).norm_squared(),
        ],
        b: [y[0].dot(&y[1]), y[0].dot(&y[2]), y[1].dot(&y[2])],
    };
    let [a12, a13, a23] = eq.a;
    let [b12, b13, b23] = eq.b;

    let m12 = Matrix3::new(1.0, -b12, 0.0, -b12, 1.0, 0.0, 0.0, 0.0, 0.0);
    let m13 = Matrix3::new(1.0, 0.0, -b13, 0.0, 0.0, 0.0, -b13, 0.0, 1.0);
    let m23 = Matrix3::new(0.0, 0.0, 0.0, 0.0, 1.0, -b23, 0.0, -b23, 1.0);
    let mut d1 = m12 * a23 - m23 * a12;
    let mut d2 = m13 * a23 - m23 * a13;

    // Keep the cubic's leading coefficient the larger of the two ends.
    if d2.determinant().abs() < d1.determinant().abs() {
        std::mem::swap(&mut d1, &mut d2);
    }
    let Some((gamma, e, v)) = degenerate_conic(&d1, &d2) else {
        return out;
    };
    // Intersect with whichever conic is least parallel to D0.
    let conic = if gamma.abs() <= 1.0 { d2 } else { d1 };

    // λᵀ D0 λ = e[0] (v0·λ)² + e[1] (v1·λ)² = 0.
    let s = (-e[1] / e[0]).max(0.0).sqrt();
    let x_basis = Matrix3::from_columns(&[
        x[0] - x[1],
        x[0] - x[2],
        (x[0] - x[1]).cross(&(x[0] - x[2])),
    ]);
    let Some(x_inv) = x_basis.try_inverse() else {
        return out;
    };

    for sign in [1.0, -1.0] {
        let normal = v[0] - v[1] * (sign * s);
        for lambda in intersect(&normal, &conic) {
            let Some(lambda) = eq.scale_and_polish(lambda) else {
                continue;
            };
            let p = [y[0] * lambda[0], y[1] * lambda[1], y[2] * lambda[2]];
            let y_basis = Matrix3::from_columns(&[
                p[0] - p[1],
                p[0] - p[2],
                (p[0] - p[1]).cross(&(p[0] - p[2])),
            ]);
            let r = y_basis * x_inv;
            let t = p[0] - r * x[0];
            let solution = transform(&r, &t);
            if !out.iter().any(|o| same(o, &solution)) {
                // A full list cannot happen for distinct valid roots.
                let _ = out.try_push(solution);
            }
        }
    }
    out
}

fn same(a: &RigidTransform, b: &RigidTransform) -> bool {
    let close = |a: &Vec3, b: &Vec3, tol: f64| a.iter().zip(b).all(|(a, b)| (a - b).abs() < tol);
    close(&a.translation, &b.translation, 1e-6)
        && (0..3).all(|i| close(&a.rotation[i], &b.rotation[i], 1e-7))
}

struct Equations {
    /// Squared model distances for pairs (1,2), (1,3), (2,3).
    a: [f64; 3],
    /// Cosines between the bearings of the same pairs.
    b: [f64; 3],
}

const PAIRS: [(usize, usize); 3] = [(0, 1), (0, 2), (1, 2)];

impl Equations {
    fn residual(&self, l: &Vector3<f64>) -> Vector3<f64> {
        Vector3::from_fn(|k, _| {
            let (i, j) = PAIRS[k];
            l[i] * l[i] + l[j] * l[j] - 2.0 * self.b[k] * l[i] * l[j] - self.a[k]
        })
    }

    /// Turn a direction in λ-space into depths; `None` if not a valid solution.
    fn scale_and_polish(&self, dir: Vector3<f64>) -> Option<Vector3<f64>> {
        let total: f64 = self.a.iter().sum();
        let norm = self.residual(&dir).sum() + total;
        if !(norm > 0.0) {
            return None;
        }
        let mut l = dir * (total / norm).sqrt();
        if l.sum() < 0.0 {
            l = -l;
        }

        // Gauss-Newton on the three distance equations.
        let mut res = self.residual(&l);
        for _ in 0..8 {
            let mut jac = Matrix3::zeros();
            for (k, &(i, j)) in PAIRS.iter().enumerate() {
                jac[(k, i)] = 2.0 * (l[i] - self.b[k] * l[j]);
                jac[(k, j)] = 2.0 * (l[j] - self.b[k] * l[i]);
            }
            let Some(inv) = jac.try_inverse() else { break };
            let next = l - inv * res;
            let next_res = self.residual(&next);
            if !(next_res.norm_squared() < res.norm_squared()) {
                break;
            }
            l = next;
            res = next_res;
        }

        let valid = l.iter().all(|&v| v > 0.0) && res.norm() <= MAX_RESIDUAL * total;
        valid.then_some(l)
    }
}

type Degenerate = (f64, [f64; 2], [Vector3<f64>; 2]);

/// Find γ with `det(D1 + γ D2) = 0` and the two dominant eigenpairs of that
/// matrix. Among several real roots, prefer the one whose eigenvalues most
/// clearly have opposite signs (a real pair of planes).
fn degenerate_conic(d1: &Matrix3<f64>, d2: &Matrix3<f64>) -> Option<Degenerate> {
    // Determinant with columns picked from `a` or, where `mask` is set, `b`.
    let mixed = |mask: [bool; 3]| {
        Matrix3::from_fn(|r, c| if mask[c] { d2[(r, c)] } else { d1[(r, c)] }).determinant()
    };
    let c3 = d2.determinant();
    let c2 = mixed([false, true, true]) + mixed([true, false, true]) + mixed([true, true, false]);
    let c1 =
        mixed([true, false, false]) + mixed([false, true, false]) + mixed([false, false, true]);
    let c0 = d1.determinant();

    let roots = if c3.abs() > f64::EPSILON * (c2.abs() + c1.abs() + c0.abs()) {
        cubic_roots(c2 / c3, c1 / c3, c0 / c3)
    } else {
        // Both conics are already degenerate.
        std::iter::once(0.0).collect()
    };

    let mut best: Option<(f64, Degenerate)> = None;
    for gamma in roots {
        let eig = (d1 + d2 * gamma).symmetric_eigen();
        let mut order = [0, 1, 2];
        order.sort_unstable_by(|&i, &j| {
            eig.eigenvalues[j]
                .abs()
                .total_cmp(&eig.eigenvalues[i].abs())
        });
        let [i, j, _] = order;
        let e = [eig.eigenvalues[i], eig.eigenvalues[j]];
        if !(e[0].abs() > 0.0) {
            continue;
        }
        let score = -e[1] / e[0];
        if score > -1e-8 && best.as_ref().is_none_or(|(s, _)| score > *s) {
            let v = [
                eig.eigenvectors.column(i).into_owned(),
                eig.eigenvectors.column(j).into_owned(),
            ];
            best = Some((score, (gamma, e, v)));
        }
    }
    best.map(|(_, d)| d)
}

/// Real roots of `x³ + b x² + c x + d`.
fn cubic_roots(b: f64, c: f64, d: f64) -> ArrayVec<f64, 3> {
    let f = |x: f64| ((x + b) * x + c) * x + d;
    let df = |x: f64| (3.0 * x + 2.0 * b) * x + c;

    // Depressed form t³ + p t + q with x = t - b/3.
    let p = c - b * b / 3.0;
    let q = 2.0 * b * b * b / 27.0 - b * c / 3.0 + d;
    let disc = q * q / 4.0 + p * p * p / 27.0;
    let mut roots: ArrayVec<f64, 3> = ArrayVec::new();
    if disc > 0.0 {
        let u = (-q / 2.0 - disc.sqrt().copysign(q)).cbrt();
        roots.push(u - p / (3.0 * u) - b / 3.0);
    } else if p < 0.0 {
        let m = 2.0 * (-p / 3.0).sqrt();
        let theta = (3.0 * q / (p * m)).clamp(-1.0, 1.0).acos() / 3.0;
        for k in 0..3 {
            let angle = theta - std::f64::consts::TAU * f64::from(k) / 3.0;
            roots.push(m * angle.cos() - b / 3.0);
        }
    } else {
        roots.push(-b / 3.0);
    }

    // Polish away the cancellation error of the closed form.
    for x in &mut roots {
        for _ in 0..8 {
            let next = *x - f(*x) / df(*x);
            if !(f(next).abs() < f(*x).abs()) {
                break;
            }
            *x = next;
        }
    }
    roots
}

/// Directions λ in the plane `normal·λ = 0` that satisfy `λᵀ conic λ = 0`.
fn intersect(normal: &Vector3<f64>, conic: &Matrix3<f64>) -> ArrayVec<Vector3<f64>, 2> {
    let mut out = ArrayVec::new();
    let axis = normal.iamin();
    let Some(p) = normal
        .cross(&Vector3::ith(axis, 1.0))
        .try_normalize(f64::MIN_POSITIVE)
    else {
        return out;
    };
    let q = normal.normalize().cross(&p);

    // A α² + 2 B α β + C β² = 0 for λ = α p + β q.
    let a = p.dot(&(conic * p));
    let b = p.dot(&(conic * q));
    let c = q.dot(&(conic * q));
    let disc = b * b - a * c;
    // Slightly negative means a tangent line blurred by rounding; the residual
    // check afterwards rejects anything that is not a real solution.
    if !(disc >= -1e-6 * (b * b + (a * c).abs())) {
        return out;
    }
    let k = -(b + disc.max(0.0).sqrt().copysign(b));
    for (alpha, beta) in [(k, a), (c, k)] {
        if let Some(l) = (p * alpha + q * beta).try_normalize(f64::MIN_POSITIVE) {
            out.push(l);
        }
    }
    out
}

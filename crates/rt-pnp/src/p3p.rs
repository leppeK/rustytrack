//! Lambda Twist P3P (Persson & Nordberg, ECCV 2018).
//!
//! With unit bearings `y_i`, the unknown depths `λ` satisfy
//! `λi² + λj² - 2 (y_i·y_j) λi λj = |x_i - x_j|²`, i.e. `λᵀ M_ij λ = a_ij`.
//! Eliminating the right-hand sides gives two homogeneous conics `D1`, `D2`.
//! A degenerate member `D0 = D1 + γ D2` of that pencil (γ a root of a cubic)
//! factors into two planes, and intersecting each with a conic yields `λ`.

use std::ops::Deref;

use rt_core::{RigidTransform, Vec3};

use crate::math::{Mat3, Vec3 as V3, eigenvalues_known0, eigenvectors_known0};
use crate::transform;

/// Sine of the smallest triangle angle below which a model counts as a line.
const COLLINEAR_SIN: f64 = 1e-6;
/// Largest distance-equation residual, relative to the model size.
const MAX_RESIDUAL: f64 = 1e-6;

pub(crate) fn is_collinear(model: &[Vec3; 3]) -> bool {
    let a = V3(model[1]) - V3(model[0]);
    let b = V3(model[2]) - V3(model[0]);
    // Written so that NaN counts as degenerate.
    !(a.cross(b).norm() > COLLINEAR_SIN * a.norm() * b.norm())
}

/// The poses found by [`p3p`]; dereferences to a slice.
#[derive(Debug, Clone, Copy)]
pub struct Solutions {
    items: [RigidTransform; 4],
    len: usize,
}

impl Solutions {
    fn push(&mut self, t: RigidTransform) {
        // A full list cannot happen for distinct valid roots.
        if self.len < self.items.len() {
            self.items[self.len] = t;
            self.len += 1;
        }
    }
}

impl Deref for Solutions {
    type Target = [RigidTransform];

    fn deref(&self) -> &[RigidTransform] {
        &self.items[..self.len]
    }
}

impl<'a> IntoIterator for &'a Solutions {
    type Item = &'a RigidTransform;
    type IntoIter = std::slice::Iter<'a, RigidTransform>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// All camera poses (at most four) that place `model[i]` on the ray through
/// `bearings[i]` (normalized image coordinates, z = 1) at positive depth.
///
/// Returns an empty list for collinear or non-finite input.
pub fn p3p(model: &[Vec3; 3], bearings: &[[f64; 2]; 3]) -> Solutions {
    let mut out = Solutions {
        items: [RigidTransform::IDENTITY; 4],
        len: 0,
    };
    if is_collinear(model) || bearings.iter().flatten().any(|v| !v.is_finite()) {
        return out;
    }

    let x = model.map(V3);
    let y = bearings.map(|b| V3::new(b[0], b[1], 1.0).normalize());
    let eq = Equations {
        a: [
            (x[0] - x[1]).norm_squared(),
            (x[0] - x[2]).norm_squared(),
            (x[1] - x[2]).norm_squared(),
        ],
        b: [y[0].dot(y[1]), y[0].dot(y[2]), y[1].dot(y[2])],
    };
    let [a12, a13, a23] = eq.a;
    let [b12, b13, b23] = eq.b;

    let m12 = Mat3([[1.0, -b12, 0.0], [-b12, 1.0, 0.0], [0.0; 3]]);
    let m13 = Mat3([[1.0, 0.0, -b13], [0.0; 3], [-b13, 0.0, 1.0]]);
    let m23 = Mat3([[0.0; 3], [0.0, 1.0, -b23], [0.0, -b23, 1.0]]);
    let mut d1 = m12 * a23 - m23 * a12;
    let mut d2 = m13 * a23 - m23 * a13;

    // Keep the cubic's leading coefficient the larger of the two ends.
    if d2.det().abs() < d1.det().abs() {
        std::mem::swap(&mut d1, &mut d2);
    }
    let Some((gamma, e, v)) = degenerate_conic(&d1, &d2) else {
        return out;
    };
    // Intersect with whichever conic is least parallel to D0.
    let conic = if gamma.abs() <= 1.0 { d2 } else { d1 };

    // λᵀ D0 λ = e[0] (v0·λ)² + e[1] (v1·λ)² = 0.
    let s = (-e[1] / e[0]).max(0.0).sqrt();
    let x_basis = Mat3::from_cols([x[0] - x[1], x[0] - x[2], (x[0] - x[1]).cross(x[0] - x[2])]);
    let Some(x_inv) = x_basis.try_inverse() else {
        return out;
    };

    for sign in [1.0, -1.0] {
        let normal = v[0] - v[1] * (sign * s);
        for lambda in intersect(normal, &conic).into_iter().flatten() {
            let Some(lambda) = eq.scale_and_polish(lambda) else {
                continue;
            };
            let p: [V3; 3] = std::array::from_fn(|i| y[i] * lambda.0[i]);
            let y_basis =
                Mat3::from_cols([p[0] - p[1], p[0] - p[2], (p[0] - p[1]).cross(p[0] - p[2])]);
            let r = y_basis * x_inv;
            let t = p[0] - r * x[0];
            let solution = transform(&r, t);
            if !out.iter().any(|o| same(o, &solution)) {
                out.push(solution);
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
    fn residual(&self, l: V3) -> V3 {
        V3(std::array::from_fn(|k| {
            let (i, j) = PAIRS[k];
            let (li, lj) = (l.0[i], l.0[j]);
            li * li + lj * lj - 2.0 * self.b[k] * li * lj - self.a[k]
        }))
    }

    /// Turn a direction in λ-space into depths; `None` if not a valid solution.
    fn scale_and_polish(&self, dir: V3) -> Option<V3> {
        let total: f64 = self.a.iter().sum();
        let sum = |v: V3| v.0.iter().sum::<f64>();
        let norm = sum(self.residual(dir)) + total;
        if !(norm > 0.0) {
            return None;
        }
        let mut l = dir * (total / norm).sqrt();
        if sum(l) < 0.0 {
            l = -l;
        }

        // Gauss-Newton on the three distance equations.
        let mut res = self.residual(l);
        for _ in 0..8 {
            let mut jac = Mat3([[0.0; 3]; 3]);
            for (k, &(i, j)) in PAIRS.iter().enumerate() {
                jac.0[k][i] = 2.0 * (l.0[i] - self.b[k] * l.0[j]);
                jac.0[k][j] = 2.0 * (l.0[j] - self.b[k] * l.0[i]);
            }
            let Some(inv) = jac.try_inverse() else { break };
            let next = l - inv * res;
            let next_res = self.residual(next);
            if !(next_res.norm_squared() < res.norm_squared()) {
                break;
            }
            l = next;
            res = next_res;
        }

        let valid = l.0.iter().all(|&v| v > 0.0) && res.norm() <= MAX_RESIDUAL * total;
        valid.then_some(l)
    }
}

type Degenerate = (f64, [f64; 2], [V3; 2]);

/// Find γ with `det(D1 + γ D2) = 0` and the two dominant eigenpairs of that
/// matrix. Among several real roots, prefer the one whose eigenvalues most
/// clearly have opposite signs (a real pair of planes).
fn degenerate_conic(d1: &Mat3, d2: &Mat3) -> Option<Degenerate> {
    // Determinant with rows picked from `a` or, where `mask` is set, `b`.
    let mixed = |mask: [bool; 3]| {
        Mat3(std::array::from_fn(
            |r| if mask[r] { d2.0[r] } else { d1.0[r] },
        ))
        .det()
    };
    let c3 = d2.det();
    let c2 = mixed([false, true, true]) + mixed([true, false, true]) + mixed([true, true, false]);
    let c1 =
        mixed([true, false, false]) + mixed([false, true, false]) + mixed([false, false, true]);
    let c0 = d1.det();

    let (roots, count) = if c3.abs() > f64::EPSILON * (c2.abs() + c1.abs() + c0.abs()) {
        cubic_roots(c2 / c3, c1 / c3, c0 / c3)
    } else {
        // Both conics are already degenerate.
        ([0.0; 3], 1)
    };

    let mut best: Option<(f64, f64, Mat3, [f64; 2])> = None;
    for &gamma in &roots[..count] {
        let d0 = *d1 + *d2 * gamma;
        let e = eigenvalues_known0(&d0);
        if !(e[0].abs() > 0.0) {
            continue;
        }
        let score = -e[1] / e[0];
        if score > -1e-8 && best.as_ref().is_none_or(|(s, ..)| score > *s) {
            best = Some((score, gamma, d0, e));
        }
    }
    let (_, gamma, d0, e) = best?;
    Some((gamma, e, eigenvectors_known0(&d0, e)?))
}

/// Real roots of `x³ + b x² + c x + d`.
fn cubic_roots(b: f64, c: f64, d: f64) -> ([f64; 3], usize) {
    let f = |x: f64| ((x + b) * x + c) * x + d;
    let df = |x: f64| (3.0 * x + 2.0 * b) * x + c;

    // Depressed form t³ + p t + q with x = t - b/3.
    let p = c - b * b / 3.0;
    let q = 2.0 * b * b * b / 27.0 - b * c / 3.0 + d;
    let disc = q * q / 4.0 + p * p * p / 27.0;
    let mut roots = [-b / 3.0; 3];
    let mut count = 1;
    if disc > 0.0 {
        let u = (-q / 2.0 - disc.sqrt().copysign(q)).cbrt();
        roots[0] = u - p / (3.0 * u) - b / 3.0;
    } else if p < 0.0 {
        let m = 2.0 * (-p / 3.0).sqrt();
        let theta = (3.0 * q / (p * m)).clamp(-1.0, 1.0).acos() / 3.0;
        for (k, root) in (0..).zip(&mut roots) {
            let angle = theta - std::f64::consts::TAU * f64::from(k) / 3.0;
            *root = m * angle.cos() - b / 3.0;
        }
        count = 3;
    }

    // Polish away the cancellation error of the closed form.
    for x in &mut roots[..count] {
        for _ in 0..8 {
            let next = *x - f(*x) / df(*x);
            if !(f(next).abs() < f(*x).abs()) {
                break;
            }
            *x = next;
        }
    }
    (roots, count)
}

/// Directions λ in the plane `normal·λ = 0` that satisfy `λᵀ conic λ = 0`.
fn intersect(normal: V3, conic: &Mat3) -> [Option<V3>; 2] {
    let Some(p) = normal.orthogonal() else {
        return [None; 2];
    };
    let q = normal.normalize().cross(p);

    // A α² + 2 B α β + C β² = 0 for λ = α p + β q.
    let a = p.dot(*conic * p);
    let b = p.dot(*conic * q);
    let c = q.dot(*conic * q);
    let disc = b * b - a * c;
    // Slightly negative means a tangent line blurred by rounding; the residual
    // check afterwards rejects anything that is not a real solution.
    if !(disc >= -1e-6 * (b * b + (a * c).abs())) {
        return [None; 2];
    }
    let k = -(b + disc.max(0.0).sqrt().copysign(b));
    [(k, a), (c, k)].map(|(alpha, beta)| (p * alpha + q * beta).try_normalize())
}

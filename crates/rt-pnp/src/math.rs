//! Just enough fixed-size linear algebra for P3P and refinement.

use std::ops::{Add, Mul, Neg, Sub};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Vec3(pub [f64; 3]);

impl Vec3 {
    #[inline]
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Self([x, y, z])
    }

    #[inline]
    pub fn dot(self, o: Self) -> f64 {
        self.0[0] * o.0[0] + self.0[1] * o.0[1] + self.0[2] * o.0[2]
    }

    #[inline]
    pub fn cross(self, o: Self) -> Self {
        let ([a, b, c], [x, y, z]) = (self.0, o.0);
        Self::new(b * z - c * y, c * x - a * z, a * y - b * x)
    }

    #[inline]
    pub fn norm_squared(self) -> f64 {
        self.dot(self)
    }

    #[inline]
    pub fn norm(self) -> f64 {
        self.norm_squared().sqrt()
    }

    #[inline]
    pub fn normalize(self) -> Self {
        self * (1.0 / self.norm())
    }

    /// `None` for zero (or vanishingly short) and NaN vectors.
    #[inline]
    pub fn try_normalize(self) -> Option<Self> {
        let n = self.norm();
        (n > f64::MIN_POSITIVE).then(|| self * (1.0 / n))
    }

    /// A unit vector orthogonal to `self`; `None` if `self` is zero.
    #[inline]
    pub fn orthogonal(self) -> Option<Self> {
        let a = self.0.map(f64::abs);
        let mut axis = [0.0; 3];
        let smallest = (1..3).fold(0, |m, i| if a[i] < a[m] { i } else { m });
        axis[smallest] = 1.0;
        self.cross(Self(axis)).try_normalize()
    }
}

impl Add for Vec3 {
    type Output = Self;
    #[inline]
    fn add(self, o: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] + o.0[i]))
    }
}

impl Sub for Vec3 {
    type Output = Self;
    #[inline]
    fn sub(self, o: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] - o.0[i]))
    }
}

impl Neg for Vec3 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self(self.0.map(|v| -v))
    }
}

impl Mul<f64> for Vec3 {
    type Output = Self;
    #[inline]
    fn mul(self, s: f64) -> Self {
        Self(self.0.map(|v| v * s))
    }
}

/// Row-major, like [`rt_core::Mat3`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Mat3(pub [[f64; 3]; 3]);

impl Mat3 {
    pub const IDENTITY: Self = Self([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);

    #[inline]
    pub fn from_rows(r: [Vec3; 3]) -> Self {
        Self(r.map(|v| v.0))
    }

    #[inline]
    pub fn from_cols(c: [Vec3; 3]) -> Self {
        Self::from_rows(c).transpose()
    }

    #[inline]
    pub fn row(&self, i: usize) -> Vec3 {
        Vec3(self.0[i])
    }

    #[inline]
    pub fn transpose(&self) -> Self {
        Self(std::array::from_fn(|i| {
            std::array::from_fn(|j| self.0[j][i])
        }))
    }

    /// The matrix `[v]x` with `[v]x w = v × w`.
    #[inline]
    pub fn skew(v: Vec3) -> Self {
        let [x, y, z] = v.0;
        Self([[0.0, -z, y], [z, 0.0, -x], [-y, x, 0.0]])
    }

    /// so(3) exponential map (Rodrigues): rotation by `|w|` radians about `w`.
    #[inline]
    pub fn exp(w: Vec3) -> Self {
        let angle = w.norm();
        if !(angle > f64::EPSILON) {
            return Self::IDENTITY;
        }
        let k = Self::skew(w * (1.0 / angle));
        Self::IDENTITY + k * angle.sin() + (k * k) * (1.0 - angle.cos())
    }

    #[inline]
    pub fn det(&self) -> f64 {
        self.row(0).dot(self.row(1).cross(self.row(2)))
    }

    #[inline]
    pub fn try_inverse(&self) -> Option<Self> {
        let [a, b, c] = [self.row(0), self.row(1), self.row(2)];
        let cof = [b.cross(c), c.cross(a), a.cross(b)];
        let det = a.dot(cof[0]);
        (det != 0.0).then(|| Self::from_cols(cof) * (1.0 / det))
    }

    /// Gram-Schmidt on the rows, to remove rounding drift from a near-rotation.
    #[inline]
    pub fn orthonormalize(&self) -> Self {
        let x = self.row(0).normalize();
        let y = (self.row(1) - x * x.dot(self.row(1))).normalize();
        Self::from_rows([x, y, x.cross(y)])
    }
}

impl Add for Mat3 {
    type Output = Self;
    #[inline]
    fn add(self, o: Self) -> Self {
        Self::from_rows(std::array::from_fn(|i| self.row(i) + o.row(i)))
    }
}

impl Sub for Mat3 {
    type Output = Self;
    #[inline]
    fn sub(self, o: Self) -> Self {
        Self::from_rows(std::array::from_fn(|i| self.row(i) - o.row(i)))
    }
}

impl Mul<f64> for Mat3 {
    type Output = Self;
    #[inline]
    fn mul(self, s: f64) -> Self {
        Self::from_rows(std::array::from_fn(|i| self.row(i) * s))
    }
}

impl Mul<Vec3> for Mat3 {
    type Output = Vec3;
    #[inline]
    fn mul(self, v: Vec3) -> Vec3 {
        Vec3(std::array::from_fn(|i| self.row(i).dot(v)))
    }
}

impl Mul for Mat3 {
    type Output = Self;
    #[inline]
    fn mul(self, o: Self) -> Self {
        let t = o.transpose();
        Self(std::array::from_fn(|i| (t * self.row(i)).0))
    }
}

/// The two possibly non-zero eigenvalues of a singular symmetric matrix, larger
/// magnitude first. They are the roots of `e² - tr(A) e + m = 0`, with `m` the
/// sum of the principal 2x2 minors (`eig3x3known0` in Persson & Nordberg,
/// "Lambda Twist", ECCV 2018, algorithm 2).
#[inline]
pub(crate) fn eigenvalues_known0(a: &Mat3) -> [f64; 2] {
    let m = &a.0;
    let half_trace = (m[0][0] + m[1][1] + m[2][2]) / 2.0;
    let minors = m[0][0] * m[1][1] - m[0][1] * m[0][1] + m[0][0] * m[2][2] - m[0][2] * m[0][2]
        + m[1][1] * m[2][2]
        - m[1][2] * m[1][2];
    let root = (half_trace * half_trace - minors).max(0.0).sqrt();
    let big = half_trace + root.copysign(half_trace);
    let small = if big == 0.0 { 0.0 } else { minors / big };
    [big, small]
}

/// Orthonormal eigenvectors belonging to `e`, as from [`eigenvalues_known0`].
///
/// Unlike the closed form of the paper, which divides by zero when an
/// eigenvector has no z component, the first is the longest cross product of
/// two rows of `A - e[0] I` and the second solves the remaining 2x2 problem.
#[inline]
pub(crate) fn eigenvectors_known0(a: &Mat3, e: [f64; 2]) -> Option<[Vec3; 2]> {
    let s = *a - Mat3::IDENTITY * e[0];
    let [r0, r1, r2] = [s.row(0), s.row(1), s.row(2)];
    let mut v0 = r0.cross(r1);
    for c in [r0.cross(r2), r1.cross(r2)] {
        if c.norm_squared() > v0.norm_squared() {
            v0 = c;
        }
    }
    let v0 = v0.try_normalize()?;

    let p = v0.orthogonal()?;
    let q = v0.cross(p);
    let (pp, pq, qq) = (p.dot(*a * p), p.dot(*a * q), q.dot(*a * q));
    let (x, y) = (pp - e[1], qq - e[1]);
    let (alpha, beta) = if x.abs() > y.abs() {
        (-pq, x)
    } else {
        (y, -pq)
    };
    let v1 = (p * alpha + q * beta).try_normalize().unwrap_or(p);
    Some([v0, v1])
}

/// Solve `A x = b` for symmetric positive definite `A` by Cholesky
/// decomposition. Only the lower triangle of `a` is read. `None` if `A` is not
/// positive definite.
#[inline]
pub(crate) fn solve_spd6(mut a: [[f64; 6]; 6], mut b: [f64; 6]) -> Option<[f64; 6]> {
    // L overwrites the lower triangle; `b` becomes L⁻¹ b, then x.
    for j in 0..6 {
        for k in 0..j {
            for i in j..6 {
                a[i][j] -= a[i][k] * a[j][k];
            }
        }
        if !(a[j][j] > 0.0) {
            return None;
        }
        let d = a[j][j].sqrt();
        for row in &mut a[j..] {
            row[j] /= d;
        }
    }
    for i in 0..6 {
        for k in 0..i {
            b[i] -= a[i][k] * b[k];
        }
        b[i] /= a[i][i];
    }
    for i in (0..6).rev() {
        for k in i + 1..6 {
            b[i] -= a[k][i] * b[k];
        }
        b[i] /= a[i][i];
    }
    Some(b)
}

#[cfg(test)]
mod tests {
    use rand::{RngExt, SeedableRng};
    use rand_chacha::ChaCha8Rng;

    use super::*;

    fn max_abs(m: &Mat3) -> f64 {
        m.0.iter().flatten().fold(0.0, |a, v| a.max(v.abs()))
    }

    fn orthonormality_error(r: &Mat3) -> f64 {
        max_abs(&(*r * r.transpose() - Mat3::IDENTITY)).max((r.det() - 1.0).abs())
    }

    fn random_vec(rng: &mut ChaCha8Rng) -> Vec3 {
        Vec3(std::array::from_fn(|_| rng.random_range(-3.0..3.0)))
    }

    #[test]
    fn rodrigues_known_rotations() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let z = Mat3::exp(Vec3::new(0.0, 0.0, FRAC_PI_2));
        let want = Mat3([[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
        assert!(max_abs(&(z - want)) < 1e-15);
        let x = Mat3::exp(Vec3::new(PI, 0.0, 0.0));
        let want = Mat3([[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]]);
        assert!(max_abs(&(x - want)) < 1e-15);
        // A third of a turn about the diagonal permutes the axes.
        let d = Mat3::exp(Vec3::new(1.0, 1.0, 1.0).normalize() * (2.0 * PI / 3.0));
        let want = Mat3([[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        assert!(max_abs(&(d - want)) < 1e-15);
        assert_eq!(Mat3::exp(Vec3([0.0; 3])), Mat3::IDENTITY);
    }

    #[test]
    fn orthonormal_after_many_compositions() {
        let mut rng = ChaCha8Rng::seed_from_u64(1);
        let mut r = Mat3::IDENTITY;
        for _ in 0..100_000 {
            r = Mat3::exp(random_vec(&mut rng)) * r;
        }
        assert!(orthonormality_error(&r) < 1e-11);
        assert!(orthonormality_error(&r.orthonormalize()) < 1e-15);
    }

    #[test]
    fn inverse() {
        let mut rng = ChaCha8Rng::seed_from_u64(2);
        for _ in 0..1000 {
            let m = Mat3::from_rows(std::array::from_fn(|_| random_vec(&mut rng)));
            if m.det().abs() > 0.1 {
                let p = m * m.try_inverse().unwrap();
                assert!(max_abs(&(p - Mat3::IDENTITY)) < 1e-11);
            }
        }
        assert!(Mat3([[1.0; 3]; 3]).try_inverse().is_none());
    }

    fn check_eigen(a: &Mat3, mut want: [f64; 2]) {
        let e = eigenvalues_known0(a);
        want.sort_by(|a, b| b.abs().total_cmp(&a.abs()));
        let scale = want[0].abs();
        // Equal magnitudes may come out in either order.
        if (want[0] + want[1]).abs() < 1e-9 * scale && (e[0] - want[0]).abs() > scale {
            want.swap(0, 1);
        }
        for (got, want) in e.iter().zip(want) {
            assert!((got - want).abs() < 1e-9 * scale, "{e:?} {want}");
        }
        let v = eigenvectors_known0(a, e).unwrap();
        for (v, e) in v.iter().zip(e) {
            assert!((*a * *v - *v * e).norm() < 1e-9 * scale);
            assert!((v.norm() - 1.0).abs() < 1e-12);
        }
        assert!(v[0].dot(v[1]).abs() < 1e-12);
    }

    #[test]
    fn eigen_random_singular_symmetric() {
        let mut rng = ChaCha8Rng::seed_from_u64(3);
        let diag = |e: [f64; 2]| Mat3([[e[0], 0.0, 0.0], [0.0, e[1], 0.0], [0.0; 3]]);
        for _ in 0..10_000 {
            let r = Mat3::exp(random_vec(&mut rng));
            let e = [rng.random_range(-10.0..10.0), rng.random_range(-10.0..10.0)];
            // Skip nearly repeated eigenvalues, whose vectors are ill defined.
            if f64::abs(e[0] - e[1]) > 0.1 {
                check_eigen(&(r * diag(e) * r.transpose()), e);
            }
        }
        // Axis-aligned, rank one and opposite pairs.
        for e in [[2.0, -1.0], [-1.0, 2.0], [3.0, 0.0], [1.0, -1.0]] {
            check_eigen(&diag(e), e);
        }
    }

    #[test]
    fn solve_6x6() {
        let mut rng = ChaCha8Rng::seed_from_u64(4);
        for _ in 0..1000 {
            let j: [[f64; 6]; 8] =
                std::array::from_fn(|_| std::array::from_fn(|_| rng.random_range(-1.0..1.0)));
            let a: [[f64; 6]; 6] = std::array::from_fn(|r| {
                std::array::from_fn(|c| {
                    j.iter().map(|row| row[r] * row[c]).sum::<f64>() + f64::from(u8::from(r == c))
                })
            });
            let want: [f64; 6] = std::array::from_fn(|_| rng.random_range(-5.0..5.0));
            let b = a.map(|row| row.iter().zip(want).map(|(a, x)| a * x).sum());
            let got = solve_spd6(a, b).unwrap();
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-10));
        }
        assert!(solve_spd6([[0.0; 6]; 6], [1.0; 6]).is_none());
        assert!(solve_spd6([[f64::NAN; 6]; 6], [1.0; 6]).is_none());
    }
}

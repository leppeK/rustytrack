use serde::{Deserialize, Serialize};

/// Monotone piecewise cubic response curve (Fritsch–Carlson) through
/// `[x_in, y_out]` control points with `x >= 0`.
///
/// Evaluation is on the magnitude of the input; the sign is restored by the
/// caller. Points are sorted by `x`. If the first point has `x > 0`, the curve
/// is anchored at `(0, 0)`. Beyond the last point the output stays at the last
/// `y`. An empty curve is the identity.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    #[serde(default)]
    pub points: Vec<[f64; 2]>,
}

impl Curve {
    pub fn new(points: Vec<[f64; 2]>) -> Self {
        Self { points }
    }

    /// Precomputes tangents so that [`CompiledCurve::eval`] does not allocate.
    pub fn compile(&self) -> CompiledCurve {
        let mut pts: Vec<[f64; 2]> = self
            .points
            .iter()
            .copied()
            .filter(|p| p[0].is_finite() && p[1].is_finite() && p[0] >= 0.0)
            .collect();
        if pts.is_empty() {
            return CompiledCurve::default();
        }
        pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut dedup: Vec<[f64; 2]> = Vec::with_capacity(pts.len() + 1);
        for p in pts {
            match dedup.last_mut() {
                Some(last) if last[0] == p[0] => *last = p,
                _ => dedup.push(p),
            }
        }
        if dedup[0][0] > 0.0 {
            dedup.insert(0, [0.0, 0.0]);
        }

        let n = dedup.len();
        let mut m = vec![0.0; n];
        if n == 1 {
            return CompiledCurve {
                xs: vec![dedup[0][0]],
                ys: vec![dedup[0][1]],
                ms: m,
            };
        }
        let d: Vec<f64> = dedup
            .windows(2)
            .map(|w| (w[1][1] - w[0][1]) / (w[1][0] - w[0][0]))
            .collect();
        m[0] = d[0];
        m[n - 1] = d[n - 2];
        for k in 1..n - 1 {
            m[k] = if d[k - 1] * d[k] <= 0.0 {
                0.0
            } else {
                (d[k - 1] + d[k]) / 2.0
            };
        }
        for k in 0..n - 1 {
            if d[k] == 0.0 {
                m[k] = 0.0;
                m[k + 1] = 0.0;
                continue;
            }
            let a = m[k] / d[k];
            let b = m[k + 1] / d[k];
            let s = a * a + b * b;
            if s > 9.0 {
                let tau = 3.0 / s.sqrt();
                m[k] = tau * a * d[k];
                m[k + 1] = tau * b * d[k];
            }
        }
        CompiledCurve {
            xs: dedup.iter().map(|p| p[0]).collect(),
            ys: dedup.iter().map(|p| p[1]).collect(),
            ms: m,
        }
    }
}

/// A [`Curve`] with precomputed tangents. Created by [`Curve::compile`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CompiledCurve {
    xs: Vec<f64>,
    ys: Vec<f64>,
    ms: Vec<f64>,
}

impl CompiledCurve {
    /// Evaluates the curve at `x >= 0`. Empty curves return `x`.
    pub fn eval(&self, x: f64) -> f64 {
        let n = self.xs.len();
        if n == 0 {
            return x;
        }
        if n == 1 || x <= self.xs[0] {
            return self.ys[0];
        }
        if x >= self.xs[n - 1] {
            return self.ys[n - 1];
        }
        let k = self.xs.partition_point(|&xi| xi <= x) - 1;
        let h = self.xs[k + 1] - self.xs[k];
        let t = (x - self.xs[k]) / h;
        let t2 = t * t;
        let t3 = t2 * t;
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        h00 * self.ys[k] + h10 * h * self.ms[k] + h01 * self.ys[k + 1] + h11 * h * self.ms[k + 1]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(c: &CompiledCurve, lo: f64, hi: f64, steps: usize) -> Vec<f64> {
        (0..=steps)
            .map(|i| c.eval(lo + (hi - lo) * i as f64 / steps as f64))
            .collect()
    }

    #[test]
    fn empty_is_identity() {
        let c = Curve::default().compile();
        assert_eq!(c.eval(3.5), 3.5);
    }

    #[test]
    fn passes_through_points_and_is_monotone() {
        let curve = Curve::new(vec![[0.0, 0.0], [10.0, 2.0], [20.0, 30.0], [40.0, 31.0]]).compile();
        for &[x, y] in &[[0.0, 0.0], [10.0, 2.0], [20.0, 30.0], [40.0, 31.0]] {
            assert!((curve.eval(x) - y).abs() < 1e-12);
        }
        let vals = sample(&curve, 0.0, 60.0, 600);
        assert!(vals.windows(2).all(|w| w[1] >= w[0] - 1e-12));
    }

    #[test]
    fn no_overshoot_on_flat_segment() {
        let curve = Curve::new(vec![[0.0, 0.0], [1.0, 1.0], [2.0, 1.0], [3.0, 5.0]]).compile();
        let vals = sample(&curve, 0.0, 3.0, 300);
        assert!(vals.iter().all(|v| (-1e-12..=5.0 + 1e-12).contains(v)));
        assert!((curve.eval(1.5) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn anchored_at_origin_and_clamps_beyond_last() {
        let curve = Curve::new(vec![[10.0, 20.0]]).compile();
        assert!((curve.eval(5.0) - 10.0).abs() < 1e-12);
        assert!((curve.eval(1000.0) - 20.0).abs() < 1e-12);
    }

    #[test]
    fn unsorted_points_are_sorted() {
        let a = Curve::new(vec![[20.0, 30.0], [10.0, 2.0]]).compile();
        let b = Curve::new(vec![[10.0, 2.0], [20.0, 30.0]]).compile();
        assert_eq!(a, b);
    }
}

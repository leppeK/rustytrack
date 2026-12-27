//! How much three image points look like a 3-point model.
//!
//! Two scale- and roll-invariant features of the ordered points
//! `[reference, M01, M02]` are compared with the values the model can produce:
//! the spacing ratio `|M01 - ref| / |ref - M02|`, and the distance of the
//! reference from the line M01-M02 relative to the length of that line.

use rt_core::Point2;

use crate::model::{PointModel, order_points};

/// Head rotations over which the feature ranges are derived, degrees. Pitch is
/// narrower because a clip's LEDs overlap beyond about 40°.
const YAW: i32 = 60;
const PITCH: i32 = 35;
const STEP: usize = 5;
/// Views with two points closer than this (relative to the longest side) do
/// not widen the ranges.
const MIN_SIDE: f64 = 0.2;
const DISTANCE_CM: f64 = 60.0;

#[derive(Debug, Clone, Copy)]
struct Features {
    log_ratio: f64,
    offset: f64,
}

fn features(p: &[Point2; 3]) -> Option<Features> {
    let [r, a, b] = p;
    let (la, lb) = ((a.x - r.x).hypot(a.y - r.y), (b.x - r.x).hypot(b.y - r.y));
    let base = (b.x - a.x).hypot(b.y - a.y);
    if la <= 0.0 || lb <= 0.0 || base <= 0.0 {
        return None;
    }
    let cross = (b.x - a.x) * (r.y - a.y) - (b.y - a.y) * (r.x - a.x);
    Some(Features {
        log_ratio: (la / lb).ln(),
        offset: cross.abs() / (base * base),
    })
}

#[derive(Debug, Clone, Copy)]
pub struct ShapeModel {
    neutral: Features,
    min: Features,
    max: Features,
}

impl ShapeModel {
    /// `None` for models that are not 3-point or are degenerate.
    pub fn new(model: &PointModel) -> Option<Self> {
        let view = |yaw: i32, pitch: i32| {
            let (sy, cy) = f64::from(yaw).to_radians().sin_cos();
            let (sp, cp) = f64::from(pitch).to_radians().sin_cos();
            let truth = [0, 1, 2].map(|i| {
                let [x, y, z] = model.points[i];
                let (y, z) = (y * cp - z * sp, y * sp + z * cp);
                let (x, z) = (x * cy + z * sy, z * cy - x * sy);
                let depth = DISTANCE_CM - z;
                Point2::new(1000.0 * x / depth, -1000.0 * y / depth)
            });
            // Skip views in which the points can no longer be told apart.
            let sides = [(0, 1), (1, 2), (2, 0)]
                .map(|(i, j)| (truth[i].x - truth[j].x).hypot(truth[i].y - truth[j].y));
            let shortest = sides.into_iter().fold(f64::MAX, f64::min);
            let longest = sides.into_iter().fold(0.0, f64::max);
            (shortest > MIN_SIDE * longest && order_points(model, &truth)? == truth)
                .then(|| features(&truth))
                .flatten()
        };
        let neutral = view(0, 0)?;
        let (mut min, mut max) = (neutral, neutral);
        for yaw in (-YAW..=YAW).step_by(STEP) {
            for pitch in (-PITCH..=PITCH).step_by(STEP) {
                let Some(f) = view(yaw, pitch) else { continue };
                min.log_ratio = min.log_ratio.min(f.log_ratio);
                max.log_ratio = max.log_ratio.max(f.log_ratio);
                min.offset = min.offset.min(f.offset);
                max.offset = max.offset.max(f.offset);
            }
        }
        Some(Self { neutral, min, max })
    }

    /// 1 if the model can look like this, falling to 0 just outside that.
    pub fn plausibility(&self, ordered: &[Point2; 3]) -> f64 {
        let Some(f) = features(ordered) else {
            return 0.0;
        };
        let score = |v: f64, lo: f64, hi: f64, free: f64, fall: f64| {
            let outside = (lo - v).max(v - hi).max(0.0);
            (1.0 - (outside - free).max(0.0) / fall).max(0.0)
        };
        score(
            f.log_ratio,
            self.min.log_ratio,
            self.max.log_ratio,
            0.1,
            0.25,
        ) * score(f.offset, self.min.offset, self.max.offset, 0.03, 0.1)
    }

    /// 1 for the shape seen face-on, lower the further from it. A tie-breaker
    /// for acquisition, not a measure of correctness.
    pub fn typicality(&self, ordered: &[Point2; 3]) -> f64 {
        features(ordered).map_or(0.0, |f| {
            1.0 / (1.0
                + 0.3 * (f.log_ratio - self.neutral.log_ratio).abs()
                + (f.offset - self.neutral.offset).abs())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point2 {
        Point2::new(x, y)
    }

    #[test]
    fn accepts_the_model_and_rejects_other_triangles() {
        let s = ShapeModel::new(&PointModel::delanclip()).unwrap();
        let face_on = [p(0.0, 0.0), p(0.0, -40.0), p(0.0, 70.0)];
        assert_eq!(s.plausibility(&face_on), 1.0);
        assert!(s.typicality(&face_on) > 0.95);
        let equilateral = [p(0.0, 0.0), p(90.0, -50.0), p(90.0, 50.0)];
        assert_eq!(s.plausibility(&equilateral), 0.0);
        let lopsided = [p(0.0, 0.0), p(0.0, -300.0), p(0.0, 10.0)];
        assert_eq!(s.plausibility(&lopsided), 0.0);

        let cap = ShapeModel::new(&PointModel::cap(4.0, 6.0, 10.0)).unwrap();
        assert_eq!(
            cap.plausibility(&[p(0.0, 0.0), p(-40.0, 60.0), p(40.0, 60.0)]),
            1.0
        );
        assert!(cap.plausibility(&lopsided) < 0.2);
    }
}

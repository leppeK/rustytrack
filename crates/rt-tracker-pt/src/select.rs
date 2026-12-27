//! Picks the three blobs that are the model's LEDs.

use rt_core::{CameraIntrinsics, Point2, RigidTransform};
use rt_point::{PointModel, ShapeModel, order_points};

/// Candidates considered; the detector returns the largest first.
const MAX_CANDIDATES: usize = 16;
const DEPTH_CM: std::ops::RangeInclusive<f64> = 20.0..=150.0;
const MAX_YAW: f64 = 75.0;
const MAX_PITCH: f64 = 50.0;
const MAX_ROLL: f64 = 60.0;
/// Geometry/size/brightness score below which a triple is not a solution.
const MIN_QUALITY: f64 = 0.2;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Previous {
    pub transform: RigidTransform,
    pub points: [Point2; 3],
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Selection {
    pub points: [Point2; 3],
    pub transform: RigidTransform,
    pub confidence: f32,
    /// Brightest peak of the three blobs.
    pub peak: u8,
}

/// 1 if the points are where they were, towards 0 as they jump.
fn continuity(points: &[Point2; 3], prev: &[Point2; 3]) -> f64 {
    let moved = points
        .iter()
        .zip(prev)
        .map(|(a, b)| (a.x - b.x).hypot(a.y - b.y))
        .sum::<f64>()
        / 3.0;
    let size = (prev[1].x - prev[2].x).hypot(prev[1].y - prev[2].y);
    (-(moved / (0.35 * size.max(1.0))).powi(2)).exp()
}

/// Tries every 3-subset of `blobs` and returns the most model-like one that
/// has a plausible pose. Does not allocate.
pub(crate) fn select(
    model: &PointModel,
    shape: &ShapeModel,
    intr: &CameraIntrinsics,
    blobs: &[Point2],
    peaks: &[u8],
    prev: Option<&Previous>,
) -> Option<Selection> {
    let n = blobs.len().min(peaks.len()).min(MAX_CANDIDATES);
    let mut best: Option<(f64, Selection)> = None;
    for i in 0..n {
        for j in i + 1..n {
            for k in j + 1..n {
                let idx = [i, j, k];
                let trio = idx.map(|i| blobs[i]);
                let points = order_points(model, &trio)?;
                let areas = trio.map(|p| p.weight.max(1.0));
                let ratio = areas.into_iter().fold(f64::MAX, f64::min)
                    / areas.into_iter().fold(0.0, f64::max);
                // LEDs differ somewhat with viewing angle.
                let size = (ratio / 0.4).min(1.0);
                let dimmest = idx.iter().map(|&i| peaks[i]).min().unwrap_or(0);
                let bright = (f64::from(dimmest) / 200.0).min(1.0);
                let quality = shape.plausibility(&points) * size * bright;
                if quality < MIN_QUALITY {
                    continue;
                }
                let cont = prev.map(|p| continuity(&points, &p.points));
                // Larger blobs win between otherwise equal triples.
                let weight = areas.iter().sum::<f64>();
                let rank = quality
                    * cont.map_or_else(|| shape.typicality(&points), |c| 0.25 + 0.75 * c)
                    * (1.0 + 0.1 * weight / (weight + 50.0));
                if best.is_some_and(|(r, _)| r >= rank) {
                    continue;
                }

                let bearings = points.map(|p| intr.normalize(p));
                // A distant previous pose would pick the wrong P3P solution.
                let hint = prev
                    .filter(|_| cont.is_some_and(|c| c > 0.05))
                    .map(|p| &p.transform);
                let Some(t) = rt_pnp::solve(&model.points[..3], &bearings, hint) else {
                    continue;
                };
                let pose = rt_pnp::transform_to_pose(&t);
                if !DEPTH_CM.contains(&t.translation[2])
                    || pose.yaw().abs() > MAX_YAW
                    || pose.pitch().abs() > MAX_PITCH
                    || pose.roll().abs() > MAX_ROLL
                {
                    continue;
                }
                // Without history a frame is only partly trustworthy.
                let temporal = cont.unwrap_or(0.5);
                best = Some((
                    rank,
                    Selection {
                        points,
                        transform: t,
                        confidence: (quality * (0.4 + 0.6 * temporal)) as f32,
                        peak: idx.iter().map(|&i| peaks[i]).max().unwrap_or(0),
                    },
                ));
            }
        }
    }
    best.map(|(_, s)| s)
}

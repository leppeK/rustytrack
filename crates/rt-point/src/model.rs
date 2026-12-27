//! IR point models (3-point clip and cap) and point-to-model correspondence.
//!
//! Model frame (cm): origin at the reference point, X toward image right
//! (the wearer's left for an unmirrored camera), Y up, Z out of the face
//! (toward the camera at the neutral pose). This is the frame `rt-pnp` expects. Points are listed in opentrack order: `points[0]` is the
//! reference (origin), `points[1]` is M01 and `points[2]` is M02.
//!
//! Geometry follows opentrack `tracker-pt/pt-api.cpp` (`PointModel::set_model`):
//! - Clip: M01 = (0, top_y, top_z), M02 = (0, -bottom_y, bottom_z).
//! - Cap:  M01 = (-x, -y, z),       M02 = (x, -y, z).
//!
//! opentrack's model Z points away from the camera; ours points towards it,
//! so its Z values are negated. Verified on a DelanClip: the outer LEDs are
//! closer to the camera than the reference LED (with the opposite sign, yaw
//! and pitch came out inverted while roll was correct).

use rt_core::{Point2, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelKind {
    /// Three points on a vertical line (DelanClip/TrackClip style).
    Clip,
    /// Apex (reference) plus two points left/right of it.
    Cap,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointModel {
    pub kind: ModelKind,
    /// Model points in cm. Only the first `count` entries are valid.
    pub points: [Vec3; 4],
    pub count: usize,
    /// Pivot offset from the model origin to the head centre, cm.
    pub head_offset: Vec3,
}

impl PointModel {
    /// opentrack "Clip": reference at origin, top LED at `(0, top_y, top_z)`,
    /// bottom LED at `(0, -bottom_y, bottom_z)`. Dimensions in cm.
    pub fn clip(top_y: f64, top_z: f64, bottom_y: f64, bottom_z: f64) -> Self {
        Self {
            kind: ModelKind::Clip,
            points: [
                [0.0, 0.0, 0.0],
                [0.0, top_y, top_z],
                [0.0, -bottom_y, bottom_z],
                [0.0; 3],
            ],
            count: 3,
            head_offset: [0.0; 3],
        }
    }

    /// opentrack "Cap": reference at origin, LEDs at `(-x, -y, z)` and `(x, -y, z)`. Dimensions in cm.
    pub fn cap(x: f64, y: f64, z: f64) -> Self {
        Self {
            kind: ModelKind::Cap,
            points: [[0.0, 0.0, 0.0], [-x, -y, z], [x, -y, z], [0.0; 3]],
            count: 3,
            head_offset: [0.0; 3],
        }
    }

    /// DelanClip preset.
    ///
    /// Sources: opentrack `tracker-pt/pt-settings.hpp` defaults
    /// (`clip-ty` 40, `clip-tz` 30, `clip-by` 70, `clip-bz` 80). opentrack
    /// stores these as millimetres, so they are converted to cm here.
    /// Assumption: the DelanClip uses the same geometry as the opentrack
    /// default; not verified against the physical clip.
    pub fn delanclip() -> Self {
        Self::clip(4.0, 3.0, 7.0, 8.0)
    }

    /// TrackClip preset.
    ///
    /// Assumption: no published TrackClip geometry was found, so this reuses
    /// the opentrack clip defaults (see [`PointModel::delanclip`]). Verify on
    /// hardware before use.
    pub fn trackclip() -> Self {
        Self::clip(4.0, 3.0, 7.0, 8.0)
    }
}

/// Assigns three detected points to the model's point indices.
///
/// Returns `[reference, M01, M02]` in the order of `model.points[0..3]`, or
/// `None` if the model is not 3-point or fewer than three points are given.
/// If more than three are given, only the first three are used; detector
/// output is sorted by descending weight, so these are the largest blobs.
///
/// - Clip: the three points are projected onto their principal axis (the
///   major eigenvector of their 2x2 covariance), oriented so that image-up
///   (`-y`) is positive. Highest → M01 (top), middle → reference, lowest →
///   M02 (bottom). Works for any roll where the clip stays roughly vertical
///   (tested to ±60°).
/// - Cap: the apex (smallest image y) is the reference point. The other two
///   are sorted by image x: smaller x → M01 (model -X), larger → M02 (model +X).
///   Assumes the cap is near upright; a roll of about 90° swaps the roles.
pub fn order_points(model: &PointModel, pts: &[Point2]) -> Option<[Point2; 3]> {
    if model.count != 3 || pts.len() < 3 {
        return None;
    }
    let p = [pts[0], pts[1], pts[2]];
    Some(match model.kind {
        ModelKind::Clip => order_clip(p),
        ModelKind::Cap => order_cap(p),
    })
}

fn order_clip(p: [Point2; 3]) -> [Point2; 3] {
    let mx = (p[0].x + p[1].x + p[2].x) / 3.0;
    let my = (p[0].y + p[1].y + p[2].y) / 3.0;
    let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
    for q in p {
        let (dx, dy) = (q.x - mx, q.y - my);
        sxx += dx * dx;
        sxy += dx * dy;
        syy += dy * dy;
    }
    let theta = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    let (mut ux, mut uy) = (theta.cos(), theta.sin());
    if uy > 0.0 {
        ux = -ux;
        uy = -uy;
    }
    let key = |q: &Point2| q.x * ux + q.y * uy;
    let mut s = p;
    s.sort_by(|a, b| key(b).total_cmp(&key(a)));
    [s[1], s[0], s[2]]
}

fn order_cap(p: [Point2; 3]) -> [Point2; 3] {
    let apex = (0..3)
        .min_by(|&i, &j| p[i].y.total_cmp(&p[j].y))
        .unwrap_or(0);
    let mut others = [0usize; 2];
    let mut k = 0;
    for i in 0..3 {
        if i != apex {
            others[k] = i;
            k += 1;
        }
    }
    if p[others[0]].x > p[others[1]].x {
        others.swap(0, 1);
    }
    [p[apex], p[others[0]], p[others[1]]]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Image points for a model rotated by `roll_deg` in the image plane.
    /// Model (X, Y) maps to image (x, y) = (X, -Y) (image y down), then rotated.
    fn render(model: &PointModel, roll_deg: f64) -> [Point2; 3] {
        let (s, c) = roll_deg.to_radians().sin_cos();
        let scale = 10.0;
        let mut out = [Point2::default(); 3];
        for (i, o) in out.iter_mut().enumerate() {
            let [mx, my, _] = model.points[i];
            let (u, v) = (mx, -my);
            *o = Point2::new(
                100.0 + scale * (u * c - v * s),
                100.0 + scale * (u * s + v * c),
            );
        }
        out
    }

    const PERMS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];

    fn check_all_perms(model: &PointModel, truth: [Point2; 3], expected: [usize; 3]) {
        for perm in PERMS {
            let input = [truth[perm[0]], truth[perm[1]], truth[perm[2]]];
            let out = order_points(model, &input).expect("3 points");
            for i in 0..3 {
                assert_eq!(out[i], truth[expected[i]], "perm {perm:?}, slot {i}");
            }
        }
    }

    #[test]
    fn clip_is_opentrack_geometry_with_z_towards_camera() {
        let m = PointModel::clip(4.0, 3.0, 7.0, 8.0);
        assert_eq!(m.points[0], [0.0, 0.0, 0.0]);
        assert_eq!(m.points[1], [0.0, 4.0, 3.0]);
        assert_eq!(m.points[2], [0.0, -7.0, 8.0]);
        assert_eq!(m.count, 3);
        assert_eq!(m.head_offset, [0.0; 3]);
    }

    #[test]
    fn cap_is_opentrack_geometry_with_z_towards_camera() {
        let m = PointModel::cap(4.0, 6.0, 10.0);
        assert_eq!(m.points[0], [0.0, 0.0, 0.0]);
        assert_eq!(m.points[1], [-4.0, -6.0, 10.0]);
        assert_eq!(m.points[2], [4.0, -6.0, 10.0]);
    }

    #[test]
    fn clip_ordering_under_roll() {
        let m = PointModel::delanclip();
        for roll in [-60.0, -30.0, 0.0, 30.0, 60.0] {
            let truth = render(&m, roll);
            // truth: [reference, M01 (top), M02 (bottom)]
            check_all_perms(&m, truth, [0, 1, 2]);
        }
    }

    #[test]
    fn cap_ordering_upright() {
        let m = PointModel::cap(4.0, 6.0, 10.0);
        let truth = render(&m, 0.0);
        check_all_perms(&m, truth, [0, 1, 2]);
    }

    #[test]
    fn too_few_points_or_bad_count_is_none() {
        let m = PointModel::delanclip();
        let two = [Point2::new(0.0, 0.0), Point2::new(1.0, 1.0)];
        assert!(order_points(&m, &two).is_none());
        let mut four = m;
        four.count = 4;
        let three = [Point2::new(0.0, 0.0); 3];
        assert!(order_points(&four, &three).is_none());
    }
}

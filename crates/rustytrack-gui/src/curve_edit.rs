//! Editing operations on curve control points (`[input, output]`, sorted by
//! input, both non-negative).

pub type Points = Vec<[f64; 2]>;

/// Smallest input distance between two neighbouring points.
pub const MIN_GAP: f64 = 0.1;

/// Turns the stored form into an editable one: sorted, with an explicit origin
/// point, and an empty (identity) curve replaced by a straight line.
pub fn materialize(points: &mut Points, max: [f64; 2]) {
    if points.is_empty() {
        let end = max[0].min(max[1]);
        points.extend([[0.0, 0.0], [end, end]]);
        return;
    }
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    if points[0][0] > 0.0 {
        points.insert(0, [0.0, 0.0]);
    }
}

/// Inserts `p`, or replaces the point at (nearly) the same input. Returns its index.
pub fn add(points: &mut Points, p: [f64; 2], max: [f64; 2]) -> usize {
    let p = [p[0].clamp(0.0, max[0]), p[1].clamp(0.0, max[1])];
    if let Some(i) = points.iter().position(|q| (q[0] - p[0]).abs() < MIN_GAP) {
        points[i][1] = p[1];
        return i;
    }
    let i = points.partition_point(|q| q[0] < p[0]);
    points.insert(i, p);
    i
}

/// Moves point `i`, keeping it between its neighbours. A point at input 0 only
/// moves vertically.
pub fn move_to(points: &mut Points, i: usize, p: [f64; 2], max: [f64; 2]) {
    let Some(&old) = points.get(i) else { return };
    let x = if i == 0 && old[0] == 0.0 {
        0.0
    } else {
        let lo = if i == 0 {
            0.0
        } else {
            points[i - 1][0] + MIN_GAP
        };
        let hi = points.get(i + 1).map_or(max[0], |n| n[0] - MIN_GAP);
        p[0].min(hi).max(lo)
    };
    points[i] = [x, p[1].clamp(0.0, max[1])];
}

/// Removes point `i`. The origin stays while other points exist; removing the
/// last other point leaves the identity curve.
pub fn remove(points: &mut Points, i: usize) {
    if i >= points.len() || (i == 0 && points[0][0] == 0.0 && points.len() > 1) {
        return;
    }
    points.remove(i);
    if points.len() == 1 && points[0][0] == 0.0 {
        points.clear();
    }
}

/// Index of the point closest to `at` within `radius`, in the coordinates
/// produced by `to_screen`.
pub fn hit(
    points: &[[f64; 2]],
    at: [f32; 2],
    radius: f32,
    to_screen: impl Fn([f64; 2]) -> [f32; 2],
) -> Option<usize> {
    points
        .iter()
        .map(|&p| {
            let s = to_screen(p);
            (s[0] - at[0]).hypot(s[1] - at[1])
        })
        .enumerate()
        .filter(|&(_, d)| d <= radius)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: [f64; 2] = [60.0, 180.0];

    #[test]
    fn materialize_identity_and_origin() {
        let mut p = Points::new();
        materialize(&mut p, MAX);
        assert_eq!(p, [[0.0, 0.0], [60.0, 60.0]]);
        let mut p = vec![[20.0, 5.0], [10.0, 2.0]];
        materialize(&mut p, MAX);
        assert_eq!(p, [[0.0, 0.0], [10.0, 2.0], [20.0, 5.0]]);
    }

    #[test]
    fn add_keeps_order_clamps_and_replaces() {
        let mut p = vec![[0.0, 0.0], [20.0, 20.0]];
        assert_eq!(add(&mut p, [10.0, 500.0], MAX), 1);
        assert_eq!(p[1], [10.0, 180.0]);
        assert_eq!(add(&mut p, [10.05, 3.0], MAX), 1);
        assert_eq!(p.len(), 3);
        assert_eq!(p[1], [10.0, 3.0]);
    }

    #[test]
    fn move_stays_between_neighbours() {
        let mut p = vec![[0.0, 0.0], [10.0, 5.0], [20.0, 20.0]];
        move_to(&mut p, 1, [100.0, -4.0], MAX);
        assert_eq!(p[1], [20.0 - MIN_GAP, 0.0]);
        move_to(&mut p, 0, [5.0, 2.0], MAX);
        assert_eq!(p[0], [0.0, 2.0]);
        move_to(&mut p, 2, [100.0, 30.0], MAX);
        assert_eq!(p[2], [60.0, 30.0]);
        move_to(&mut p, 9, [1.0, 1.0], MAX);
    }

    #[test]
    fn remove_protects_origin() {
        let mut p = vec![[0.0, 0.0], [10.0, 5.0], [20.0, 20.0]];
        remove(&mut p, 0);
        assert_eq!(p.len(), 3);
        remove(&mut p, 1);
        assert_eq!(p, [[0.0, 0.0], [20.0, 20.0]]);
        remove(&mut p, 1);
        assert!(p.is_empty());
    }

    #[test]
    fn hit_picks_nearest_within_radius() {
        let p = [[0.0, 0.0], [10.0, 0.0]];
        let id = |q: [f64; 2]| [q[0] as f32, q[1] as f32];
        assert_eq!(hit(&p, [8.0, 1.0], 20.0, id), Some(1));
        assert_eq!(hit(&p, [50.0, 0.0], 5.0, id), None);
    }
}

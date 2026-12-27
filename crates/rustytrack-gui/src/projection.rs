//! Projection for the head preview. The view is a mirror: screen right is the
//! user's right, and the head looks out of the screen at the viewer.
//!
//! Head coordinates are `rt_core`'s: X right, Y up, Z towards the screen.

use rt_core::{Pose, Vec3};

/// Viewer distance from the neutral head centre, cm.
pub const VIEW_DIST: f64 = 80.0;

/// Rotates a head-local point by the pose and translates it (cm).
pub fn transform(pose: &Pose, p: Vec3) -> Vec3 {
    let (sr, cr) = pose.roll().to_radians().sin_cos();
    let (sp, cp) = pose.pitch().to_radians().sin_cos();
    let (sy, cy) = pose.yaw().to_radians().sin_cos();
    // Roll (up tilts right), then pitch (nose tilts up), then yaw (nose turns right).
    let [x, y, z] = p;
    let (x, y) = (cr * x + sr * y, -sr * x + cr * y);
    let (y, z) = (cp * y + sp * z, -sp * y + cp * z);
    let (x, z) = (cy * x + sy * z, -sy * x + cy * z);
    [x + pose.x(), y + pose.y(), z + pose.z()]
}

/// Perspective projection to an offset from the view centre in cm, +y down
/// (screen convention). Points in the neutral plane keep their size.
pub fn project(p: Vec3) -> [f64; 2] {
    let scale = VIEW_DIST / (VIEW_DIST - p[2]).max(VIEW_DIST * 0.1);
    [p[0] * scale, -p[1] * scale]
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOSE: Vec3 = [0.0, 0.0, 10.0];
    const TOP: Vec3 = [0.0, 10.0, 0.0];

    #[test]
    fn rotation_signs() {
        let yaw = transform(&Pose::new(90.0, 0.0, 0.0, 0.0, 0.0, 0.0), NOSE);
        assert!((yaw[0] - 10.0).abs() < 1e-9, "{yaw:?}");
        let pitch = transform(&Pose::new(0.0, 90.0, 0.0, 0.0, 0.0, 0.0), NOSE);
        assert!((pitch[1] - 10.0).abs() < 1e-9, "{pitch:?}");
        let roll = transform(&Pose::new(0.0, 0.0, 90.0, 0.0, 0.0, 0.0), TOP);
        assert!((roll[0] - 10.0).abs() < 1e-9, "{roll:?}");
    }

    #[test]
    fn translation_and_perspective() {
        let p = transform(&Pose::new(0.0, 0.0, 0.0, 1.0, 2.0, 3.0), [0.0; 3]);
        assert_eq!(p, [1.0, 2.0, 3.0]);
        assert_eq!(project([5.0, 5.0, 0.0]), [5.0, -5.0]);
        assert!(project([5.0, 0.0, 10.0])[0] > 5.0);
        assert!(project([5.0, 0.0, -10.0])[0] < 5.0);
        assert!(project([1.0, 1.0, 1000.0])[0].is_finite());
    }
}

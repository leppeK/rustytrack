//! Camera-frame transform to head pose.

use rt_core::{Pose, RigidTransform};

/// Convert a model-to-camera transform (OpenCV axes) into an absolute,
/// uncentred head [`Pose`]. The model must follow the crate's
/// [model frame](crate#model-frame) and the camera image must not be mirrored.
///
/// # Rotation
///
/// Let `W` be the head frame at neutral (X wearer's left, Y up, Z towards the
/// camera). The model orientation expressed in `W` is `Q = C R`, where
/// `C = diag(1, -1, -1)` changes camera axes into `W`. `Q` is decomposed as the
/// intrinsic sequence `Q = Ry(a) · Rx(b) · Rz(c)`:
///
/// - turning right moves the face (+Z) towards -X, so `yaw = -a`;
/// - looking up moves the face towards +Y, so `pitch = -b`;
/// - tilting right moves the crown (+Y) towards -X, so `roll = c`.
///
/// At gimbal lock (pitch ±90°) roll is reported as zero.
///
/// # Translation
///
/// This is the position of the model origin (not the head pivot). The camera
/// faces the user, so its +X is the user's left, +Y is down and +Z is away from
/// the camera: the pose is `(-tx, -ty, -tz)`. Absolute Z is therefore negative
/// and increases as the head approaches.
pub fn transform_to_pose(t: &RigidTransform) -> Pose {
    let r = &t.rotation;
    let q02 = r[0][2];
    let q12 = -r[1][2];
    let q22 = -r[2][2];

    let pitch = q12.clamp(-1.0, 1.0).asin();
    let (yaw, roll) = if q12.abs() < 1.0 - 1e-9 {
        (-q02.atan2(q22), (-r[1][0]).atan2(-r[1][1]))
    } else {
        (-(r[2][0]).atan2(r[0][0]), 0.0)
    };

    let [x, y, z] = t.translation;
    Pose::new(
        yaw.to_degrees(),
        pitch.to_degrees(),
        roll.to_degrees(),
        -x,
        -y,
        -z,
    )
}

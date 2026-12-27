use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha8Rng;
use rt_core::{CameraIntrinsics, Point2};

use super::*;
use nalgebra::Rotation3;

const CAP: [Vec3; 4] = [
    [-8.0, 0.0, 0.0],
    [8.0, 0.0, 0.0],
    [0.0, 5.0, 4.0],
    [0.0, 6.0, -6.0],
];
const CLIP: [Vec3; 3] = [[0.0, 6.0, -3.0], [0.0, 0.0, 3.0], [0.0, -5.0, -1.0]];

/// Ground truth built from head angles, independently of `transform_to_pose`.
fn head(yaw: f64, pitch: f64, roll: f64, t: Vec3) -> RigidTransform {
    let c = Matrix3::from_diagonal(&Vector3::new(1.0, -1.0, -1.0));
    let q = Rotation3::from_axis_angle(&Vector3::y_axis(), -yaw.to_radians())
        * Rotation3::from_axis_angle(&Vector3::x_axis(), -pitch.to_radians())
        * Rotation3::from_axis_angle(&Vector3::z_axis(), roll.to_radians());
    transform(&(c * q.matrix()), &vector(&t))
}

fn random_pose(rng: &mut ChaCha8Rng) -> RigidTransform {
    let z = rng.random_range(40.0..120.0);
    head(
        rng.random_range(-80.0..80.0),
        rng.random_range(-50.0..50.0),
        rng.random_range(-40.0..40.0),
        [
            rng.random_range(-0.2..0.2) * z,
            rng.random_range(-0.15..0.15) * z,
            z,
        ],
    )
}

fn observe<const N: usize>(model: &[Vec3; N], t: &RigidTransform) -> [[f64; 2]; N] {
    model.map(|m| {
        let p = t.apply(m);
        [p[0] / p[2], p[1] / p[2]]
    })
}

/// Largest absolute difference over all matrix and translation entries.
fn error(a: &RigidTransform, b: &RigidTransform) -> f64 {
    let rot = (matrix(&a.rotation) - matrix(&b.rotation)).amax();
    rot.max((vector(&a.translation) - vector(&b.translation)).amax())
}

/// (degrees, cm)
fn distance(a: &RigidTransform, b: &RigidTransform) -> (f64, f64) {
    let rel = matrix(&a.rotation) * matrix(&b.rotation).transpose();
    let angle = ((rel.trace() - 1.0) / 2.0).clamp(-1.0, 1.0).acos();
    (
        angle.to_degrees(),
        (vector(&a.translation) - vector(&b.translation)).norm(),
    )
}

#[test]
fn p3p_contains_ground_truth() {
    let mut rng = ChaCha8Rng::seed_from_u64(1);
    for model in [CLIP, [CAP[0], CAP[1], CAP[2]]] {
        for i in 0..5000 {
            let truth = random_pose(&mut rng);
            let obs = observe(&model, &truth);
            let solutions = p3p(&model, &obs);
            let best = solutions
                .iter()
                .map(|s| error(s, &truth))
                .fold(f64::INFINITY, f64::min);
            assert!(best < 1e-6, "case {i}: error {best}, {truth:?}");
            for s in &solutions {
                assert!(reprojection_rms(&model, &obs, s) < 1e-5, "case {i}");
                assert!(model.iter().all(|&m| s.apply(m)[2] > 0.0), "case {i}");
            }
        }
    }
}

#[test]
fn p3p_symmetric_views() {
    let model = [[-8.0, 0.0, 0.0], [8.0, 0.0, 0.0], [0.0, 6.0, 4.0]];
    for truth in [
        head(0.0, 0.0, 0.0, [0.0, 0.0, 60.0]),
        head(0.0, 20.0, 0.0, [0.0, 0.0, 60.0]),
    ] {
        let solutions = p3p(&model, &observe(&model, &truth));
        assert!(solutions.iter().any(|s| error(s, &truth) < 1e-5));
    }
}

#[test]
fn refine_converges_from_perturbed_init() {
    let mut rng = ChaCha8Rng::seed_from_u64(2);
    for i in 0..500 {
        let truth = random_pose(&mut rng);
        let obs = observe(&CAP, &truth);
        let nudge = Vector3::from_fn(|_, _| rng.random_range(-0.1..0.1));
        let mut init = transform(
            &(Rotation3::new(nudge).matrix() * matrix(&truth.rotation)),
            &vector(&truth.translation),
        );
        for v in &mut init.translation {
            *v += rng.random_range(-3.0..3.0);
        }
        let out = refine(&CAP, &obs, &init, 50);
        assert!(
            error(&out, &truth) < 1e-6,
            "case {i}: {}",
            error(&out, &truth)
        );
    }
}

#[test]
fn solve_cap_with_noise() {
    let cam = CameraIntrinsics {
        width: 640,
        height: 480,
        fx: 500.0,
        fy: 500.0,
        cx: 320.0,
        cy: 240.0,
    };
    let mut rng = ChaCha8Rng::seed_from_u64(3);
    let (mut worst, mut sum) = ((0.0_f64, 0.0_f64), (0.0, 0.0));
    const N: usize = 1000;
    for i in 0..N {
        let truth = random_pose(&mut rng);
        // Uniform noise of up to half a pixel per coordinate.
        let obs = CAP.map(|m| {
            let p = cam.project(truth.apply(m));
            cam.normalize(Point2::new(
                p.x + rng.random_range(-0.5..0.5),
                p.y + rng.random_range(-0.5..0.5),
            ))
        });
        let out = solve(&CAP, &obs, None).unwrap_or_else(|| panic!("case {i}: no pose"));
        let (angle, dist) = distance(&out, &truth);
        worst = (worst.0.max(angle), worst.1.max(dist));
        sum = (sum.0 + angle, sum.1 + dist);
    }
    let mean = (sum.0 / N as f64, sum.1 / N as f64);
    println!("mean {mean:?} worst {worst:?}");
    assert!(mean.0 < 1.0 && mean.1 < 0.5, "mean {mean:?}");
    // Far, strongly turned poses are noisier; a wrong P3P branch would still
    // show up here.
    assert!(worst.0 < 2.0 && worst.1 < 3.0, "worst {worst:?}");
}

#[test]
fn solve_three_points_follows_prev() {
    let mut rng = ChaCha8Rng::seed_from_u64(4);
    for i in 0..500 {
        let truth = random_pose(&mut rng);
        let obs = observe(&CLIP, &truth);
        let out = solve(&CLIP, &obs, Some(&truth)).unwrap();
        assert!(error(&out, &truth) < 1e-6, "case {i}");
    }
}

#[test]
fn solve_three_points_without_prev_prefers_facing_camera() {
    let model = [[-7.0, 0.0, 0.0], [7.0, 0.0, 0.0], [0.0, 6.0, 4.0]];
    let truth = head(5.0, -5.0, 3.0, [2.0, 1.0, 60.0]);
    let out = solve(&model, &observe(&model, &truth), None).unwrap();
    assert!(reprojection_rms(&model, &observe(&model, &truth), &out) < 1e-8);
    assert!(out.rotation[2][2] < -0.8);
}

#[test]
fn neutral_pose() {
    let pose = transform_to_pose(&head(0.0, 0.0, 0.0, [0.0, 0.0, 60.0]));
    for (got, want) in pose.0.iter().zip([0.0, 0.0, 0.0, 0.0, 0.0, -60.0]) {
        assert!((got - want).abs() < 1e-9);
    }
}

/// Signs are checked against where physical features move in camera space,
/// without going through the `head` helper.
#[test]
fn pose_signs() {
    let neutral = [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]];
    let nose = [0.0, 0.0, 10.0];
    let crown = [0.0, 10.0, 0.0];
    let turned = |axis: Vector3<f64>| {
        let r = Rotation3::new(axis * 0.3).matrix() * matrix(&neutral);
        transform(&r, &Vector3::new(0.0, 0.0, 60.0))
    };

    // Facing the camera, the user's right is image left (camera -X).
    let right = turned(Vector3::y());
    assert!(right.apply(nose)[0] < 0.0);
    assert!(transform_to_pose(&right).yaw() > 17.0);

    // Up is camera -Y.
    let up = turned(-Vector3::x());
    assert!(up.apply(nose)[1] < 0.0);
    assert!(transform_to_pose(&up).pitch() > 17.0);

    let tilt = turned(-Vector3::z());
    assert!(tilt.apply(crown)[0] < 0.0);
    assert!(transform_to_pose(&tilt).roll() > 17.0);

    // Head moves to its right, up and towards the camera.
    let moved = transform(&matrix(&neutral), &Vector3::new(-5.0, -3.0, 50.0));
    let pose = transform_to_pose(&moved);
    assert_eq!([pose.x(), pose.y(), pose.z()], [5.0, 3.0, -50.0]);
}

#[test]
fn pose_round_trip() {
    let mut rng = ChaCha8Rng::seed_from_u64(5);
    for _ in 0..500 {
        let want: [f64; 3] = [
            rng.random_range(-80.0..80.0),
            rng.random_range(-50.0..50.0),
            rng.random_range(-40.0..40.0),
        ];
        let pose = transform_to_pose(&head(want[0], want[1], want[2], [0.0, 0.0, 60.0]));
        for (got, want) in pose.0.iter().zip(want) {
            assert!((got - want).abs() < 1e-9);
        }
    }
    let lock = transform_to_pose(&head(20.0, 90.0, 0.0, [0.0, 0.0, 60.0]));
    assert!((lock.yaw() - 20.0).abs() < 1e-6 && (lock.pitch() - 90.0).abs() < 1e-6);
}

#[test]
fn degenerate_input() {
    let line = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]];
    let truth = head(10.0, 10.0, 0.0, [0.0, 0.0, 60.0]);
    let obs = observe(&line, &truth);
    assert!(p3p(&line, &obs).is_empty());
    assert!(solve(&line, &obs, None).is_none());
    assert!(solve(&line, &obs, Some(&truth)).is_none());

    let same_point = [[0.1, 0.1]; 3];
    assert!(p3p(&CLIP, &same_point).is_empty());
    assert!(solve(&CLIP, &same_point, None).is_none());

    assert!(p3p(&CLIP, &[[f64::NAN, 0.0]; 3]).is_empty());
    assert!(p3p(&[[f64::NAN; 3]; 3], &same_point).is_empty());
    assert!(solve(&CLIP[..2], &same_point[..2], None).is_none());
    assert!(solve(&CLIP, &same_point[..2], None).is_none());
}

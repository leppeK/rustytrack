use super::*;
use rt_core::{Frame, Mat3, PixelFormat, Pose};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const W: u32 = 640;
const H: u32 = 480;

fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut o = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            o[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

/// Inverse of `rt_pnp::transform_to_pose`, built from the documented
/// convention: `R = C · Ry(-yaw) · Rx(-pitch) · Rz(roll)`, `C = diag(1,-1,-1)`.
fn pose_to_transform(p: &Pose) -> RigidTransform {
    let (a, b, c) = (
        -p.yaw().to_radians(),
        -p.pitch().to_radians(),
        p.roll().to_radians(),
    );
    let ry = [
        [a.cos(), 0.0, a.sin()],
        [0.0, 1.0, 0.0],
        [-a.sin(), 0.0, a.cos()],
    ];
    let rx = [
        [1.0, 0.0, 0.0],
        [0.0, b.cos(), -b.sin()],
        [0.0, b.sin(), b.cos()],
    ];
    let rz = [
        [c.cos(), -c.sin(), 0.0],
        [c.sin(), c.cos(), 0.0],
        [0.0, 0.0, 1.0],
    ];
    let cm = [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]];
    RigidTransform {
        rotation: mul(&cm, &mul(&ry, &mul(&rx, &rz))),
        translation: [-p.x(), -p.y(), -p.z()],
    }
}

/// Renders the model's LEDs as bright discs for a settable pose.
struct SyntheticCam {
    model: PointModel,
    pose: Arc<Mutex<Pose>>,
    buf: Vec<u8>,
    seq: u64,
}

impl SyntheticCam {
    fn project(model: &PointModel, pose: &Pose) -> Vec<rt_core::Point2> {
        let intr = CameraIntrinsics::from_hfov(W, H, PointTrackerConfig::default().hfov_deg);
        let t = pose_to_transform(pose);
        model.points[..model.count]
            .iter()
            .map(|&p| intr.project(t.apply(p)))
            .collect()
    }
}

impl FrameSource for SyntheticCam {
    fn name(&self) -> &str {
        "synthetic"
    }
    fn start(&mut self) -> Result<()> {
        Ok(())
    }
    fn stop(&mut self) -> Result<()> {
        Ok(())
    }
    fn next_frame(&mut self, _: Duration) -> Result<Frame<'_>> {
        let pose = *self.pose.lock().unwrap();
        self.buf.fill(10);
        for p in Self::project(&self.model, &pose) {
            let r = 3.0;
            for y in (p.y - r).floor() as i64..=(p.y + r).ceil() as i64 {
                for x in (p.x - r).floor() as i64..=(p.x + r).ceil() as i64 {
                    let d2 = (x as f64 - p.x).powi(2) + (y as f64 - p.y).powi(2);
                    if d2 <= r * r && (0..W as i64).contains(&x) && (0..H as i64).contains(&y) {
                        self.buf[(y * W as i64 + x) as usize] = 255;
                    }
                }
            }
        }
        self.seq += 1;
        Ok(Frame {
            width: W,
            height: H,
            stride: W,
            format: PixelFormat::Gray8,
            data: &self.buf,
            timestamp: Instant::now(),
            sequence: self.seq,
        })
    }
}

fn tracker(model: PointModel) -> (PointTracker, Arc<Mutex<Pose>>) {
    let pose = Arc::new(Mutex::new(Pose::ZERO));
    let cam = SyntheticCam {
        model,
        pose: pose.clone(),
        buf: vec![0; (W * H) as usize],
        seq: 0,
    };
    let t = PointTracker::new(Box::new(cam), model, PointTrackerConfig::default());
    (t, pose)
}

/// Sanity check of the synthetic renderer's conventions against physics:
/// turning the head right (yaw +) moves the protruding reference LED towards
/// image-left relative to the LEDs behind it (unmirrored camera faces user).
#[test]
fn renderer_matches_physical_convention() {
    let m = PointModel::delanclip();
    let base = Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, -60.0);
    let right = Pose::new(30.0, 0.0, 0.0, 0.0, 0.0, -60.0);
    let p0 = SyntheticCam::project(&m, &base);
    let p1 = SyntheticCam::project(&m, &right);
    assert!((p0[0].x - p0[2].x).abs() < 1e-6);
    assert!(p1[0].x < p1[2].x, "ref LED should move image-left: {p1:?}");
    // Moving right (x +) moves everything to image-left.
    let moved = SyntheticCam::project(&m, &Pose::new(0.0, 0.0, 0.0, 5.0, 0.0, -60.0));
    assert!(moved[0].x < p0[0].x);
    // Leaning closer (z +) makes the image bigger.
    let close = SyntheticCam::project(&m, &Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, -40.0));
    assert!((close[1].y - close[2].y).abs() > (p0[1].y - p0[2].y).abs());
}

fn assert_close(got: &Pose, want: &Pose, rot_tol: f64, pos_tol: f64) {
    for i in 0..6 {
        let tol = if i < 3 { rot_tol } else { pos_tol };
        assert!(
            (got.0[i] - want.0[i]).abs() < tol,
            "axis {i}: got {got:?}, want {want:?}"
        );
    }
}

#[test]
fn clip_tracks_sweep_end_to_end() {
    let (mut t, pose) = tracker(PointModel::delanclip());
    t.start().unwrap();
    // A smooth head motion sweep, starting neutral so `prev` disambiguates.
    for i in 0..=120 {
        let s = i as f64 / 120.0 * std::f64::consts::TAU;
        let want = Pose::new(
            40.0 * s.sin(),
            15.0 * (2.0 * s).sin(),
            10.0 * s.sin(),
            5.0 * s.sin(),
            3.0 * s.cos() - 3.0,
            -60.0 + 8.0 * s.sin(),
        );
        *pose.lock().unwrap() = want;
        let got = t.poll(Duration::ZERO).unwrap().expect("tracking").pose;
        assert_close(&got, &want, 1.5, 1.5);
    }
    assert!(t.stats().tracking);
    assert!(t.stats().rms_px < 1.0);
}

#[test]
fn lost_points_report_none() {
    let (mut t, pose) = tracker(PointModel::delanclip());
    *pose.lock().unwrap() = Pose::new(0.0, 0.0, 0.0, 500.0, 0.0, -60.0); // off-screen
    assert!(t.poll(Duration::ZERO).unwrap().is_none());
    assert!(!t.stats().tracking);
}

#[test]
fn head_offset_moves_pivot() {
    let mut model = PointModel::delanclip();
    model.head_offset = [8.0, -5.0, -10.0];
    let (mut t, pose) = tracker(model);
    *pose.lock().unwrap() = Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, -60.0);
    let a = t.poll(Duration::ZERO).unwrap().unwrap().pose;
    *pose.lock().unwrap() = Pose::new(30.0, 0.0, 0.0, 0.0, 0.0, -60.0);
    let b = t.poll(Duration::ZERO).unwrap().unwrap().pose;
    // Pure rotation about the clip moves the offset pivot.
    assert!((b.x() - a.x()).abs() > 1.0 || (b.z() - a.z()).abs() > 1.0);
}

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

/// Luma per exposure unit.
const LED: f64 = 1.4;
const GLARE: f64 = 0.9;
const ROOM: f64 = 0.15;

#[derive(Default, Clone, Copy)]
struct Scene {
    /// Glare patches, noise specks and an oversized blob.
    distractors: bool,
    no_leds: bool,
    /// Simulate exposure-dependent brightness and bloom.
    exposure: Option<i32>,
}

fn disc(buf: &mut [u8], cx: f64, cy: f64, r: f64, v: u8) {
    for y in (cy - r).floor() as i64..=(cy + r).ceil() as i64 {
        for x in (cx - r).floor() as i64..=(cx + r).ceil() as i64 {
            let d2 = (x as f64 - cx).powi(2) + (y as f64 - cy).powi(2);
            if d2 <= r * r && (0..W as i64).contains(&x) && (0..H as i64).contains(&y) {
                let p = &mut buf[(y * W as i64 + x) as usize];
                *p = (*p).max(v);
            }
        }
    }
}

/// Renders the model's LEDs as bright discs for a settable pose.
struct SyntheticCam {
    scene: Arc<Mutex<Scene>>,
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
        let scene = *self.scene.lock().unwrap();
        let exp = scene.exposure.map(f64::from);
        let luma = |gain: f64, fixed: u8| exp.map_or(fixed, |e| (gain * e).min(255.0) as u8);
        // Saturated spots bloom.
        let bloom = |gain: f64| exp.map_or(1.0, |e| (gain * e / 255.0).max(1.0).powf(1.5));
        self.buf.fill(luma(ROOM, 10));
        if !scene.no_leds {
            for p in Self::project(&self.model, &pose) {
                disc(&mut self.buf, p.x, p.y, 3.0 * bloom(LED), luma(LED, 255));
            }
        }
        if scene.distractors {
            let glare = luma(GLARE, 235);
            for (x, y, r) in [(60.0, 70.0, 9.0), (575.0, 90.0, 5.0), (90.0, 400.0, 2.0)] {
                disc(&mut self.buf, x, y, r * bloom(GLARE), glare);
            }
            for (x, y) in [(150.0, 30.0), (600.0, 300.0), (40.0, 240.0), (500.0, 440.0)] {
                disc(&mut self.buf, x, y, 1.0, glare);
            }
            disc(&mut self.buf, 560.0, 400.0, 55.0, glare);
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

    fn set_exposure(&mut self, value: i32) -> Result<()> {
        self.scene.lock().unwrap().exposure = Some(value);
        Ok(())
    }
    fn exposure_range(&self) -> Option<(i32, i32)> {
        self.exposure().map(|_| (156, 333))
    }
    fn exposure(&self) -> Option<i32> {
        self.scene.lock().unwrap().exposure
    }
}

fn tracker(model: PointModel) -> (PointTracker, Arc<Mutex<Pose>>) {
    let (t, pose, _) = scene_tracker(model, Scene::default());
    (t, pose)
}

fn scene_tracker(
    model: PointModel,
    scene: Scene,
) -> (PointTracker, Arc<Mutex<Pose>>, Arc<Mutex<Scene>>) {
    let scene = Arc::new(Mutex::new(scene));
    let pose = Arc::new(Mutex::new(Pose::ZERO));
    let cam = SyntheticCam {
        scene: scene.clone(),
        model,
        pose: pose.clone(),
        buf: vec![0; (W * H) as usize],
        seq: 0,
    };
    let t = PointTracker::new(Box::new(cam), model, PointTrackerConfig::default());
    (t, pose, scene)
}

/// Sanity check of the synthetic renderer's conventions against physics:
/// turning the head right (yaw +) moves the forward-most LEDs towards
/// image-left relative to the LEDs behind it (unmirrored camera faces user).
#[test]
fn renderer_matches_physical_convention() {
    let m = PointModel::delanclip();
    let base = Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, -60.0);
    let right = Pose::new(30.0, 0.0, 0.0, 0.0, 0.0, -60.0);
    let p0 = SyntheticCam::project(&m, &base);
    let p1 = SyntheticCam::project(&m, &right);
    assert!((p0[0].x - p0[2].x).abs() < 1e-6);
    // The outer LEDs are closer to the camera than the reference LED, so they
    // move image-left relative to it (verified on a real DelanClip).
    assert!(
        p1[2].x < p1[0].x,
        "bottom LED should move image-left: {p1:?}"
    );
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
    assert_eq!(t.stats().rms_px, None);
    assert!(t.stats().confidence > 0.8);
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

fn sweep(i: u32) -> Pose {
    let s = f64::from(i) / 120.0 * std::f64::consts::TAU;
    Pose::new(
        40.0 * s.sin(),
        15.0 * (2.0 * s).sin(),
        10.0 * s.sin(),
        5.0 * s.sin(),
        3.0 * s.cos() - 3.0,
        -60.0 + 8.0 * s.sin(),
    )
}

#[test]
fn picks_the_leds_among_distractors() {
    for model in [PointModel::delanclip(), PointModel::cap(4.0, 6.0, 10.0)] {
        let scene = Scene {
            distractors: true,
            ..Default::default()
        };
        let (mut t, pose, _) = scene_tracker(model, scene);
        for i in 0..=120 {
            *pose.lock().unwrap() = sweep(i);
            let got = t.poll(Duration::ZERO).unwrap().expect("tracking");
            assert_close(&got.pose, &sweep(i), 1.5, 1.5);
            assert!(i == 0 || got.confidence > 0.6, "{i}: {}", got.confidence);
        }
        assert!(t.stats().rejected_large == 1);
        assert!(t.stats().points_seen > 6);
        assert!(t.stats().hints().any(|h| h.contains("reflections")));
    }
}

#[test]
fn distractors_alone_are_not_trusted() {
    let scene = Scene {
        distractors: true,
        no_leds: true,
        ..Default::default()
    };
    let (mut t, ..) = scene_tracker(PointModel::delanclip(), scene);
    for _ in 0..20 {
        let got = t.poll(Duration::ZERO).unwrap();
        assert!(
            got.is_none_or(|p| p.confidence < GOOD_CONFIDENCE),
            "{got:?}"
        );
    }
}

#[test]
fn auto_exposure_recovers_from_overexposure_and_tracks() {
    let scene = Scene {
        distractors: true,
        exposure: Some(625),
        ..Default::default()
    };
    let (mut t, pose, scene) = scene_tracker(PointModel::delanclip(), scene);
    *pose.lock().unwrap() = sweep(0);
    for _ in 0..30 {
        t.poll(Duration::ZERO).unwrap();
    }
    let exposure = scene.lock().unwrap().exposure.unwrap();
    assert!((156..=175).contains(&exposure), "{exposure}");
    assert_eq!(t.stats().ae, AeState::Locked, "{:?}", t.stats());
    for i in 0..=120 {
        *pose.lock().unwrap() = sweep(i);
        let got = t.poll(Duration::ZERO).unwrap().expect("tracking");
        assert_close(&got.pose, &sweep(i), 1.5, 1.5);
    }
}

#[test]
fn auto_exposure_can_be_disabled() {
    let scene = Scene {
        exposure: Some(625),
        ..Default::default()
    };
    let (mut t, _, scene) = scene_tracker(PointModel::delanclip(), scene);
    t.config.auto_exposure = false;
    for _ in 0..10 {
        t.poll(Duration::ZERO).unwrap();
    }
    assert_eq!(scene.lock().unwrap().exposure, Some(625));
    assert_eq!(t.stats().ae, AeState::Off);
}

#[test]
fn settings_change_live_without_losing_track() {
    let (mut t, pose) = tracker(PointModel::delanclip());
    for i in 0..=120 {
        *pose.lock().unwrap() = sweep(i);
        let mut config = t.config().clone();
        match i {
            20 => config.blob.threshold = 100,
            40 => config.hfov_deg = 60.0,
            60 => config.hfov_deg = PointTrackerConfig::default().hfov_deg,
            _ => {}
        }
        t.set_config(config);
        if i == 80 {
            let mut model = PointModel::delanclip();
            model.head_offset = [0.0, 0.0, -10.0];
            t.set_model(model);
            assert!(t.prev.is_some(), "same geometry keeps the solution");
            t.set_model(PointModel::delanclip());
        }
        let got = t.poll(Duration::ZERO).unwrap().expect("tracking").pose;
        if !(40..60).contains(&i) {
            assert_close(&got, &sweep(i), 1.5, 1.5);
        }
    }
    // A new threshold reaches the existing detector.
    let mut config = t.config().clone();
    config.blob.threshold = 255;
    t.set_config(config);
    assert!(t.poll(Duration::ZERO).unwrap().is_none());
    t.set_model(PointModel::cap(4.0, 6.0, 10.0));
    assert!(t.prev.is_none());
}

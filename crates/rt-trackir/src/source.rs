//! [`PoseSource`] adapter: the same ordering and P3P glue as the camera point
//! tracker (`rt-tracker-pt`), fed with on-device blobs.

use std::time::{Duration, Instant};

use rt_core::{CameraIntrinsics, Point2, Pose, PoseSource, Result, RigidTransform, TimedPose};
use rt_point::{PointModel, order_points};

use crate::TrackIr;

/// Frames without a valid pose before the previous solution is dropped.
const LOST_AFTER_FRAMES: u32 = 15;

struct Solver {
    model: PointModel,
    intrinsics: CameraIntrinsics,
    prev: Option<RigidTransform>,
    lost_frames: u32,
}

impl Solver {
    fn new(model: PointModel, intrinsics: CameraIntrinsics) -> Self {
        Self {
            model,
            intrinsics,
            prev: None,
            lost_frames: 0,
        }
    }

    fn solve(&mut self, points: &[Point2]) -> Option<Pose> {
        let solution = order_points(&self.model, points).and_then(|ordered| {
            let bearings = ordered.map(|p| self.intrinsics.normalize(p));
            rt_pnp::solve(&self.model.points[..3], &bearings, self.prev.as_ref())
        });
        match solution {
            Some(t) => {
                self.prev = Some(t);
                self.lost_frames = 0;
                Some(rt_pnp::transform_to_pose(&RigidTransform {
                    rotation: t.rotation,
                    translation: t.apply(self.model.head_offset),
                }))
            }
            None => {
                self.lost_frames = self.lost_frames.saturating_add(1);
                if self.lost_frames >= LOST_AFTER_FRAMES {
                    self.prev = None;
                }
                None
            }
        }
    }
}

/// A TrackIR with a 3-point model, producing raw head poses.
pub struct TrackIrPointSource {
    device: TrackIr,
    solver: Solver,
}

impl TrackIrPointSource {
    pub fn new(device: TrackIr, model: PointModel) -> Self {
        let solver = Solver::new(model, device.intrinsics());
        Self { device, solver }
    }

    pub fn set_model(&mut self, model: PointModel) {
        self.solver = Solver::new(model, self.solver.intrinsics);
    }

    pub fn device(&mut self) -> &mut TrackIr {
        &mut self.device
    }
}

impl PoseSource for TrackIrPointSource {
    fn name(&self) -> &str {
        self.device.model().name()
    }

    fn start(&mut self) -> Result<()> {
        self.device.start()
    }

    fn stop(&mut self) -> Result<()> {
        self.device.stop()
    }

    fn poll(&mut self, timeout: Duration) -> Result<Option<TimedPose>> {
        let points = self.device.next_points(timeout)?;
        let timestamp = Instant::now();
        Ok(self.solver.solve(points).map(|pose| TimedPose {
            pose,
            timestamp,
            confidence: 1.0,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_a_synthetic_pose() {
        let model = PointModel::delanclip();
        let intrinsics = CameraIntrinsics::from_hfov(640, 480, 51.7);
        let truth = RigidTransform {
            translation: [3.0, -2.0, 60.0],
            ..RigidTransform::IDENTITY
        };
        // Face-on neutral pose: model Y up and Z towards the camera. Camera
        // right is the wearer's left, hence the negative pose x.
        let points: Vec<Point2> = model.points[..3]
            .iter()
            .map(|&[x, y, z]| intrinsics.project(truth.apply([x, -y, -z])))
            .collect();
        let mut solver = Solver::new(model, intrinsics);
        let pose = solver.solve(&points).expect("pose");
        assert!((pose.x() + 3.0).abs() < 0.1, "{pose:?}");
        assert!((pose.y() - 2.0).abs() < 0.1, "{pose:?}");
        assert!(
            pose.yaw().abs() < 0.5 && pose.roll().abs() < 0.5,
            "{pose:?}"
        );
        assert!(solver.solve(&points[..2]).is_none());
    }
}

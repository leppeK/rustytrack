//! IR point tracker: a [`FrameSource`] feeding blob detection, point
//! ordering and P3P into raw head poses ([`PoseSource`]).

mod preview;

use std::time::{Duration, Instant};

use rt_core::{
    CameraIntrinsics, Error, FrameSource, Point2, PoseSource, Result, RigidTransform, TimedPose,
};
use rt_point::{BlobConfig, BlobDetector, PointModel, order_points};
use serde::{Deserialize, Serialize};

pub use preview::{PreviewFrame, PreviewHandle};

/// Camera field of view and blob settings for the point tracker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PointTrackerConfig {
    /// Horizontal field of view in degrees (PS3 Eye: 56 at the blue dot, 75 at red).
    pub hfov_deg: f64,
    pub blob: BlobConfig,
    /// Frames without a valid pose before the previous solution is dropped.
    pub lost_after_frames: u32,
}

impl Default for PointTrackerConfig {
    fn default() -> Self {
        Self {
            hfov_deg: 56.0,
            blob: BlobConfig::default(),
            lost_after_frames: 15,
        }
    }
}

/// Per-frame diagnostics for the GUI / CLI.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stats {
    pub frames: u64,
    pub points_seen: usize,
    pub tracking: bool,
    /// Reprojection RMS in pixels of the last solution.
    pub rms_px: f64,
}

pub struct PointTracker {
    source: Box<dyn FrameSource>,
    config: PointTrackerConfig,
    model: PointModel,
    detector: Option<BlobDetector>,
    intrinsics: Option<CameraIntrinsics>,
    prev: Option<RigidTransform>,
    lost_frames: u32,
    stats: Stats,
    /// Detections of the latest frame, kept for the preview.
    blobs: Vec<Point2>,
    ordered: Option<[Point2; 3]>,
    preview: preview::Publisher,
}

impl PointTracker {
    pub fn new(
        source: Box<dyn FrameSource>,
        model: PointModel,
        config: PointTrackerConfig,
    ) -> Self {
        Self {
            source,
            config,
            model,
            detector: None,
            intrinsics: None,
            prev: None,
            lost_frames: 0,
            stats: Stats::default(),
            blobs: Vec::new(),
            ordered: None,
            preview: preview::Publisher::default(),
        }
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Camera preview; costs nothing until the handle is read.
    pub fn preview(&self) -> PreviewHandle {
        self.preview.handle.clone()
    }

    pub fn set_model(&mut self, model: PointModel) {
        self.model = model;
        self.prev = None;
    }

    fn track(&mut self, frame: &rt_core::Frame) -> Option<RigidTransform> {
        let (w, h) = (frame.width, frame.height);
        self.blobs.clear();
        self.ordered = None;
        if self
            .intrinsics
            .is_none_or(|i| i.width != w || i.height != h)
        {
            self.intrinsics = Some(CameraIntrinsics::from_hfov(w, h, self.config.hfov_deg));
            self.detector = Some(BlobDetector::new(w, h, self.config.blob.clone()));
            self.prev = None;
        }
        let intr = self.intrinsics?;
        let pts = self.detector.as_mut()?.detect(frame);
        self.stats.points_seen = pts.len();
        self.blobs.extend_from_slice(pts);
        if pts.len() < 3 {
            return None;
        }
        let ordered = order_points(&self.model, pts)?;
        self.ordered = Some(ordered);
        let bearings = ordered.map(|p| intr.normalize(p));
        let model = &self.model.points[..3];
        let t = rt_pnp::solve(model, &bearings, self.prev.as_ref())?;
        self.stats.rms_px = rt_pnp::reprojection_rms(model, &bearings, &t) * intr.fx;
        Some(t)
    }

    fn publish_preview(&mut self, frame: &rt_core::Frame) {
        let labels = match self.model.kind {
            rt_point::ModelKind::Clip => ["ref", "top", "bottom"],
            rt_point::ModelKind::Cap => ["apex", "left", "right"],
        };
        self.preview.publish(
            frame,
            &self.blobs,
            self.ordered,
            labels,
            self.stats,
            Instant::now(),
        );
    }

    /// Move the transform's origin from the model reference point to the head pivot.
    fn to_pivot(&self, t: &RigidTransform) -> RigidTransform {
        let o = self.model.head_offset;
        RigidTransform {
            rotation: t.rotation,
            translation: t.apply(o),
        }
    }
}

impl PoseSource for PointTracker {
    fn name(&self) -> &str {
        "point tracker"
    }

    fn start(&mut self) -> Result<()> {
        self.source.start()
    }

    fn stop(&mut self) -> Result<()> {
        self.source.stop()
    }

    fn poll(&mut self, timeout: Duration) -> Result<Option<TimedPose>> {
        // Split borrow: the frame borrows `source`, tracking state is separate.
        let mut source = std::mem::replace(&mut self.source, Box::new(NullSource));
        let result = match source.next_frame(timeout) {
            Ok(frame) => {
                self.stats.frames += 1;
                let ts = frame.timestamp;
                let found = self.track(&frame);
                self.stats.tracking = found.is_some();
                self.publish_preview(&frame);
                Ok(found.map(|t| (t, ts)))
            }
            Err(e) => Err(e),
        };
        self.source = source;

        match result? {
            Some((t, timestamp)) => {
                self.prev = Some(t);
                self.lost_frames = 0;
                self.stats.tracking = true;
                Ok(Some(TimedPose {
                    pose: rt_pnp::transform_to_pose(&self.to_pivot(&t)),
                    timestamp,
                }))
            }
            None => {
                self.lost_frames += 1;
                if self.lost_frames >= self.config.lost_after_frames {
                    self.prev = None;
                }
                self.stats.tracking = false;
                Ok(None)
            }
        }
    }
}

struct NullSource;

impl FrameSource for NullSource {
    fn name(&self) -> &str {
        "null"
    }
    fn start(&mut self) -> Result<()> {
        Ok(())
    }
    fn stop(&mut self) -> Result<()> {
        Ok(())
    }
    fn next_frame(&mut self, _: Duration) -> Result<rt_core::Frame<'_>> {
        Err(Error::Other("source in use".into()))
    }
}

#[cfg(test)]
mod tests;

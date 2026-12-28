//! IR point tracker: a [`FrameSource`] feeding blob detection, point
//! ordering and P3P into raw head poses ([`PoseSource`]).

mod ae;
mod preview;
mod select;

use std::time::{Duration, Instant};

use rt_core::{
    CameraIntrinsics, Error, FrameSource, Point2, PoseSource, Result, RigidTransform, TimedPose,
};
use rt_point::{BlobConfig, BlobDetector, PointModel, ShapeModel};
use serde::{Deserialize, Serialize};

pub use ae::AeState;
pub use preview::{PreviewFrame, PreviewHandle};

/// Confidence from which the LEDs count as reliably identified.
pub const GOOD_CONFIDENCE: f32 = 0.6;
/// More blobs than this suggests reflections.
const MANY_BLOBS: usize = 6;

/// Camera field of view and blob settings for the point tracker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PointTrackerConfig {
    /// Horizontal field of view in degrees (PS3 Eye: 56 at the blue dot, 75 at red).
    pub hfov_deg: f64,
    pub blob: BlobConfig,
    /// Frames without a valid pose before the previous solution is dropped.
    pub lost_after_frames: u32,
    /// Adjust the camera exposure to the IR LEDs. Has no effect if the camera
    /// configuration sets an exposure or enables the camera's own auto mode.
    pub auto_exposure: bool,
    /// Peak luma auto-exposure aims for in the LED blobs.
    pub ae_target_peak: u8,
    /// Mean frame luma auto-exposure tries to stay below.
    pub ae_max_background: u8,
}

impl Default for PointTrackerConfig {
    fn default() -> Self {
        Self {
            hfov_deg: 56.0,
            blob: BlobConfig::default(),
            lost_after_frames: 15,
            auto_exposure: true,
            ae_target_peak: 220,
            ae_max_background: 25,
        }
    }
}

/// Per-frame diagnostics for the GUI / CLI.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stats {
    pub frames: u64,
    pub points_seen: usize,
    pub tracking: bool,
    /// Reprojection RMS in pixels; only for models of 4+ points, as three
    /// always fit exactly.
    pub rms_px: Option<f64>,
    /// 0..=1 from model geometry, blob similarity and temporal consistency.
    pub confidence: f32,
    /// Blobs discarded as too large.
    pub rejected_large: usize,
    /// Fraction of the frame at or near full brightness.
    pub saturated: f32,
    /// Current camera exposure in device units, if known.
    pub exposure: Option<i32>,
    pub ae: AeState,
}

impl Stats {
    /// Advice for the user about the current frame.
    pub fn hints(&self) -> impl Iterator<Item = &'static str> {
        let flooded = self.rejected_large > 0 || self.saturated > ae::MAX_SATURATED;
        let bad = !self.tracking || self.confidence < GOOD_CONFIDENCE;
        [
            (flooded && bad).then_some("LEDs saturated/too large (lower the exposure)"),
            (self.points_seen > MANY_BLOBS).then_some("too many bright blobs (reflections?)"),
            (self.points_seen < 3).then_some("fewer than 3 LEDs visible"),
        ]
        .into_iter()
        .flatten()
    }
}

pub struct PointTracker {
    source: Box<dyn FrameSource>,
    config: PointTrackerConfig,
    model: PointModel,
    detector: Option<BlobDetector>,
    intrinsics: Option<CameraIntrinsics>,
    shape: Option<ShapeModel>,
    prev: Option<select::Previous>,
    ae: ae::AutoExposure,
    measured: ae::Measurement,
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
            shape: ShapeModel::new(&model),
            model,
            ae: ae::AutoExposure::default(),
            measured: ae::Measurement::default(),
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

    /// Keeps the previous solution if only the head offset changed.
    pub fn set_model(&mut self, model: PointModel) {
        if model.kind != self.model.kind || model.points != self.model.points {
            self.shape = ShapeModel::new(&model);
            self.prev = None;
        }
        self.model = model;
    }

    pub fn config(&self) -> &PointTrackerConfig {
        &self.config
    }

    /// Applies new settings from the next frame on.
    pub fn set_config(&mut self, config: PointTrackerConfig) {
        if let Some(i) = self.intrinsics {
            self.intrinsics = Some(CameraIntrinsics::from_hfov(
                i.width,
                i.height,
                config.hfov_deg,
            ));
        }
        if let Some(detector) = &mut self.detector {
            detector.set_config(config.blob.clone());
        }
        self.set_auto_exposure(config.auto_exposure);
        self.config = config;
    }

    /// Whether to adjust the exposure, where the source allows it
    /// ([`FrameSource::exposure_range`]).
    pub fn set_auto_exposure(&mut self, on: bool) {
        if on != self.config.auto_exposure {
            self.ae = ae::AutoExposure::default();
            self.config.auto_exposure = on;
        }
    }

    /// The frame source, for camera controls.
    pub fn source_mut(&mut self) -> &mut dyn FrameSource {
        self.source.as_mut()
    }

    fn track(&mut self, frame: &rt_core::Frame) -> Option<select::Selection> {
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
        let detector = self.detector.as_mut()?;
        self.blobs.extend_from_slice(detector.detect(frame));
        let found = self.shape.as_ref().and_then(|shape| {
            select::select(
                &self.model,
                shape,
                &intr,
                &self.blobs,
                detector.peaks(),
                self.prev.as_ref(),
            )
        });

        let (background, saturated) = ae::frame_levels(frame);
        let confidence = found.map_or(0.0, |f| f.confidence);
        let peak = found.map_or_else(
            || detector.peaks().iter().copied().max().unwrap_or(0),
            |f| f.peak,
        );
        self.measured = ae::Measurement {
            background,
            saturated,
            peak,
            blobs: self.blobs.len(),
            rejected_large: detector.rejected_large(),
            confident: confidence >= GOOD_CONFIDENCE,
        };
        self.stats.points_seen = self.blobs.len();
        self.stats.rejected_large = detector.rejected_large();
        self.stats.saturated = saturated;
        self.stats.confidence = confidence;
        self.stats.rms_px = None;
        self.ordered = found.map(|f| f.points);
        found
    }

    fn auto_expose(&mut self) {
        let range = self.source.exposure_range();
        self.stats.exposure = self.source.exposure();
        let (true, Some(range), Some(exposure)) =
            (self.config.auto_exposure, range, self.stats.exposure)
        else {
            self.stats.ae = AeState::Off;
            return;
        };
        let (change, state) = self.ae.update(
            &self.measured,
            exposure,
            range,
            self.config.ae_target_peak,
            self.config.ae_max_background,
        );
        self.stats.ae = state;
        if let Some(value) = change {
            match self.source.set_exposure(value) {
                Ok(()) => self.stats.exposure = Some(value),
                Err(e) => {
                    log::warn!("auto exposure disabled: {e}");
                    self.config.auto_exposure = false;
                }
            }
        }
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

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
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
                Ok(found.map(|f| (f, ts)))
            }
            Err(e) => Err(e),
        };
        self.source = source;
        if result.is_ok() {
            self.auto_expose();
        }

        match result? {
            Some((found, timestamp)) => {
                let t = found.transform;
                self.prev = Some(select::Previous {
                    transform: t,
                    points: found.points,
                });
                self.lost_frames = 0;
                self.stats.tracking = true;
                Ok(Some(TimedPose {
                    pose: rt_pnp::transform_to_pose(&self.to_pivot(&t)),
                    timestamp,
                    confidence: found.confidence,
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

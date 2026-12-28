//! Linux entry points: the public [`Camera`] dispatches to the backend chosen
//! by [`CameraConfig::backend`].

use crate::config::{Backend, CameraConfig, select_by_name};
use crate::types::{ControlInfo, LatencyStats};
use crate::v4l2;
use rt_core::{Error, Frame, FrameSource, Result};
use std::time::Duration;

pub use crate::v4l2::list_devices;

pub(crate) fn resolve_device(query: &str) -> Result<String> {
    if query.starts_with("/dev/") {
        return Ok(query.to_owned());
    }
    let devices = list_devices()?;
    let names: Vec<&str> = devices.iter().map(|d| d.name.as_str()).collect();
    match select_by_name(&names, query) {
        Some(i) => Ok(devices[i].path.clone()),
        None => Err(Error::NotFound(format!("no camera matching {query:?}"))),
    }
}

/// Camera controls shared by both backends.
pub(crate) mod controls {
    use crate::config::CameraConfig;
    use rt_core::Result;

    use crate::types::ControlInfo;
    pub use crate::types::cid::*;
    /// `V4L2_EXPOSURE_AUTO`
    pub const MODE_AUTO: i64 = 0;
    /// `V4L2_EXPOSURE_MANUAL`
    pub const MODE_MANUAL: i64 = 1;
    /// `V4L2_EXPOSURE_APERTURE_PRIORITY`, the only auto mode UVC cameras have.
    pub const MODE_APERTURE_PRIORITY: i64 = 3;

    /// Switch to manual exposure.
    pub fn manual_exposure(_name: &str, mut set: impl FnMut(u32, i64) -> Result<()>) -> Result<()> {
        set(EXPOSURE_AUTO, MODE_MANUAL)
    }

    /// Apply the exposure and gain settings of `config`, warning on failure.
    /// Clamp `value` to the control's range (if known), warning when it changes.
    pub fn clamp(ranges: &[ControlInfo], name: &str, id: u32, what: &str, value: i64) -> i64 {
        match ranges.iter().find(|c| c.id == id) {
            Some(c) if c.min <= c.max && !(c.min..=c.max).contains(&value) => {
                let v = value.clamp(c.min, c.max);
                log::warn!(
                    "{name}: {what} {value} out of range {}..={}, using {v}",
                    c.min,
                    c.max
                );
                v
            }
            _ => value,
        }
    }

    pub fn apply(
        config: &CameraConfig,
        name: &str,
        ranges: &[ControlInfo],
        mut set: impl FnMut(u32, i64) -> Result<()>,
    ) {
        let warn = |what: &str, r: Result<()>| {
            if let Err(e) = r {
                log::warn!("{name}: could not set {what}: {e}");
            }
        };
        if config.auto_exposure {
            let r = set(EXPOSURE_AUTO, MODE_AUTO)
                .or_else(|_| set(EXPOSURE_AUTO, MODE_APERTURE_PRIORITY));
            warn("auto exposure", r);
        } else {
            warn("manual exposure", manual_exposure(name, &mut set));
        }
        if let Some(exposure) = config.exposure {
            let v = clamp(ranges, name, EXPOSURE_ABSOLUTE, "exposure", exposure.into());
            warn("exposure", set(EXPOSURE_ABSOLUTE, v));
        }
        // Left alone unless configured: firmware disagrees on its meaning
        // (the Delan Cam drops from 30 to 6 fps when it is set to 0).
        if let Some(on) = config.dynamic_framerate {
            warn(
                "exposure_dynamic_framerate",
                set(EXPOSURE_AUTO_PRIORITY, on.into()),
            );
        }
        if let Some(gain) = config.gain {
            let v = clamp(ranges, name, GAIN, "gain", gain.into());
            warn("gain", set(GAIN, v));
        }
    }
}

enum Inner {
    Native(v4l2::Camera),
    #[cfg(feature = "v4l-fallback")]
    V4lCrate(Box<crate::linux_v4l::Camera>),
}

macro_rules! dispatch {
    ($inner:expr, $c:ident => $body:expr) => {
        match $inner {
            Inner::Native($c) => $body,
            #[cfg(feature = "v4l-fallback")]
            Inner::V4lCrate($c) => $body,
        }
    };
}

/// A V4L2 mmap capture device.
pub struct Camera {
    inner: Inner,
    /// Exposure range offered to software auto-exposure.
    ae_range: Option<(i32, i32)>,
    exposure: Option<i32>,
    /// The user chose an exposure value, so software must leave it alone.
    fixed_exposure: bool,
    /// The camera's own auto exposure is on.
    camera_auto: bool,
    /// Controls as found when opening, for clamping.
    ranges: Vec<ControlInfo>,
}

impl Camera {
    /// Open and configure the device described by `config`.
    ///
    /// The device must offer GREY or YUYV (in preference order). Controls that
    /// the device lacks are skipped with a warning.
    pub fn open(config: &CameraConfig) -> Result<Self> {
        let inner = match config.backend {
            Backend::Native => Inner::Native(v4l2::Camera::open(config)?),
            #[cfg(feature = "v4l-fallback")]
            Backend::V4lCrate => Inner::V4lCrate(Box::new(crate::linux_v4l::Camera::open(config)?)),
            #[cfg(not(feature = "v4l-fallback"))]
            Backend::V4lCrate => {
                return Err(Error::Unsupported(
                    "built without the `v4l-fallback` feature".to_owned(),
                ));
            }
        };
        let mut camera = Self {
            inner,
            ae_range: None,
            exposure: None,
            fixed_exposure: config.exposure.is_some(),
            camera_auto: config.auto_exposure,
            ranges: Vec::new(),
        };
        camera.ranges = camera.controls();
        if let Some(c) = camera
            .ranges
            .iter()
            .find(|c| c.id == controls::EXPOSURE_ABSOLUTE)
        {
            camera.exposure = i32::try_from(c.value).ok();
            camera.ae_range = ae_range(c.min, c.max, config.fps);
        }
        Ok(camera)
    }

    /// Switch to manual exposure and set the absolute exposure value.
    pub fn set_exposure(&mut self, value: i32) -> Result<()> {
        dispatch!(&mut self.inner, c => {
            // Shared, so that the inherent methods win over `FrameSource`'s.
            let c = &*c;
            controls::manual_exposure(c.name(), |id, v| c.set_control(id, v))?;
            c.set_control(controls::EXPOSURE_ABSOLUTE, value.into())
        })?;
        self.exposure = Some(value);
        Ok(())
    }

    /// Set the gain value.
    pub fn set_gain(&mut self, value: i32) -> Result<()> {
        self.set_control(controls::GAIN, value.into())
    }

    /// Set any control by its V4L2 id (see [`Camera::controls`]), clamped to
    /// its range.
    ///
    /// Setting the exposure value stops software auto-exposure; switching the
    /// exposure mode to manual allows it again, and the camera's auto mode
    /// (0, or aperture priority if the device only has that) stops it.
    pub fn set_control(&mut self, id: u32, value: i64) -> Result<()> {
        let mut value = controls::clamp(&self.ranges, self.name(), id, "control", value);
        let mut result = dispatch!(&self.inner, c => c.set_control(id, value));
        if id == controls::EXPOSURE_AUTO && value == controls::MODE_AUTO && result.is_err() {
            value = controls::MODE_APERTURE_PRIORITY;
            result = dispatch!(&self.inner, c => c.set_control(id, value));
        }
        result?;
        match id {
            controls::EXPOSURE_AUTO => {
                self.camera_auto = value != controls::MODE_MANUAL;
                if !self.camera_auto {
                    self.fixed_exposure = false;
                    // The camera's auto mode may have moved it.
                    self.exposure = self
                        .controls()
                        .iter()
                        .find(|c| c.id == controls::EXPOSURE_ABSOLUTE)
                        .and_then(|c| i32::try_from(c.value).ok());
                }
            }
            controls::EXPOSURE_ABSOLUTE => {
                self.fixed_exposure = true;
                self.exposure = i32::try_from(value).ok();
            }
            _ => {}
        }
        Ok(())
    }

    /// Integer, boolean and menu controls with their current values.
    /// Controls whose value cannot be read report their default.
    pub fn controls(&self) -> Vec<ControlInfo> {
        dispatch!(&self.inner, c => c.controls())
    }

    /// Kernel-timestamp to dequeue delay of the frames delivered so far.
    pub fn latency_stats(&self) -> LatencyStats {
        dispatch!(&self.inner, c => c.latency_stats())
    }
}

impl FrameSource for Camera {
    fn name(&self) -> &str {
        dispatch!(&self.inner, c => c.name())
    }

    fn start(&mut self) -> Result<()> {
        dispatch!(&mut self.inner, c => c.start())
    }

    fn stop(&mut self) -> Result<()> {
        dispatch!(&mut self.inner, c => c.stop())
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Frame<'_>> {
        dispatch!(&mut self.inner, c => c.next_frame(timeout))
    }

    fn set_exposure(&mut self, value: i32) -> Result<()> {
        Camera::set_exposure(self, value)
    }

    fn set_control(&mut self, id: u32, value: i64) -> Result<()> {
        Camera::set_control(self, id, value)
    }

    fn exposure_range(&self) -> Option<(i32, i32)> {
        self.ae_range
            .filter(|_| !self.fixed_exposure && !self.camera_auto)
    }

    fn exposure(&self) -> Option<i32> {
        self.exposure.filter(|_| !self.camera_auto)
    }
}

/// The control's range, capped at the frame period (units of 100 µs) so that
/// auto-exposure never lowers the frame rate.
fn ae_range(min: i64, max: i64, fps: u32) -> Option<(i32, i32)> {
    let cap = max.min(10_000 / i64::from(fps.max(1))).max(min);
    Some((i32::try_from(min).ok()?, i32::try_from(cap).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rt_core::PixelFormat;

    fn grab(backend: Backend) {
        let config = CameraConfig {
            backend,
            ..Default::default()
        };
        let mut cam = Camera::open(&config).expect("open /dev/video0");
        // Twice, to check that stopping releases the buffers.
        for _ in 0..2 {
            cam.start().unwrap();
            let mut last = None;
            for _ in 0..10 {
                let frame = cam.next_frame(Duration::from_secs(5)).expect("frame");
                let bpp = match frame.format {
                    PixelFormat::Gray8 => 1,
                    PixelFormat::Yuyv => 2,
                };
                assert!(frame.stride >= frame.width * bpp);
                assert_eq!(frame.data.len(), (frame.stride * frame.height) as usize);
                assert!(last.is_none_or(|l| frame.sequence > l));
                last = Some(frame.sequence);
            }
            cam.stop().unwrap();
        }
        assert!(!cam.controls().is_empty());
        println!("{backend:?}: {:?}", cam.latency_stats());
    }

    /// Needs a UVC camera at /dev/video0 that offers GREY or YUYV.
    #[test]
    #[ignore = "requires hardware: a camera at /dev/video0"]
    fn opens_dev_video0_and_grabs_frames() {
        grab(Backend::Native);
        #[cfg(feature = "v4l-fallback")]
        grab(Backend::V4lCrate);
    }

    /// Needs a free camera at /dev/video0 with manual exposure.
    #[test]
    #[ignore = "requires hardware: a camera at /dev/video0"]
    fn exposure_changes_while_streaming() {
        use controls::{EXPOSURE_ABSOLUTE, EXPOSURE_AUTO, MODE_MANUAL};
        let mut cam = Camera::open(&CameraConfig::default()).expect("open /dev/video0");
        cam.start().unwrap();
        cam.next_frame(Duration::from_secs(5)).expect("frame");
        let read = |cam: &Camera| {
            cam.controls()
                .iter()
                .find(|c| c.id == EXPOSURE_ABSOLUTE)
                .map(|c| c.value)
                .expect("exposure control")
        };
        let before = read(&cam);
        for value in [200, 300] {
            FrameSource::set_control(&mut cam, EXPOSURE_ABSOLUTE, value).unwrap();
            cam.next_frame(Duration::from_secs(5)).expect("frame");
            assert_eq!(read(&cam), value);
            assert_eq!(cam.exposure_range(), None);
        }
        cam.set_control(EXPOSURE_AUTO, MODE_MANUAL).unwrap();
        assert!(cam.exposure_range().is_some());
        assert_eq!(cam.exposure(), Some(300));
        cam.set_control(EXPOSURE_ABSOLUTE, before).unwrap();
    }

    #[cfg(not(feature = "v4l-fallback"))]
    #[test]
    fn fallback_backend_needs_feature() {
        let config = CameraConfig {
            backend: Backend::V4lCrate,
            ..Default::default()
        };
        assert!(matches!(Camera::open(&config), Err(Error::Unsupported(_))));
    }
}

#[cfg(test)]
mod clamp_tests {
    use super::controls::{EXPOSURE_ABSOLUTE, clamp};
    use crate::ControlInfo;

    #[test]
    fn auto_exposure_range_fits_the_frame_period() {
        assert_eq!(super::ae_range(156, 5000, 30), Some((156, 333)));
        assert_eq!(super::ae_range(156, 5000, 120), Some((156, 156)));
        assert_eq!(super::ae_range(1, 100, 30), Some((1, 100)));
    }

    #[test]
    fn clamps_to_reported_range() {
        let r = [ControlInfo {
            id: EXPOSURE_ABSOLUTE,
            name: "exposure".into(),
            min: 156,
            max: 5000,
            step: 1,
            default: 625,
            value: 625,
        }];
        assert_eq!(clamp(&r, "cam", EXPOSURE_ABSOLUTE, "exposure", -1000), 156);
        assert_eq!(clamp(&r, "cam", EXPOSURE_ABSOLUTE, "exposure", 9000), 5000);
        assert_eq!(clamp(&r, "cam", EXPOSURE_ABSOLUTE, "exposure", 300), 300);
        assert_eq!(clamp(&[], "cam", EXPOSURE_ABSOLUTE, "exposure", -5), -5);
    }
}

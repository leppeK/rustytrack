//! Platform-independent configuration and format/device selection logic.

use rt_core::{Error, PixelFormat, Result};
use serde::{Deserialize, Serialize};

/// Which Linux capture implementation to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Backend {
    /// Direct V4L2 ioctls, zero-copy, always the newest frame.
    #[default]
    Native,
    /// The `v4l` crate; needs the `v4l-fallback` cargo feature.
    V4lCrate,
}

/// Capture configuration. Missing fields fall back to [`Default`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraConfig {
    /// Device path (`/dev/video0`) or a case-insensitive substring of the device name.
    pub device: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Pixel formats in order of preference. Only GREY (`Gray8`) and YUYV are supported.
    #[serde(with = "pixel_formats")]
    pub format_preference: Vec<PixelFormat>,
    /// Absolute exposure value in driver units (`V4L2_CID_EXPOSURE_ABSOLUTE`).
    pub exposure: Option<i32>,
    /// Gain value in driver units (`V4L2_CID_GAIN`).
    pub gain: Option<i32>,
    /// Use the camera's auto exposure instead of manual exposure.
    pub auto_exposure: bool,
    /// `exposure_dynamic_framerate` (`V4L2_CID_EXPOSURE_AUTO_PRIORITY`).
    /// `None` leaves the camera's setting untouched; vendors interpret it
    /// differently, so only set it if your camera's frame rate needs it.
    pub dynamic_framerate: Option<bool>,
    pub backend: Backend,
    /// Number of mmap buffers for the native backend (at least 2).
    pub buffers: u32,
}

impl Default for CameraConfig {
    fn default() -> Self {
        Self {
            device: "/dev/video0".to_owned(),
            width: 640,
            height: 480,
            fps: 30,
            format_preference: vec![PixelFormat::Gray8, PixelFormat::Yuyv],
            exposure: None,
            gain: None,
            auto_exposure: false,
            dynamic_framerate: None,
            backend: Backend::Native,
            buffers: 3,
        }
    }
}

impl CameraConfig {
    /// Reject configurations that can never work.
    pub fn validate(&self) -> Result<()> {
        if self.width == 0 || self.height == 0 {
            return Err(Error::Config(format!(
                "invalid frame size {}x{}",
                self.width, self.height
            )));
        }
        if self.fps == 0 {
            return Err(Error::Config("fps must be greater than zero".to_owned()));
        }
        if self.format_preference.is_empty() {
            return Err(Error::Config("format_preference is empty".to_owned()));
        }
        Ok(())
    }
}

/// Config name of a pixel format (`"gray8"` or `"yuyv"`).
pub fn pixel_format_name(format: PixelFormat) -> &'static str {
    match format {
        PixelFormat::Gray8 => "gray8",
        PixelFormat::Yuyv => "yuyv",
    }
}

/// Parse a config name for a pixel format; accepts a few common aliases.
pub fn parse_pixel_format(name: &str) -> Option<PixelFormat> {
    match name.to_ascii_lowercase().as_str() {
        "gray8" | "grey" | "gray" => Some(PixelFormat::Gray8),
        "yuyv" | "yuy2" => Some(PixelFormat::Yuyv),
        _ => None,
    }
}

/// V4L2 fourcc to a supported pixel format, if we can deliver it.
pub fn fourcc_to_pixel(fourcc: &[u8; 4]) -> Option<PixelFormat> {
    match fourcc {
        b"GREY" => Some(PixelFormat::Gray8),
        b"YUYV" => Some(PixelFormat::Yuyv),
        _ => None,
    }
}

/// V4L2 fourcc for a pixel format.
pub fn pixel_to_fourcc(format: PixelFormat) -> [u8; 4] {
    match format {
        PixelFormat::Gray8 => *b"GREY",
        PixelFormat::Yuyv => *b"YUYV",
    }
}

/// First entry of `preference` that the device supports.
pub fn choose_format(supported: &[PixelFormat], preference: &[PixelFormat]) -> Option<PixelFormat> {
    preference.iter().copied().find(|p| supported.contains(p))
}

/// Index of the first device whose name contains `query` (case-insensitive).
pub fn select_by_name(names: &[&str], query: &str) -> Option<usize> {
    let query = query.to_lowercase();
    if query.is_empty() {
        return None;
    }
    names
        .iter()
        .position(|name| name.to_lowercase().contains(&query))
}

mod pixel_formats {
    use rt_core::PixelFormat;
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[PixelFormat], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(v.iter().map(|p| super::pixel_format_name(*p)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<PixelFormat>, D::Error> {
        let names = Vec::<String>::deserialize(d)?;
        names
            .iter()
            .map(|n| {
                super::parse_pixel_format(n)
                    .ok_or_else(|| D::Error::custom(format!("unknown pixel format {n:?}")))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_640x480_at_30() {
        let c = CameraConfig::default();
        assert_eq!((c.width, c.height, c.fps), (640, 480, 30));
        assert_eq!(c.device, "/dev/video0");
        assert_eq!(
            c.format_preference,
            vec![PixelFormat::Gray8, PixelFormat::Yuyv]
        );
        assert!(!c.auto_exposure);
        assert!(c.exposure.is_none() && c.gain.is_none());
    }

    #[test]
    fn validate_rejects_bad_values() {
        let mut c = CameraConfig::default();
        assert!(c.validate().is_ok());
        c.fps = 0;
        assert!(matches!(c.validate(), Err(Error::Config(_))));
        c.fps = 60;
        c.width = 0;
        assert!(matches!(c.validate(), Err(Error::Config(_))));
        c.width = 640;
        c.format_preference.clear();
        assert!(matches!(c.validate(), Err(Error::Config(_))));
    }

    #[test]
    fn pixel_names_round_trip() {
        for p in [PixelFormat::Gray8, PixelFormat::Yuyv] {
            assert_eq!(parse_pixel_format(pixel_format_name(p)), Some(p));
        }
        assert_eq!(parse_pixel_format("GREY"), Some(PixelFormat::Gray8));
        assert_eq!(parse_pixel_format("mjpeg"), None);
    }

    #[test]
    fn fourcc_mapping() {
        assert_eq!(fourcc_to_pixel(b"GREY"), Some(PixelFormat::Gray8));
        assert_eq!(fourcc_to_pixel(b"YUYV"), Some(PixelFormat::Yuyv));
        assert_eq!(fourcc_to_pixel(b"MJPG"), None);
        assert_eq!(pixel_to_fourcc(PixelFormat::Gray8), *b"GREY");
        assert_eq!(pixel_to_fourcc(PixelFormat::Yuyv), *b"YUYV");
    }

    #[test]
    fn choose_format_follows_preference() {
        use PixelFormat::*;
        let pref = [Gray8, Yuyv];
        assert_eq!(choose_format(&[Yuyv, Gray8], &pref), Some(Gray8));
        assert_eq!(choose_format(&[Yuyv], &pref), Some(Yuyv));
        assert_eq!(choose_format(&[], &pref), None);
        assert_eq!(choose_format(&[Gray8, Yuyv], &[Yuyv]), Some(Yuyv));
        assert_eq!(choose_format(&[Gray8], &[]), None);
    }

    #[test]
    fn select_by_name_is_case_insensitive_substring() {
        let names = ["PS3 Eye Camera", "Logitech C920", "Logitech BRIO"];
        assert_eq!(select_by_name(&names, "c920"), Some(1));
        assert_eq!(select_by_name(&names, "logitech"), Some(1));
        assert_eq!(select_by_name(&names, "eye"), Some(0));
        assert_eq!(select_by_name(&names, "webcam"), None);
        assert_eq!(select_by_name(&names, ""), None);
    }
}

//! Generic UVC camera capture for rustytrack.
//!
//! Linux talks to V4L2 directly (mmap streaming, zero-copy, newest frame wins).
//! The previous `v4l`-crate backend is available with the `v4l-fallback`
//! feature and [`Backend::V4lCrate`]. Other platforms return
//! `Error::Unsupported` until their backend lands.
//!
//! Only GREY (`Gray8`) and YUYV are delivered; MJPEG is not supported.

pub mod config;
pub mod types;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(all(target_os = "linux", feature = "v4l-fallback"))]
mod linux_v4l;
#[cfg(not(target_os = "linux"))]
mod unsupported;
#[cfg(target_os = "linux")]
mod v4l2;

pub use config::{Backend, CameraConfig};
pub use types::{ControlInfo, DeviceInfo, FormatInfo, FrameInterval, LatencyStats, SizeInfo};

#[cfg(target_os = "linux")]
pub use linux::{Camera, list_devices};
#[cfg(not(target_os = "linux"))]
pub use unsupported::{Camera, list_devices};

//! Generic UVC camera capture for rustytrack.
//!
//! Linux uses V4L2 with mmap streaming (4 buffers). Other platforms return
//! `Error::Unsupported` until their backend lands.
//!
//! Only GREY (`Gray8`) and YUYV are delivered; MJPEG is not supported.

pub mod config;
pub mod types;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(target_os = "linux"))]
mod unsupported;

pub use config::CameraConfig;
pub use types::{ControlInfo, DeviceInfo, FormatInfo, FrameInterval, SizeInfo};

#[cfg(target_os = "linux")]
pub use linux::{Camera, list_devices};
#[cfg(not(target_os = "linux"))]
pub use unsupported::{Camera, list_devices};

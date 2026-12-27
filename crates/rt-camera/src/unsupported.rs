//! Placeholder backend for platforms without a camera implementation yet
//! (Windows will get a Media Foundation backend here).

use crate::config::CameraConfig;
use crate::types::{ControlInfo, DeviceInfo, LatencyStats};
use rt_core::{Error, Frame, FrameSource, Result};
use std::time::Duration;

const MESSAGE: &str = if cfg!(target_os = "windows") {
    "Media Foundation backend not yet implemented"
} else {
    "no camera backend for this platform"
};

/// Uninhabited: [`Camera::open`] never succeeds on this platform.
pub enum Camera {}

pub fn list_devices() -> Result<Vec<DeviceInfo>> {
    Err(Error::Unsupported(MESSAGE.to_owned()))
}

impl Camera {
    pub fn open(_config: &CameraConfig) -> Result<Self> {
        Err(Error::Unsupported(MESSAGE.to_owned()))
    }

    pub fn set_exposure(&mut self, _value: i32) -> Result<()> {
        match *self {}
    }

    pub fn set_gain(&mut self, _value: i32) -> Result<()> {
        match *self {}
    }

    pub fn set_control(&mut self, _id: u32, _value: i64) -> Result<()> {
        match *self {}
    }

    pub fn latency_stats(&self) -> LatencyStats {
        match *self {}
    }

    pub fn controls(&self) -> Vec<ControlInfo> {
        match *self {}
    }
}

impl FrameSource for Camera {
    fn name(&self) -> &str {
        match *self {}
    }

    fn start(&mut self) -> Result<()> {
        match *self {}
    }

    fn stop(&mut self) -> Result<()> {
        match *self {}
    }

    fn next_frame(&mut self, _timeout: Duration) -> Result<Frame<'_>> {
        match *self {}
    }
}

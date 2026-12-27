//! Userspace driver for NaturalPoint TrackIR 4 and 5 on Linux and Windows
//! through libusb. The camera detects blobs itself; this crate uploads the
//! user-supplied firmware, configures the camera and decodes the blob stream.
//!
//! The protocol was reverse engineered by the linuxtrack project
//! (<https://github.com/uglyDwarf/linuxtrack>); the logic here is ported from
//! it under its MIT license:
//!
//! > Copyright (c) 2009 Tulthix, uglyDwarf
//! >
//! > Permission is hereby granted, free of charge, to any person obtaining a
//! > copy of this software and associated documentation files (the "Software"),
//! > to deal in the Software without restriction, including without limitation
//! > the rights to use, copy, modify, merge, publish, distribute, sublicense,
//! > and/or sell copies of the Software, and to permit persons to whom the
//! > Software is furnished to do so, subject to the following conditions: The
//! > above copyright notice and this permission notice shall be included in all
//! > copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED
//! > "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED.
//!
//! **Not yet tested on hardware.**

mod firmware;
mod parser;
mod protocol;
mod source;

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rt_core::{CameraIntrinsics, Error, Point2, Result};
use rusb::{Context, Device, DeviceHandle, UsbContext};

pub use firmware::{extract_firmware, firmware_dir};
pub use parser::MAX_POINTS;
pub use protocol::firmware_checksum;
pub use source::TrackIrPointSource;

use parser::{Geometry, Parser};
use protocol::{Camera, Settings, Transport};

pub const VENDOR_ID: u16 = 0x131d;

const PACKET_SIZE: usize = 16384;
const INTERFACE: u8 = 0;
const CONFIGURATION: u8 = 1;
const OUT_EP: u8 = 0x01;
const IN_EP: u8 = 0x82;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    Tir4,
    Tir5,
    Tir5V2,
    Tir5V3,
}

impl Model {
    const ALL: [Model; 4] = [Model::Tir4, Model::Tir5, Model::Tir5V2, Model::Tir5V3];

    pub fn product_id(self) -> u16 {
        match self {
            Model::Tir4 => 0x0156,
            Model::Tir5 => 0x0157,
            Model::Tir5V2 => 0x0158,
            Model::Tir5V3 => 0x0159,
        }
    }

    pub fn from_product_id(pid: u16) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.product_id() == pid)
    }

    pub fn name(self) -> &'static str {
        match self {
            Model::Tir4 => "TrackIR 4",
            Model::Tir5 => "TrackIR 5",
            Model::Tir5V2 => "TrackIR 5 (rev 2)",
            Model::Tir5V3 => "TrackIR 5 (rev 3)",
        }
    }

    /// Size of the coordinate space of [`TrackIr::next_points`].
    pub fn resolution(self) -> (u32, u32) {
        match self {
            // The device reports x at twice this width; it is halved.
            Model::Tir4 => (400, 300),
            _ => (640, 480),
        }
    }

    /// NaturalPoint's published horizontal field of view in degrees
    /// (<https://www.trackir.com/trackir5/>, comparison table).
    pub fn hfov_deg(self) -> f64 {
        match self {
            Model::Tir4 => 46.0,
            _ => 51.7,
        }
    }

    /// Firmware file name (without `.gz`), if the model needs one.
    pub fn firmware_name(self) -> Option<&'static str> {
        match self {
            Model::Tir4 => Some("tir4.fw"),
            Model::Tir5 => Some("tir5.fw"),
            Model::Tir5V2 => Some("tir5v2.fw"),
            Model::Tir5V3 => None,
        }
    }
}

/// Defaults follow linuxtrack's `linuxtrack1.conf`.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackIrConfig {
    /// On-device brightness threshold; clamped to 30..=253 (not on rev 3).
    pub threshold: u8,
    /// The camera's own IR illumination, needed for reflective markers.
    pub ir_led: bool,
    /// 5..=7.
    pub ir_brightness: u8,
    /// Show the "tracking" status light.
    pub status_led: bool,
    /// 0..=3.
    pub status_brightness: u8,
    /// Smallest and largest accepted blob, in pixels.
    pub min_blob: u32,
    pub max_blob: u32,
    /// Flip x, should the image turn out to be mirrored.
    pub mirror_x: bool,
    /// Overrides [`Model::hfov_deg`].
    pub hfov_deg: Option<f64>,
    /// Overrides [`firmware_dir`].
    pub firmware_dir: Option<PathBuf>,
}

impl Default for TrackIrConfig {
    fn default() -> Self {
        Self {
            threshold: 140,
            ir_led: true,
            ir_brightness: 7,
            status_led: true,
            status_brightness: 0,
            min_blob: 4,
            max_blob: 2500,
            mirror_x: false,
            hfov_deg: None,
            firmware_dir: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Value to pass to [`TrackIr::open`].
    pub index: usize,
    pub model: Model,
    pub bus: u8,
    pub address: u8,
}

fn usb_error(e: rusb::Error) -> Error {
    match e {
        rusb::Error::Access => Error::Device(
            "USB access denied (Linux: install the udev rule, see rt-trackir/README.md)".into(),
        ),
        rusb::Error::NotSupported => {
            Error::Device("USB operation not supported (Windows: install WinUSB with Zadig)".into())
        }
        e => Error::Device(format!("USB: {e}")),
    }
}

struct Usb(DeviceHandle<Context>);

impl Transport for Usb {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        let n = self
            .0
            .write_bulk(OUT_EP, data, Duration::from_millis(500))
            .map_err(usb_error)?;
        if n != data.len() {
            return Err(Error::Device("short USB write".into()));
        }
        Ok(())
    }

    fn recv(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize> {
        match self.0.read_bulk(IN_EP, buf, timeout) {
            Ok(n) => Ok(n),
            Err(rusb::Error::Timeout) => Ok(0),
            Err(e) => Err(usb_error(e)),
        }
    }
}

fn cameras() -> Result<Vec<(Model, Device<Context>)>> {
    let context = Context::new().map_err(usb_error)?;
    let devices = context.devices().map_err(usb_error)?;
    Ok(devices
        .iter()
        .filter_map(|d| {
            let x = d.device_descriptor().ok()?;
            (x.vendor_id() == VENDOR_ID)
                .then(|| Model::from_product_id(x.product_id()))
                .flatten()
                .map(|m| (m, d))
        })
        .collect())
}

/// An opened, streaming TrackIR. Dropping it stops the camera.
pub struct TrackIr {
    camera: Camera<Usb>,
    parser: Parser,
    buffer: Box<[u8]>,
    intrinsics: CameraIntrinsics,
    running: bool,
}

impl TrackIr {
    /// All connected supported TrackIRs.
    pub fn list() -> Result<Vec<DeviceInfo>> {
        Ok(cameras()?
            .iter()
            .enumerate()
            .map(|(index, (model, d))| DeviceInfo {
                index,
                model: *model,
                bus: d.bus_number(),
                address: d.address(),
            })
            .collect())
    }

    /// Opens, initializes and starts the `index`-th camera of
    /// [`TrackIr::list`]. Takes a few seconds (firmware upload).
    pub fn open(index: usize, config: TrackIrConfig) -> Result<Self> {
        let (model, device) = cameras()?
            .into_iter()
            .nth(index)
            .ok_or_else(|| Error::NotFound(format!("TrackIR #{index}")))?;
        // Load before touching the device so a missing file fails fast.
        let firmware = match model.firmware_name() {
            Some(name) => {
                let dir = match &config.firmware_dir {
                    Some(d) => d.clone(),
                    None => firmware_dir()?,
                };
                Some(firmware::load(&dir, name)?)
            }
            None => None,
        };

        let handle = device.open().map_err(usb_error)?;
        // Unsupported (and unneeded) on Windows.
        let _ = handle.set_auto_detach_kernel_driver(true);
        if handle.active_configuration().map_err(usb_error)? != CONFIGURATION {
            handle
                .set_active_configuration(CONFIGURATION)
                .map_err(usb_error)?;
        }
        handle.claim_interface(INTERFACE).map_err(usb_error)?;

        let settings = Settings {
            threshold: config.threshold,
            ir_led: config.ir_led,
            ir_brightness: config.ir_brightness.clamp(5, 7),
            status_led: config.status_led,
            status_brightness: config.status_brightness.min(3),
        };
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |d| d.subsec_nanos());
        let mut camera = Camera::new(Usb(handle), model, settings, seed);
        camera.init(firmware.as_deref())?;

        let (width, height) = model.resolution();
        let hfov = config.hfov_deg.unwrap_or(model.hfov_deg());
        Ok(Self {
            camera,
            parser: Parser::new(Geometry {
                min_points: config.min_blob,
                max_points: config.max_blob,
                mirror_x: config.mirror_x,
                ..Geometry::new(model)
            }),
            buffer: vec![0; PACKET_SIZE].into_boxed_slice(),
            intrinsics: CameraIntrinsics::from_hfov(width, height, hfov),
            running: true,
        })
    }

    pub fn model(&self) -> Model {
        self.camera.model
    }

    pub fn intrinsics(&self) -> CameraIntrinsics {
        self.intrinsics
    }

    /// `false` if the device reported an unexpected checksum after upload.
    /// TrackIR 5 only warns (as linuxtrack does); TrackIR 4 fails to open.
    pub fn firmware_checksum_ok(&self) -> bool {
        self.camera.fw_checksum_ok
    }

    pub fn set_threshold(&mut self, threshold: u8) -> Result<()> {
        self.camera.settings.threshold = threshold;
        self.camera.set_threshold(threshold)
    }

    /// Resumes after [`TrackIr::stop`]. Idempotent.
    pub fn start(&mut self) -> Result<()> {
        if !self.running {
            self.parser.reset();
            self.camera.start()?;
            self.camera.set_threshold(self.camera.settings.threshold)?;
            self.running = true;
        }
        Ok(())
    }

    /// Stops streaming and turns the LEDs off. Idempotent.
    pub fn stop(&mut self) -> Result<()> {
        if self.running {
            self.camera.stop()?;
            self.running = false;
        }
        Ok(())
    }

    /// Waits for the next frame and returns its blobs in sensor pixels
    /// (origin top-left, +y down, see [`Model::resolution`]), largest first;
    /// `weight` is the blob area. The slice may be empty.
    pub fn next_points(&mut self, timeout: Duration) -> Result<&[Point2]> {
        if !self.running {
            return Err(Error::Other("TrackIR is stopped".into()));
        }
        let start = Instant::now();
        loop {
            // libusb treats a zero timeout as "forever".
            let left = timeout
                .saturating_sub(start.elapsed())
                .max(Duration::from_millis(1));
            let n = self.camera.io.recv(&mut self.buffer, left)?;
            if self.parser.feed(&self.buffer[..n]) {
                return Ok(self.parser.points());
            }
            if start.elapsed() >= timeout {
                return Err(Error::Timeout);
            }
        }
    }
}

impl Drop for TrackIr {
    fn drop(&mut self) {
        // Best effort: the device may already be gone.
        let _ = self.camera.close();
        let _ = self.camera.io.0.release_interface(INTERFACE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_ids_round_trip() {
        for m in Model::ALL {
            assert_eq!(Model::from_product_id(m.product_id()), Some(m));
        }
        assert_eq!(Model::from_product_id(0x0155), None);
    }

    #[test]
    #[ignore = "needs a TrackIR and extracted firmware"]
    fn streams_frames() {
        let mut t = TrackIr::open(0, TrackIrConfig::default()).unwrap();
        println!(
            "{} checksum ok: {}",
            t.model().name(),
            t.firmware_checksum_ok()
        );
        for _ in 0..240 {
            let points = t.next_points(Duration::from_secs(1)).unwrap();
            println!("{points:?}");
        }
    }
}

//! Userspace driver for the Sony PS3 Eye (OV534 bridge, OV7725 sensor) on
//! Linux and Windows through libusb.
//!
//! The camera streams an 8-bit Bayer mosaic (its YUYV mode cannot reach the
//! high frame rates over USB 2), so frames are delivered as
//! [`PixelFormat::Gray8`].
//!
//! Opening a camera needs the `gpl-init-tables` feature; see the README.
//!
//! Protocol ported from PS3EYEDriver (<https://github.com/inspirit/PS3EYEDriver>),
//! newly written code there being MIT licensed:
//!
//! > Copyright (c) 2014 Eugene Zatepyakin and PS3EYEDriver contributors.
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

mod bayer;
mod handoff;
mod parser;
mod regs;
mod tables;
#[cfg(feature = "gpl-init-tables")]
mod tables_gpl;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rt_core::{Error, Frame, FrameSource, PixelFormat, Result};
use rusb::{Context, Device, DeviceHandle, Direction, TransferType, UsbContext};

use handoff::{Buffer, Handoff};
use regs::Regs;
use tables::Tables;

pub const VENDOR_ID: u16 = 0x1415;
pub const PRODUCT_ID: u16 = 0x2000;

const MAX_READ_ERRORS: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// 640x480, up to 75 fps.
    Vga,
    /// 320x240, up to 187 fps.
    Qvga,
}

impl Resolution {
    pub fn size(self) -> (u32, u32) {
        match self {
            Resolution::Vga => (640, 480),
            Resolution::Qvga => (320, 240),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ps3EyeConfig {
    pub resolution: Resolution,
    /// Rounded to the nearest of [`Resolution::supported_fps`].
    pub fps: u32,
    pub exposure: u8,
    /// 0..=63; larger values are clamped.
    pub gain: u8,
    /// Automatic gain *and* exposure; `gain` and `exposure` are then ignored.
    pub auto_gain: bool,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Default for Ps3EyeConfig {
    fn default() -> Self {
        Self {
            resolution: Resolution::Qvga,
            fps: 187,
            exposure: 120,
            gain: 20,
            auto_gain: false,
            flip_h: false,
            flip_v: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Value to pass to [`Ps3Eye::open`].
    pub index: usize,
    pub bus: u8,
    pub address: u8,
    /// Hub ports from the root; stable while the camera stays in one socket.
    pub ports: Vec<u8>,
}

#[derive(Debug)]
struct Worker {
    stop: Arc<AtomicBool>,
    /// Returns the next unused sequence number.
    thread: JoinHandle<u64>,
}

/// An opened PS3 Eye. Image controls take effect immediately.
pub struct Ps3Eye {
    handle: Arc<DeviceHandle<Context>>,
    tables: &'static Tables,
    config: Ps3EyeConfig,
    name: String,
    endpoint: u8,
    handoff: Arc<Handoff>,
    raw: Buffer,
    gray: Vec<u8>,
    sequence: u64,
    worker: Option<Worker>,
}

pub(crate) fn usb_error(e: rusb::Error) -> Error {
    match e {
        rusb::Error::Access => Error::Device(
            "USB access denied (Linux: install the udev rule, see rt-ps3eye/README.md)".into(),
        ),
        rusb::Error::NotSupported => {
            Error::Device("USB operation not supported (Windows: install WinUSB with Zadig)".into())
        }
        e => Error::Device(format!("USB: {e}")),
    }
}

fn cameras() -> Result<Vec<Device<Context>>> {
    let context = Context::new().map_err(usb_error)?;
    let devices = context.devices().map_err(usb_error)?;
    Ok(devices
        .iter()
        .filter(|d| {
            d.device_descriptor()
                .is_ok_and(|x| x.vendor_id() == VENDOR_ID && x.product_id() == PRODUCT_ID)
        })
        .collect())
}

fn bulk_in_endpoint(device: &Device<Context>) -> Result<u8> {
    let config = device.active_config_descriptor().map_err(usb_error)?;
    config
        .interfaces()
        .filter(|i| i.number() == 0)
        .flat_map(|i| i.descriptors())
        .flat_map(|d| d.endpoint_descriptors())
        .find(|e| e.direction() == Direction::In && e.transfer_type() == TransferType::Bulk)
        .map(|e| e.address())
        .ok_or_else(|| Error::Device("camera has no bulk IN endpoint".into()))
}

impl Ps3Eye {
    /// All connected PS3 Eyes.
    pub fn list() -> Result<Vec<DeviceInfo>> {
        Ok(cameras()?
            .iter()
            .enumerate()
            .map(|(index, d)| DeviceInfo {
                index,
                bus: d.bus_number(),
                address: d.address(),
                ports: d.port_numbers().unwrap_or_default(),
            })
            .collect())
    }

    /// Open and initialize the `index`-th camera of [`Ps3Eye::list`].
    pub fn open(index: usize, mut config: Ps3EyeConfig) -> Result<Self> {
        let tables = tables::get()?;
        let device = cameras()?
            .into_iter()
            .nth(index)
            .ok_or_else(|| Error::NotFound(format!("PS3 Eye #{index}")))?;
        let endpoint = bulk_in_endpoint(&device)?;
        let handle = device.open().map_err(usb_error)?;
        // Unbinds gspca_ov534 on Linux; unsupported (and unneeded) elsewhere.
        let _ = handle.set_auto_detach_kernel_driver(true);
        handle.claim_interface(0).map_err(usb_error)?;

        config.fps = config.resolution.nearest_fps(config.fps);
        config.gain = config.gain.min(63);
        let (width, height) = config.resolution.size();
        let len = (width * height) as usize;
        let camera = Self {
            name: format!(
                "PS3 Eye (bus {}, device {})",
                device.bus_number(),
                device.address()
            ),
            handle: Arc::new(handle),
            tables,
            config,
            endpoint,
            handoff: Arc::new(Handoff::new(len)),
            raw: Buffer::new(len),
            gray: vec![0; len],
            sequence: 0,
            worker: None,
        };
        camera.initialize()?;
        Ok(camera)
    }

    /// The active configuration, with `fps` as actually used.
    pub fn config(&self) -> Ps3EyeConfig {
        self.config
    }

    fn regs(&self) -> Regs<'_> {
        Regs(&self.handle)
    }

    fn initialize(&self) -> Result<()> {
        let regs = self.regs();
        // Reset the bridge, then the sensor.
        regs.write(0xe7, 0x3a)?;
        regs.write(0xe0, 0x08)?;
        thread::sleep(Duration::from_millis(100));
        regs.select_sensor()?;
        regs.sensor_write(0x12, 0x80)?;
        thread::sleep(Duration::from_millis(10));

        let id = u16::from_be_bytes([regs.sensor_read(0x0a)?, regs.sensor_read(0x0b)?]);
        if id >> 8 != 0x77 {
            return Err(Error::Device(format!("unexpected sensor ID {id:#06x}")));
        }

        regs.write_all(self.tables.bridge_init)?;
        regs.set_led(true)?;
        regs.sensor_write_all(self.tables.sensor_init)?;
        regs.write(0xe0, 0x09)?;
        regs.set_led(false)
    }

    /// Program the video mode and every control, then start the sensor stream.
    fn configure_stream(&self) -> Result<()> {
        let regs = self.regs();
        let mode = self.tables.mode(self.config.resolution);
        regs.write_all(mode.bridge)?;
        regs.sensor_write_all(mode.sensor)?;

        let rate = mode
            .rates
            .iter()
            .find(|r| r.0 == self.config.fps)
            .ok_or_else(|| Error::Config(format!("no timing for {} fps", self.config.fps)))?;
        regs.sensor_write(0x11, rate.1)?;
        regs.sensor_write(0x0d, rate.2)?;
        regs.write(0xe5, rate.3)?;

        self.apply_auto_gain()?;
        // Auto white balance off, neutral colour balance.
        regs.sensor_write_all(&[(0x63, 0xaa), (0x43, 128), (0x42, 128), (0x44, 128)])?;
        self.set_hue(143)?;
        self.set_brightness(20)?;
        self.set_contrast(37)?;
        self.set_sharpness(0)?;
        self.apply_flip()?;

        regs.set_led(true)?;
        self.handle.clear_halt(self.endpoint).map_err(usb_error)?;
        regs.write(0xe0, 0x00)
    }

    fn apply_auto_gain(&self) -> Result<()> {
        let regs = self.regs();
        let auto = self.config.auto_gain;
        regs.sensor_write(0x13, if auto { 0xf7 } else { 0xf0 })?;
        let dsp = regs.sensor_read(0x64)?;
        regs.sensor_write(0x64, if auto { dsp | 0x03 } else { dsp & !0x03 })?;
        if !auto {
            self.apply_gain()?;
            self.apply_exposure()?;
        }
        Ok(())
    }

    fn apply_gain(&self) -> Result<()> {
        self.regs()
            .sensor_write(0x00, regs::gain_register(self.config.gain))
    }

    fn apply_exposure(&self) -> Result<()> {
        let regs = self.regs();
        regs.sensor_write(0x08, self.config.exposure >> 7)?;
        regs.sensor_write(0x10, self.config.exposure << 1)
    }

    fn apply_flip(&self) -> Result<()> {
        let regs = self.regs();
        // The sensor is mounted rotated: a set bit means "not flipped".
        let mut com3 = regs.sensor_read(0x0c)? & !0xc0;
        if !self.config.flip_h {
            com3 |= 0x40;
        }
        if !self.config.flip_v {
            com3 |= 0x80;
        }
        regs.sensor_write(0x0c, com3)
    }

    pub fn set_exposure(&mut self, exposure: u8) -> Result<()> {
        self.config.exposure = exposure;
        self.apply_exposure()
    }

    /// 0..=63.
    pub fn set_gain(&mut self, gain: u8) -> Result<()> {
        self.config.gain = gain.min(63);
        self.apply_gain()
    }

    pub fn set_auto_gain(&mut self, auto: bool) -> Result<()> {
        self.config.auto_gain = auto;
        self.apply_auto_gain()
    }

    pub fn set_flip(&mut self, horizontal: bool, vertical: bool) -> Result<()> {
        self.config.flip_h = horizontal;
        self.config.flip_v = vertical;
        self.apply_flip()
    }

    // The settings below revert to their defaults on the next `start`.

    /// 0..=63, default 0.
    pub fn set_sharpness(&self, value: u8) -> Result<()> {
        let value = value.min(63);
        self.regs()
            .sensor_write_all(&[(0x91, value), (0x8e, value)])
    }

    /// Default 37.
    pub fn set_contrast(&self, value: u8) -> Result<()> {
        self.regs().sensor_write(0x9c, value)
    }

    /// Default 20.
    pub fn set_brightness(&self, value: u8) -> Result<()> {
        self.regs().sensor_write(0x9b, value)
    }

    /// Default 143.
    pub fn set_hue(&self, value: u8) -> Result<()> {
        self.regs().sensor_write(0x01, value)
    }
}

/// Bulk-read loop. One read covers a whole frame, so libusb keeps the
/// endpoint queued while the frame arrives.
fn stream(
    handle: &DeviceHandle<Context>,
    endpoint: u8,
    handoff: &Handoff,
    stop: &AtomicBool,
    frame_len: usize,
    timeout: Duration,
    mut sequence: u64,
) -> u64 {
    let payloads = frame_len.div_ceil(parser::PAYLOAD_SIZE - parser::HEADER_SIZE);
    let mut transfer = vec![0; payloads * parser::PAYLOAD_SIZE];
    let mut back = Buffer::new(frame_len);
    let mut parser = parser::Parser::default();
    let mut errors = 0;

    while !stop.load(Ordering::Relaxed) {
        match handle.read_bulk(endpoint, &mut transfer, timeout) {
            Ok(n) => {
                errors = 0;
                for payload in transfer[..n].chunks(parser::PAYLOAD_SIZE) {
                    if parser.push(payload, &mut back.data) {
                        back.timestamp = Instant::now();
                        back.sequence = sequence;
                        sequence += 1;
                        handoff.publish(&mut back);
                    }
                }
            }
            Err(rusb::Error::Timeout) => {}
            Err(e) => {
                errors += 1;
                if e == rusb::Error::NoDevice || errors >= MAX_READ_ERRORS {
                    handoff.fail(format!("PS3 Eye stream failed: {e}"));
                    break;
                }
                if e == rusb::Error::Pipe {
                    // A failure here shows up again on the next read.
                    let _ = handle.clear_halt(endpoint);
                }
            }
        }
    }
    sequence
}

impl FrameSource for Ps3Eye {
    fn name(&self) -> &str {
        &self.name
    }

    fn start(&mut self) -> Result<()> {
        if self.worker.is_some() {
            return Ok(());
        }
        self.configure_stream()?;
        self.handoff.reset();

        let stop = Arc::new(AtomicBool::new(false));
        let (handle, handoff, flag) = (self.handle.clone(), self.handoff.clone(), stop.clone());
        let (endpoint, len, sequence) = (self.endpoint, self.gray.len(), self.sequence);
        let timeout = Duration::from_millis(200 + 3000 / u64::from(self.config.fps));
        let thread = thread::Builder::new()
            .name("ps3eye-usb".into())
            .spawn(move || stream(&handle, endpoint, &handoff, &flag, len, timeout, sequence))?;
        self.worker = Some(Worker { stop, thread });
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        worker.stop.store(true, Ordering::Relaxed);
        let regs = self.regs();
        let result = regs.write(0xe0, 0x09).and_then(|()| regs.set_led(false));
        match worker.thread.join() {
            Ok(sequence) => self.sequence = sequence,
            Err(_) => return Err(Error::Device("PS3 Eye USB thread panicked".into())),
        }
        result
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Frame<'_>> {
        if self.worker.is_none() {
            return Err(Error::Device("PS3 Eye is not streaming".into()));
        }
        self.handoff.take(&mut self.raw, timeout)?;
        let (width, height) = self.config.resolution.size();
        bayer::to_gray(&self.raw.data, &mut self.gray, width as usize);
        Ok(Frame {
            width,
            height,
            stride: width,
            format: PixelFormat::Gray8,
            data: &self.gray,
            timestamp: self.raw.timestamp,
            sequence: self.raw.sequence,
        })
    }
}

impl Drop for Ps3Eye {
    fn drop(&mut self) {
        // Nothing to do about errors here; the camera may already be unplugged.
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(feature = "gpl-init-tables"))]
    #[test]
    fn open_without_tables_is_unsupported() {
        let result = Ps3Eye::open(0, Ps3EyeConfig::default());
        assert!(matches!(result, Err(Error::Unsupported(_))));
    }

    #[cfg(feature = "gpl-init-tables")]
    #[test]
    #[ignore = "needs a PS3 Eye"]
    fn hardware_streams_every_mode() {
        for (resolution, fps) in [(Resolution::Qvga, 187), (Resolution::Vga, 75)] {
            let config = Ps3EyeConfig {
                resolution,
                fps,
                ..Ps3EyeConfig::default()
            };
            let mut camera = Ps3Eye::open(0, config).unwrap();
            for _restart in 0..2 {
                camera.start().unwrap();
                let timeout = Duration::from_secs(1);
                let first = camera.next_frame(timeout).unwrap().sequence;
                let begin = Instant::now();
                let mut last = first;
                while begin.elapsed() < Duration::from_secs(2) {
                    last = camera.next_frame(timeout).unwrap().sequence;
                }
                let measured = (last - first) as f64 / begin.elapsed().as_secs_f64();
                println!("{resolution:?}: {measured:.1} fps");
                assert!(measured > f64::from(fps) * 0.9);
                camera.stop().unwrap();
            }
        }
    }
}

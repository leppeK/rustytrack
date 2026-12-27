//! V4L2 backend: device enumeration, format negotiation and mmap capture.

use crate::config::{
    CameraConfig, choose_format, fourcc_to_pixel, pixel_to_fourcc, select_by_name,
};
use crate::types::{ControlInfo, DeviceInfo, FormatInfo, FrameInterval, SizeInfo};
use rt_core::{Error, Frame, FrameSource, PixelFormat, Result};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};
use v4l::buffer::Type;
use v4l::capability::Flags as CapFlags;
use v4l::control::{Control, Type as CtrlType, Value};
use v4l::frameinterval::FrameIntervalEnum;
use v4l::framesize::FrameSizeEnum;
use v4l::io::mmap::Stream;
use v4l::io::traits::{CaptureStream, Stream as _};
use v4l::video::Capture;
use v4l::{Device, Format, FourCC};

const BUFFER_COUNT: u32 = 4;
const CID_GAIN: u32 = 0x0098_0913;
const CID_EXPOSURE_AUTO: u32 = 0x009a_0901;
const CID_EXPOSURE_ABSOLUTE: u32 = 0x009a_0902;
/// `V4L2_EXPOSURE_AUTO`
const EXPOSURE_AUTO: i64 = 0;
/// `V4L2_EXPOSURE_MANUAL`
const EXPOSURE_MANUAL: i64 = 1;

/// Enumerate V4L2 capture devices with their formats, sizes and intervals.
/// Nodes that cannot be opened or are not capture devices are skipped.
pub fn list_devices() -> Result<Vec<DeviceInfo>> {
    let mut out = Vec::new();
    for node in v4l::context::enum_devices() {
        let Ok(dev) = Device::with_path(node.path()) else {
            continue;
        };
        let Ok(caps) = dev.query_caps() else {
            continue;
        };
        if !caps.capabilities.contains(CapFlags::VIDEO_CAPTURE) {
            continue;
        }
        out.push(DeviceInfo {
            path: node.path().to_string_lossy().into_owned(),
            name: caps.card,
            driver: caps.driver,
            bus: caps.bus,
            formats: enum_formats(&dev),
        });
    }
    Ok(out)
}

fn enum_formats(dev: &Device) -> Vec<FormatInfo> {
    let Ok(descs) = dev.enum_formats() else {
        return Vec::new();
    };
    descs
        .into_iter()
        .map(|desc| {
            let sizes = dev
                .enum_framesizes(desc.fourcc)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|fs| match fs.size {
                    FrameSizeEnum::Discrete(d) => Some(SizeInfo {
                        width: d.width,
                        height: d.height,
                        intervals: enum_intervals(dev, desc.fourcc, d.width, d.height),
                    }),
                    FrameSizeEnum::Stepwise(_) => None,
                })
                .collect();
            FormatInfo {
                fourcc: desc.fourcc.repr,
                description: desc.description,
                sizes,
            }
        })
        .collect()
}

fn enum_intervals(dev: &Device, fourcc: FourCC, width: u32, height: u32) -> Vec<FrameInterval> {
    dev.enum_frameintervals(fourcc, width, height)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|fi| match fi.interval {
            FrameIntervalEnum::Discrete(f) => Some(FrameInterval {
                numerator: f.numerator,
                denominator: f.denominator,
            }),
            FrameIntervalEnum::Stepwise(_) => None,
        })
        .collect()
}

fn io_err(e: io::Error) -> Error {
    Error::Io(e)
}

fn resolve_device(query: &str) -> Result<String> {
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

/// A V4L2 mmap capture device.
///
/// `stream` must stay declared before `dev` so it is dropped (unmapped and
/// stopped) before the device handle closes.
pub struct Camera {
    stream: Stream<'static>,
    dev: Device,
    name: String,
    width: u32,
    height: u32,
    stride: u32,
    format: PixelFormat,
    running: bool,
    sequence: u64,
    /// Copy of the last complete frame (preallocated, reused).
    frame: Vec<u8>,
    /// Buffers are queued and STREAMON was issued (first `next()` done).
    streaming: bool,
}

impl Camera {
    /// Open and configure the device described by `config`.
    ///
    /// The device must offer GREY or YUYV (in preference order). Controls that
    /// the device lacks are skipped with a warning.
    pub fn open(config: &CameraConfig) -> Result<Self> {
        config.validate()?;
        let path = resolve_device(&config.device)?;
        let dev = Device::with_path(Path::new(&path)).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                Error::NotFound(path.clone())
            } else {
                io_err(e)
            }
        })?;

        let caps = dev.query_caps().map_err(io_err)?;
        if !caps.capabilities.contains(CapFlags::VIDEO_CAPTURE) {
            return Err(Error::Unsupported(format!(
                "{path} is not a video capture device"
            )));
        }

        let offered = dev.enum_formats().map_err(io_err)?;
        let supported: Vec<PixelFormat> = offered
            .iter()
            .filter_map(|f| fourcc_to_pixel(&f.fourcc.repr))
            .collect();
        let Some(format) = choose_format(&supported, &config.format_preference) else {
            let mjpeg = offered.iter().any(|f| &f.fourcc.repr == b"MJPG");
            return Err(Error::Unsupported(if mjpeg {
                format!(
                    "{path} offers only MJPEG, which is not supported; GREY or YUYV is required"
                )
            } else {
                format!("{path} offers no GREY or YUYV format")
            }));
        };

        let requested = pixel_to_fourcc(format);
        let fmt = dev
            .set_format(&Format::new(
                config.width,
                config.height,
                FourCC::new(&requested),
            ))
            .map_err(io_err)?;
        if fmt.fourcc.repr != requested {
            return Err(Error::Device(format!(
                "driver refused format {:?}, returned {:?}",
                String::from_utf8_lossy(&requested),
                String::from_utf8_lossy(&fmt.fourcc.repr)
            )));
        }
        if (fmt.width, fmt.height) != (config.width, config.height) {
            log::warn!(
                "{path}: requested {}x{}, driver chose {}x{}",
                config.width,
                config.height,
                fmt.width,
                fmt.height
            );
        }
        let stride = if fmt.stride > 0 {
            fmt.stride
        } else {
            fmt.width * bytes_per_pixel(format)
        };

        let params = dev
            .set_params(&v4l::video::capture::Parameters::with_fps(config.fps))
            .map_err(io_err)?;
        let interval = params.interval;
        if interval.numerator == 0
            || interval.denominator as u64 != config.fps as u64 * interval.numerator as u64
        {
            log::warn!(
                "{path}: requested {} fps, driver set interval {}/{}",
                config.fps,
                interval.numerator,
                interval.denominator
            );
        }

        let stream =
            Stream::with_buffers(&dev, Type::VideoCapture, BUFFER_COUNT).map_err(io_err)?;
        let name = caps.card;

        let cam = Self {
            stream,
            dev,
            name,
            width: fmt.width,
            height: fmt.height,
            stride,
            format,
            running: false,
            sequence: 0,
            frame: Vec::with_capacity((stride * fmt.height) as usize),
            streaming: false,
        };
        let auto = if config.auto_exposure {
            EXPOSURE_AUTO
        } else {
            EXPOSURE_MANUAL
        };
        cam.set_control_or_warn(CID_EXPOSURE_AUTO, auto, "auto exposure");
        if let Some(exposure) = config.exposure {
            cam.set_control_or_warn(CID_EXPOSURE_ABSOLUTE, exposure as i64, "exposure");
        }
        if let Some(gain) = config.gain {
            cam.set_control_or_warn(CID_GAIN, gain as i64, "gain");
        }
        Ok(cam)
    }

    /// Switch to manual exposure and set the absolute exposure value.
    pub fn set_exposure(&mut self, value: i32) -> Result<()> {
        self.set_control(CID_EXPOSURE_AUTO, EXPOSURE_MANUAL)?;
        self.set_control(CID_EXPOSURE_ABSOLUTE, value as i64)
    }

    /// Set the gain value.
    pub fn set_gain(&mut self, value: i32) -> Result<()> {
        self.set_control(CID_GAIN, value as i64)
    }

    /// Integer, boolean and menu controls with their current values.
    /// Controls whose value cannot be read report their default.
    pub fn controls(&self) -> Vec<ControlInfo> {
        let descs = match self.dev.query_controls() {
            Ok(d) => d,
            Err(e) => {
                log::warn!("{}: cannot query controls: {e}", self.name);
                return Vec::new();
            }
        };
        descs
            .into_iter()
            .filter(|d| {
                matches!(
                    d.typ,
                    CtrlType::Integer
                        | CtrlType::Boolean
                        | CtrlType::Menu
                        | CtrlType::IntegerMenu
                        | CtrlType::Integer64
                )
            })
            .map(|d| {
                let value = match self.dev.control(d.id) {
                    Ok(Control {
                        value: Value::Integer(v),
                        ..
                    }) => v,
                    Ok(Control {
                        value: Value::Boolean(b),
                        ..
                    }) => b as i64,
                    _ => d.default,
                };
                ControlInfo {
                    id: d.id,
                    name: d.name,
                    min: d.minimum,
                    max: d.maximum,
                    step: d.step,
                    default: d.default,
                    value,
                }
            })
            .collect()
    }

    /// `poll()` the device for a filled buffer. `Ok(false)` on timeout.
    fn wait_readable(&self, timeout: Duration) -> Result<bool> {
        let mut pfd = libc::pollfd {
            fd: self.dev.handle().fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        loop {
            // SAFETY: `pfd` is a valid pollfd for the duration of the call.
            let n = unsafe { libc::poll(&mut pfd, 1, ms) };
            if n >= 0 {
                return Ok(n > 0);
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(Error::Io(e));
            }
        }
    }

    fn set_control(&self, id: u32, value: i64) -> Result<()> {
        self.dev
            .set_control(Control {
                id,
                value: Value::Integer(value),
            })
            .map_err(|e| Error::Device(format!("control {id:#x} = {value}: {e}")))
    }

    fn set_control_or_warn(&self, id: u32, value: i64, what: &str) {
        if let Err(e) = self.set_control(id, value) {
            log::warn!("{}: could not set {what}: {e}", self.name);
        }
    }
}

fn bytes_per_pixel(format: PixelFormat) -> u32 {
    match format {
        PixelFormat::Gray8 => 1,
        PixelFormat::Yuyv => 2,
    }
}

fn map_stream_err(e: io::Error) -> Error {
    if e.kind() == io::ErrorKind::TimedOut {
        Error::Timeout
    } else {
        Error::Io(e)
    }
}

impl FrameSource for Camera {
    fn name(&self) -> &str {
        &self.name
    }

    fn start(&mut self) -> Result<()> {
        // Buffers are queued and STREAMON is issued by the first `next()`,
        // which is how the v4l mmap stream works; nothing to do here.
        self.running = true;
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        if !self.running {
            return Ok(());
        }
        self.running = false;
        self.streaming = false;
        self.stream.stop().map_err(io_err)
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Frame<'_>> {
        if !self.running {
            self.start()?;
        }
        let deadline = Instant::now() + timeout;
        let expected = self.stride as usize * self.height as usize;
        // v4l's own timeout is unusable: on timeout `next()` has already
        // requeued the previous buffer and the following call requeues it
        // again (EINVAL). Wait for readiness ourselves and let `next()` block.
        self.stream.clear_timeout();
        loop {
            if self.streaming {
                let left = deadline.saturating_duration_since(Instant::now());
                if !self.wait_readable(left)? {
                    return Err(Error::Timeout);
                }
            }
            self.streaming = true;
            let (buf, meta) = self.stream.next().map_err(map_stream_err)?;
            let used = match meta.bytesused as usize {
                0 => buf.len(),
                n => n.min(buf.len()),
            };
            // UVC drivers hand back short/corrupt frames (e.g. the first
            // frames after STREAMON); never pass those on.
            if used < expected {
                log::debug!(
                    "{}: dropping short frame ({used} < {expected} bytes)",
                    self.name
                );
                if Instant::now() >= deadline {
                    return Err(Error::Timeout);
                }
                continue;
            }
            // Copy out so the mmap buffer is requeued immediately; this also
            // sidesteps returning a borrow from inside the retry loop.
            self.frame.clear();
            self.frame.extend_from_slice(&buf[..expected]);
            break;
        }
        let buf = &self.frame;
        let sequence = self.sequence;
        self.sequence += 1;
        Ok(Frame {
            width: self.width,
            height: self.height,
            stride: self.stride,
            format: self.format,
            data: &buf[..expected],
            timestamp: Instant::now(),
            sequence,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a UVC camera at /dev/video0 that offers GREY or YUYV.
    #[test]
    #[ignore = "requires hardware: a camera at /dev/video0"]
    fn opens_dev_video0_and_grabs_frames() {
        let config = CameraConfig::default();
        let mut cam = Camera::open(&config).expect("open /dev/video0");
        cam.start().unwrap();
        let width = cam.width;
        for _ in 0..10 {
            let frame = cam.next_frame(Duration::from_secs(5)).expect("frame");
            assert_eq!(frame.width, width);
            assert!(frame.stride >= frame.width * bytes_per_pixel(frame.format));
            assert!(!frame.data.is_empty());
        }
        cam.stop().unwrap();
    }
}

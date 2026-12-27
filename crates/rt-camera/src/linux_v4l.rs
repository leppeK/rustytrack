//! Fallback backend built on the `v4l` crate (feature `v4l-fallback`).

use crate::config::{CameraConfig, choose_format, fourcc_to_pixel, pixel_to_fourcc};
use crate::linux::{controls, resolve_device};
use crate::types::{ControlInfo, LatencyStats};
use crate::v4l2::{bytes_per_pixel, clock};
use rt_core::{Error, Frame, FrameSource, PixelFormat, Result};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};
use v4l::buffer::{Flags as BufFlags, Type};
use v4l::capability::Flags as CapFlags;
use v4l::control::{Control, Type as CtrlType, Value};
use v4l::io::mmap::Stream;
use v4l::io::traits::{CaptureStream, Stream as _};
use v4l::video::Capture;
use v4l::{Device, Format, FourCC};

const BUFFER_COUNT: u32 = 4;

fn io_err(e: io::Error) -> Error {
    Error::Io(e)
}

/// A V4L2 mmap capture device.
///
/// `stream` must stay declared before `dev` so it is dropped (unmapped and
/// stopped) before the device handle closes.
pub struct Camera {
    latency: LatencyStats,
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
            latency: LatencyStats::default(),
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
        let ranges = cam.controls();
        controls::apply(config, &cam.name, &ranges, |id, v| cam.set_control(id, v));
        Ok(cam)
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

    pub fn latency_stats(&self) -> LatencyStats {
        self.latency
    }

    pub fn set_control(&self, id: u32, value: i64) -> Result<()> {
        self.dev
            .set_control(Control {
                id,
                value: Value::Integer(value),
            })
            .map_err(|e| Error::Device(format!("control {id:#x} = {value}: {e}")))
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
        let timestamp = loop {
            if self.streaming {
                let left = deadline.saturating_duration_since(Instant::now());
                if !self.wait_readable(left)? {
                    return Err(Error::Timeout);
                }
            }
            self.streaming = true;
            let (buf, meta) = self.stream.next().map_err(map_stream_err)?;
            #[allow(clippy::unnecessary_cast)]
            let (timestamp, delay) = clock::kernel_timestamp(
                meta.timestamp.sec as i64,
                meta.timestamp.usec as i64,
                meta.flags.bits() & BufFlags::TIMESTAMP_MASK.bits()
                    == BufFlags::TIMESTAMP_MONOTONIC.bits(),
            );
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
            if let Some(delay) = delay {
                self.latency.record(delay);
            }
            break timestamp;
        };
        let buf = &self.frame;
        let sequence = self.sequence;
        self.sequence += 1;
        Ok(Frame {
            width: self.width,
            height: self.height,
            stride: self.stride,
            format: self.format,
            data: &buf[..expected],
            timestamp,
            sequence,
        })
    }
}

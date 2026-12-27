//! Format negotiation and zero-copy mmap streaming.

use super::device::{Device, c_string, node_caps};
use super::sys::{self, Zeroable};
use super::{bytes_per_pixel, clock};
use crate::config::{CameraConfig, choose_format, pixel_to_fourcc};
use crate::linux::{controls, resolve_device};
use crate::types::{ControlInfo, LatencyStats};
use rt_core::{Error, Frame, FrameSource, PixelFormat, Result};
use std::io;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

const MIN_BUFFERS: u32 = 2;
/// Log latency statistics every this many frames.
const LOG_INTERVAL: u64 = 600;

/// What we need to know about a dequeued buffer.
#[derive(Debug, Clone, Copy)]
struct Dequeued {
    index: u32,
    bytesused: u32,
    flags: u32,
    sequence: u32,
    sec: i64,
    usec: i64,
}

/// The driver's capture queue, abstracted for testing.
trait BufferQueue {
    /// `Ok(None)` if no filled buffer is waiting.
    fn dequeue(&mut self) -> io::Result<Option<Dequeued>>;
    fn requeue(&mut self, index: u32) -> io::Result<()>;
}

/// Dequeue everything that is waiting, keep the newest good buffer and hand
/// all others straight back. Returns it with the number of good but stale
/// buffers skipped. `limit` bounds the work if the producer keeps up with us.
fn drain_newest(
    queue: &mut impl BufferQueue,
    expected: usize,
    limit: u32,
) -> io::Result<(Option<Dequeued>, u64)> {
    let mut newest: Option<Dequeued> = None;
    let mut stale = 0;
    for _ in 0..limit {
        let buf = match queue.dequeue() {
            Ok(Some(buf)) => buf,
            Ok(None) => break,
            // Deliver what we have; a persistent error shows up next time.
            Err(_) if newest.is_some() => break,
            Err(e) => return Err(e),
        };
        if buf.flags & sys::BUF_FLAG_ERROR != 0 || (buf.bytesused as usize) < expected {
            log::debug!(
                "dropping bad frame ({} of {expected} bytes, flags {:#x})",
                buf.bytesused,
                buf.flags
            );
            queue.requeue(buf.index)?;
        } else if let Some(old) = newest.replace(buf) {
            stale += 1;
            queue.requeue(old.index)?;
        }
    }
    Ok((newest, stale))
}

fn capture_buffer(index: u32) -> sys::Buffer {
    let mut buf = sys::Buffer::zeroed();
    buf.index = index;
    buf.type_ = sys::BUF_TYPE_VIDEO_CAPTURE;
    buf.memory = sys::MEMORY_MMAP;
    buf
}

impl BufferQueue for &Device {
    // `timeval` fields are narrower than `i64` on some 32-bit targets.
    #[allow(clippy::unnecessary_cast)]
    fn dequeue(&mut self) -> io::Result<Option<Dequeued>> {
        let mut buf = capture_buffer(0);
        match self.ioctl(sys::VIDIOC_DQBUF, &mut buf) {
            Ok(()) => Ok(Some(Dequeued {
                index: buf.index,
                bytesused: buf.bytesused,
                flags: buf.flags,
                sequence: buf.sequence,
                sec: buf.timestamp.tv_sec as i64,
                usec: buf.timestamp.tv_usec as i64,
            })),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn requeue(&mut self, index: u32) -> io::Result<()> {
        self.ioctl(sys::VIDIOC_QBUF, &mut capture_buffer(index))
    }
}

/// One driver buffer mapped read-only; unmapped on drop.
struct Mapping {
    ptr: NonNull<u8>,
    len: usize,
}

// SAFETY: the mapping is exclusively owned by this value and has no thread
// affinity.
unsafe impl Send for Mapping {}

impl Mapping {
    fn new(dev: &Device, len: usize, offset: u32) -> io::Result<Self> {
        // SAFETY: a new shared mapping at a kernel-chosen address; the fd is
        // open and `offset`/`len` come from VIDIOC_QUERYBUF.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                dev.fd(),
                offset as libc::off_t,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let ptr = NonNull::new(ptr.cast()).ok_or_else(|| io::Error::other("mmap returned null"))?;
        Ok(Self { ptr, len })
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: `ptr`/`len` describe a mapping we created and nothing
        // borrows it any more, since borrows are tied to `&self`.
        unsafe { libc::munmap(self.ptr.as_ptr().cast(), self.len) };
    }
}

pub struct Camera {
    /// Empty while stopped. Declared before `dev` so it is unmapped first.
    buffers: Vec<Mapping>,
    dev: Device,
    name: String,
    width: u32,
    height: u32,
    stride: u32,
    format: PixelFormat,
    buffer_count: u32,
    /// The buffer lent out by the last `next_frame`.
    held: Option<u32>,
    /// Added to the driver's sequence, which restarts with every STREAMON.
    sequence_base: u64,
    next_sequence: u64,
    latency: LatencyStats,
}

impl Camera {
    pub fn open(config: &CameraConfig) -> Result<Self> {
        config.validate()?;
        let path = resolve_device(&config.device)?;
        let dev = Device::open(&path).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                Error::NotFound(path.clone())
            } else {
                Error::Io(e)
            }
        })?;

        let cap = dev.capability()?;
        let caps = node_caps(&cap);
        if caps & sys::CAP_VIDEO_CAPTURE == 0 || caps & sys::CAP_STREAMING == 0 {
            return Err(Error::Unsupported(format!(
                "{path} is not a streaming video capture device"
            )));
        }

        let (supported, mjpeg) = dev.pixel_formats();
        let Some(format) = choose_format(&supported, &config.format_preference) else {
            return Err(Error::Unsupported(if mjpeg {
                format!(
                    "{path} offers only MJPEG, which is not supported; GREY or YUYV is required"
                )
            } else {
                format!("{path} offers no GREY or YUYV format")
            }));
        };

        let requested = u32::from_le_bytes(pixel_to_fourcc(format));
        let mut fmt = sys::Format::zeroed();
        fmt.type_ = sys::BUF_TYPE_VIDEO_CAPTURE;
        fmt.fmt.pix = sys::PixFormat {
            width: config.width,
            height: config.height,
            pixelformat: requested,
            field: sys::FIELD_ANY,
            bytesperline: 0,
            sizeimage: 0,
            colorspace: 0,
            priv_: 0,
            flags: 0,
            ycbcr_enc: 0,
            quantization: 0,
            xfer_func: 0,
        };
        dev.ioctl(sys::VIDIOC_S_FMT, &mut fmt)?;
        // SAFETY: the driver fills `pix` for video capture, and every field of
        // it is a plain integer.
        let pix = unsafe { fmt.fmt.pix };
        if pix.pixelformat != requested {
            return Err(Error::Device(format!(
                "driver refused format {:?}, returned {:?}",
                String::from_utf8_lossy(&requested.to_le_bytes()),
                String::from_utf8_lossy(&pix.pixelformat.to_le_bytes())
            )));
        }
        if (pix.width, pix.height) != (config.width, config.height) {
            log::warn!(
                "{path}: requested {}x{}, driver chose {}x{}",
                config.width,
                config.height,
                pix.width,
                pix.height
            );
        }
        let stride = pix.bytesperline.max(pix.width * bytes_per_pixel(format));

        set_frame_rate(&dev, &path, config.fps);

        let cam = Self {
            buffers: Vec::new(),
            name: c_string(&cap.card),
            dev,
            width: pix.width,
            height: pix.height,
            stride,
            format,
            buffer_count: config.buffers.max(MIN_BUFFERS),
            held: None,
            sequence_base: 0,
            next_sequence: 0,
            latency: LatencyStats::default(),
        };
        let ranges = cam.dev.controls();
        controls::apply(config, &cam.name, &ranges, |id, v| {
            cam.dev.set_control(id, v)
        });
        Ok(cam)
    }

    pub fn set_control(&self, id: u32, value: i64) -> Result<()> {
        self.dev.set_control(id, value)
    }

    pub fn controls(&self) -> Vec<ControlInfo> {
        self.dev.controls()
    }

    pub fn latency_stats(&self) -> LatencyStats {
        self.latency
    }

    fn frame_len(&self) -> usize {
        self.stride as usize * self.height as usize
    }

    fn request_buffers(&self, count: u32) -> io::Result<u32> {
        let mut req = sys::RequestBuffers::zeroed();
        req.count = count;
        req.type_ = sys::BUF_TYPE_VIDEO_CAPTURE;
        req.memory = sys::MEMORY_MMAP;
        self.dev.ioctl(sys::VIDIOC_REQBUFS, &mut req)?;
        Ok(req.count)
    }

    fn start_streaming(&mut self) -> Result<()> {
        let count = self.request_buffers(self.buffer_count)?;
        if count < MIN_BUFFERS {
            return Err(Error::Device(format!(
                "driver granted only {count} buffers"
            )));
        }
        self.buffers.reserve(count as usize);
        for index in 0..count {
            let mut buf = capture_buffer(index);
            self.dev.ioctl(sys::VIDIOC_QUERYBUF, &mut buf)?;
            if (buf.length as usize) < self.frame_len() {
                return Err(Error::Device(format!(
                    "driver buffer of {} bytes cannot hold a frame",
                    buf.length
                )));
            }
            // SAFETY: for MMAP buffers the driver fills the `offset` member.
            let offset = unsafe { buf.m.offset };
            self.buffers
                .push(Mapping::new(&self.dev, buf.length as usize, offset)?);
            (&self.dev).requeue(index)?;
        }
        let mut kind = sys::BUF_TYPE_VIDEO_CAPTURE as i32;
        self.dev.ioctl(sys::VIDIOC_STREAMON, &mut kind)?;
        Ok(())
    }

    /// STREAMOFF, unmap and free the driver's buffers.
    fn release(&mut self) -> io::Result<()> {
        self.held = None;
        self.sequence_base = self.next_sequence;
        let mut kind = sys::BUF_TYPE_VIDEO_CAPTURE as i32;
        let off = self.dev.ioctl(sys::VIDIOC_STREAMOFF, &mut kind);
        self.buffers.clear();
        let freed = self.request_buffers(0);
        off.and(freed.map(drop))
    }

    /// Wait until a buffer may be ready. Returns the poll events, 0 on timeout.
    fn poll(&self, timeout: Duration) -> io::Result<i16> {
        let mut pfd = libc::pollfd {
            fd: self.dev.fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // Round up so a sub-millisecond remainder does not spin.
        let ms = timeout.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
        // SAFETY: `pfd` is a valid pollfd for the duration of the call.
        if unsafe { libc::poll(&mut pfd, 1, ms) } >= 0 {
            return Ok(pfd.revents);
        }
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::Interrupted {
            // The caller retries with the remaining time.
            Ok(0)
        } else {
            Err(e)
        }
    }

    fn wait_newest(&mut self, timeout: Duration) -> Result<Dequeued> {
        let deadline = Instant::now().checked_add(timeout);
        let expected = self.frame_len();
        let mut events = 0;
        loop {
            let limit = 2 * self.buffers.len() as u32;
            let (newest, stale) = drain_newest(&mut &self.dev, expected, limit)?;
            self.latency.stale += stale;
            if let Some(buf) = newest {
                return Ok(buf);
            }
            if events & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                return Err(Error::Device(format!("{}: stream failed", self.name)));
            }
            let left = deadline.map_or(Duration::MAX, |d| {
                d.saturating_duration_since(Instant::now())
            });
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            events = self.poll(left)?;
        }
    }
}

/// Ask for `fps`; drivers that cannot are only worth a warning.
fn set_frame_rate(dev: &Device, path: &str, fps: u32) {
    let mut parm = sys::StreamParm::zeroed();
    parm.type_ = sys::BUF_TYPE_VIDEO_CAPTURE;
    parm.capture.timeperframe = sys::Fract {
        numerator: 1,
        denominator: fps,
    };
    if let Err(e) = dev.ioctl(sys::VIDIOC_S_PARM, &mut parm) {
        log::warn!("{path}: could not set frame rate: {e}");
        return;
    }
    let got = parm.capture.timeperframe;
    if parm.capture.capability & sys::CAP_TIMEPERFRAME == 0
        || got.numerator == 0
        || u64::from(got.denominator) != u64::from(fps) * u64::from(got.numerator)
    {
        log::warn!(
            "{path}: requested {fps} fps, driver set interval {}/{}",
            got.numerator,
            got.denominator
        );
    }
}

impl FrameSource for Camera {
    fn name(&self) -> &str {
        &self.name
    }

    fn start(&mut self) -> Result<()> {
        if !self.buffers.is_empty() {
            return Ok(());
        }
        let started = self.start_streaming();
        if started.is_err() {
            if let Err(e) = self.release() {
                log::debug!("{}: cleanup after failed start: {e}", self.name);
            }
        }
        started
    }

    fn stop(&mut self) -> Result<()> {
        if self.buffers.is_empty() {
            return Ok(());
        }
        self.log_latency();
        Ok(self.release()?)
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Frame<'_>> {
        self.start()?;
        if let Some(index) = self.held.take() {
            (&self.dev).requeue(index)?;
        }
        let buf = self.wait_newest(timeout)?;
        let monotonic =
            buf.flags & sys::BUF_FLAG_TIMESTAMP_MASK == sys::BUF_FLAG_TIMESTAMP_MONOTONIC;
        let (timestamp, delay) = clock::kernel_timestamp(buf.sec, buf.usec, monotonic);
        if let Some(delay) = delay {
            self.latency.record(delay);
            if self.latency.frames % LOG_INTERVAL == 0 {
                self.log_latency();
            }
        }
        let sequence = self.sequence_base + u64::from(buf.sequence);
        self.next_sequence = sequence + 1;
        self.held = Some(buf.index);

        let len = self.frame_len();
        let map = self
            .buffers
            .get(buf.index as usize)
            .ok_or_else(|| Error::Device(format!("driver returned buffer {}", buf.index)))?;
        // SAFETY: the mapping holds at least `len` bytes (checked at start).
        // The buffer stays dequeued, so the driver does not write to it, until
        // the next `next_frame` or `stop`, both of which need `&mut self` and
        // therefore end this borrow first.
        let data = unsafe { std::slice::from_raw_parts(map.ptr.as_ptr(), len) };
        Ok(Frame {
            width: self.width,
            height: self.height,
            stride: self.stride,
            format: self.format,
            data,
            timestamp,
            sequence,
        })
    }
}

impl Camera {
    fn log_latency(&self) {
        let s = &self.latency;
        log::debug!(
            "{}: dequeue latency avg {:?}, max {:?} over {} frames, {} stale",
            self.name,
            s.avg(),
            s.max,
            s.frames,
            s.stale
        );
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            log::debug!("{}: stop on drop: {e}", self.name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct FakeQueue {
        ready: VecDeque<io::Result<Dequeued>>,
        requeued: Vec<u32>,
    }

    impl BufferQueue for FakeQueue {
        fn dequeue(&mut self) -> io::Result<Option<Dequeued>> {
            self.ready.pop_front().transpose()
        }

        fn requeue(&mut self, index: u32) -> io::Result<()> {
            self.requeued.push(index);
            Ok(())
        }
    }

    fn buf(index: u32, bytesused: u32, flags: u32) -> io::Result<Dequeued> {
        Ok(Dequeued {
            index,
            bytesused,
            flags,
            sequence: index,
            sec: 0,
            usec: 0,
        })
    }

    fn drain(ready: Vec<io::Result<Dequeued>>) -> (Option<u32>, u64, Vec<u32>) {
        let mut q = FakeQueue {
            ready: ready.into(),
            ..Default::default()
        };
        let (newest, stale) = drain_newest(&mut q, 100, 8).unwrap();
        (newest.map(|b| b.index), stale, q.requeued)
    }

    #[test]
    fn keeps_only_the_newest() {
        let r = drain(vec![buf(0, 100, 0), buf(1, 100, 0), buf(2, 100, 0)]);
        assert_eq!(r, (Some(2), 2, vec![0, 1]));
    }

    #[test]
    fn bad_buffers_never_replace_good_ones() {
        let r = drain(vec![
            buf(0, 100, 0),
            buf(1, 99, 0),
            buf(2, 100, sys::BUF_FLAG_ERROR),
        ]);
        assert_eq!(r, (Some(0), 0, vec![1, 2]));
    }

    #[test]
    fn empty_queue_yields_nothing() {
        assert_eq!(drain(vec![]), (None, 0, vec![]));
        assert_eq!(drain(vec![buf(1, 0, 0)]), (None, 0, vec![1]));
    }

    #[test]
    fn errors_surface_unless_a_frame_is_in_hand() {
        let err = || Err(io::Error::other("gone"));
        assert_eq!(drain(vec![buf(0, 100, 0), err()]).0, Some(0));
        let mut q = FakeQueue {
            ready: vec![err()].into(),
            ..Default::default()
        };
        assert!(drain_newest(&mut q, 100, 8).is_err());
    }

    #[test]
    fn work_is_bounded() {
        let r = drain((0..20).map(|i| buf(i, 100, 0)).collect());
        assert_eq!(r.0, Some(7));
    }
}

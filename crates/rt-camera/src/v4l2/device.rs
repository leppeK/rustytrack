//! Device handle, ioctls, enumeration and controls.

use super::sys::{self, Zeroable};
use crate::config::fourcc_to_pixel;
use crate::types::{ControlInfo, DeviceInfo, FormatInfo, FrameInterval, SizeInfo};
use rt_core::{Error, PixelFormat, Result};
use std::ffi::{CString, c_ulong};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// Upper bound for enumeration loops, against misbehaving drivers.
const MAX_ENTRIES: u32 = 256;
const COMMON_SIZES: [(u32, u32); 6] = [
    (160, 120),
    (320, 240),
    (640, 480),
    (800, 600),
    (1280, 720),
    (1920, 1080),
];
const COMMON_FPS: [u32; 6] = [120, 90, 60, 30, 15, 10];

pub struct Device {
    fd: OwnedFd,
}

impl Device {
    pub fn open(path: &str) -> io::Result<Self> {
        let c_path = CString::new(path).map_err(|_| io::ErrorKind::InvalidInput)?;
        let flags = libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC;
        loop {
            // SAFETY: `c_path` is a NUL-terminated string that outlives the call.
            let fd = unsafe { libc::open(c_path.as_ptr(), flags) };
            if fd >= 0 {
                // SAFETY: `fd` was just opened and nothing else owns it.
                let fd = unsafe { OwnedFd::from_raw_fd(fd) };
                return Ok(Self { fd });
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }

    pub fn fd(&self) -> i32 {
        self.fd.as_raw_fd()
    }

    /// `request` must be the ioctl number built from `T`.
    pub(super) fn ioctl<T>(&self, request: c_ulong, arg: &mut T) -> io::Result<()> {
        loop {
            // SAFETY: `arg` is a live, exclusively borrowed `T`, and every
            // request constant encodes the size of the type it is used with.
            let r = unsafe { libc::ioctl(self.fd(), request as _, std::ptr::from_mut(arg)) };
            if r >= 0 {
                return Ok(());
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }

    pub fn capability(&self) -> io::Result<sys::Capability> {
        let mut cap = sys::Capability::zeroed();
        self.ioctl(sys::VIDIOC_QUERYCAP, &mut cap)?;
        Ok(cap)
    }

    /// Call an enumeration ioctl with increasing indices until it fails.
    fn enumerate<T: Zeroable>(
        &self,
        request: c_ulong,
        prepare: impl Fn(&mut T, u32),
    ) -> impl Iterator<Item = T> {
        (0..MAX_ENTRIES).map_while(move |index| {
            let mut arg = T::zeroed();
            prepare(&mut arg, index);
            self.ioctl(request, &mut arg).ok().map(|()| arg)
        })
    }

    fn descriptions(&self) -> impl Iterator<Item = sys::FmtDesc> {
        self.enumerate(sys::VIDIOC_ENUM_FMT, |d: &mut sys::FmtDesc, i| {
            d.index = i;
            d.type_ = sys::BUF_TYPE_VIDEO_CAPTURE;
        })
    }

    /// The deliverable formats, and whether MJPEG is offered.
    pub fn pixel_formats(&self) -> (Vec<PixelFormat>, bool) {
        let mut mjpeg = false;
        let formats = self
            .descriptions()
            .filter_map(|d| {
                let fourcc = d.pixelformat.to_le_bytes();
                mjpeg |= &fourcc == b"MJPG";
                fourcc_to_pixel(&fourcc)
            })
            .collect();
        (formats, mjpeg)
    }

    fn formats(&self) -> Vec<FormatInfo> {
        self.descriptions()
            .map(|d| FormatInfo {
                fourcc: d.pixelformat.to_le_bytes(),
                description: c_string(&d.description),
                sizes: self.sizes(d.pixelformat),
            })
            .collect()
    }

    fn sizes(&self, fourcc: u32) -> Vec<SizeInfo> {
        let entries = self.enumerate(
            sys::VIDIOC_ENUM_FRAMESIZES,
            |s: &mut sys::FrmSizeEnum, i| {
                s.index = i;
                s.pixel_format = fourcc;
            },
        );
        let mut sizes = Vec::new();
        for e in entries {
            if e.type_ == sys::FRMSIZE_DISCRETE {
                // `discrete { width, height }` overlays the first two fields.
                sizes.push((e.size.min_width, e.size.max_width));
            } else {
                sizes.extend(stepwise_sizes(&e.size));
                break;
            }
        }
        sizes
            .into_iter()
            .map(|(width, height)| SizeInfo {
                width,
                height,
                intervals: self.intervals(fourcc, width, height),
            })
            .collect()
    }

    fn intervals(&self, fourcc: u32, width: u32, height: u32) -> Vec<FrameInterval> {
        let entries = self.enumerate(
            sys::VIDIOC_ENUM_FRAMEINTERVALS,
            |f: &mut sys::FrmIvalEnum, i| {
                f.index = i;
                f.pixel_format = fourcc;
                f.width = width;
                f.height = height;
            },
        );
        let mut out = Vec::new();
        for e in entries {
            if e.type_ == sys::FRMIVAL_DISCRETE {
                out.push(interval(e.interval.min));
            } else {
                out.extend(stepwise_intervals(
                    interval(e.interval.min),
                    interval(e.interval.max),
                ));
                break;
            }
        }
        out
    }

    pub fn controls(&self) -> Vec<ControlInfo> {
        let mut out = Vec::new();
        let mut id = 0;
        for _ in 0..MAX_ENTRIES {
            let mut q = sys::QueryExtCtrl::zeroed();
            q.id = id | sys::CTRL_FLAG_NEXT_CTRL;
            if let Err(e) = self.ioctl(sys::VIDIOC_QUERY_EXT_CTRL, &mut q) {
                if e.raw_os_error() != Some(libc::EINVAL) {
                    log::warn!("cannot query controls: {e}");
                }
                break;
            }
            id = q.id;
            let value = match q.type_ {
                _ if q.flags & sys::CTRL_FLAG_DISABLED != 0 => continue,
                sys::CTRL_TYPE_INTEGER
                | sys::CTRL_TYPE_BOOLEAN
                | sys::CTRL_TYPE_MENU
                | sys::CTRL_TYPE_INTEGER_MENU => {
                    self.control(q.id).map_or(q.default_value, i64::from)
                }
                // Reading these needs VIDIOC_G_EXT_CTRLS; no camera control we
                // care about is 64-bit.
                sys::CTRL_TYPE_INTEGER64 => q.default_value,
                _ => continue,
            };
            out.push(ControlInfo {
                id: q.id,
                name: c_string(&q.name),
                min: q.minimum,
                max: q.maximum,
                step: q.step,
                default: q.default_value,
                value,
            });
        }
        out
    }

    pub fn control(&self, id: u32) -> io::Result<i32> {
        let mut c = sys::Control { id, value: 0 };
        self.ioctl(sys::VIDIOC_G_CTRL, &mut c)?;
        Ok(c.value)
    }

    pub fn set_control(&self, id: u32, value: i64) -> Result<()> {
        let value = i32::try_from(value)
            .map_err(|_| Error::Config(format!("control {id:#x}: {value} out of range")))?;
        self.ioctl(sys::VIDIOC_S_CTRL, &mut sys::Control { id, value })
            .map_err(|e| Error::Device(format!("control {id:#x} = {value}: {e}")))
    }
}

/// The capabilities of this node (not of the whole physical device, which
/// would make metadata nodes look like capture nodes).
pub fn node_caps(cap: &sys::Capability) -> u32 {
    if cap.capabilities & sys::CAP_DEVICE_CAPS != 0 {
        cap.device_caps
    } else {
        cap.capabilities
    }
}

pub fn c_string(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn interval(f: sys::Fract) -> FrameInterval {
    FrameInterval {
        numerator: f.numerator,
        denominator: f.denominator,
    }
}

fn stepwise_sizes(r: &sys::FrmSizeStepwise) -> Vec<(u32, u32)> {
    let fits = |v: u32, min: u32, max: u32, step: u32| {
        (min..=max).contains(&v) && (v - min) % step.max(1) == 0
    };
    let mut out = vec![(r.min_width, r.min_height)];
    out.extend(COMMON_SIZES.into_iter().filter(|&(w, h)| {
        fits(w, r.min_width, r.max_width, r.step_width)
            && fits(h, r.min_height, r.max_height, r.step_height)
    }));
    out.push((r.max_width, r.max_height));
    out.sort_unstable();
    out.dedup();
    out
}

/// The shortest and longest interval plus the common rates in between.
fn stepwise_intervals(min: FrameInterval, max: FrameInterval) -> Vec<FrameInterval> {
    let (fastest, slowest) = (min.fps(), max.fps());
    let mut out = vec![min];
    out.extend(
        COMMON_FPS
            .into_iter()
            .filter(|&f| f64::from(f) < fastest && f64::from(f) > slowest)
            .map(|denominator| FrameInterval {
                numerator: 1,
                denominator,
            }),
    );
    if max != min {
        out.push(max);
    }
    out
}

/// Enumerate V4L2 capture devices with their formats, sizes and intervals.
/// Nodes that cannot be opened or are not capture devices are skipped.
pub fn list_devices() -> Result<Vec<DeviceInfo>> {
    let mut nodes: Vec<u32> = std::fs::read_dir("/dev")?
        .filter_map(|e| {
            let name = e.ok()?.file_name();
            name.to_str()?.strip_prefix("video")?.parse().ok()
        })
        .collect();
    nodes.sort_unstable();
    Ok(nodes
        .into_iter()
        .filter_map(|n| {
            let path = format!("/dev/video{n}");
            let dev = Device::open(&path).ok()?;
            let cap = dev.capability().ok()?;
            (node_caps(&cap) & sys::CAP_VIDEO_CAPTURE != 0).then(|| DeviceInfo {
                path,
                name: c_string(&cap.card),
                driver: c_string(&cap.driver),
                bus: c_string(&cap.bus_info),
                formats: dev.formats(),
                controls: dev.controls(),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iv(numerator: u32, denominator: u32) -> FrameInterval {
        FrameInterval {
            numerator,
            denominator,
        }
    }

    #[test]
    fn stepwise_sizes_respect_range_and_step() {
        let r = sys::FrmSizeStepwise {
            min_width: 32,
            max_width: 1000,
            step_width: 32,
            min_height: 32,
            max_height: 800,
            step_height: 8,
        };
        assert_eq!(
            stepwise_sizes(&r),
            [
                (32, 32),
                (160, 120),
                (320, 240),
                (640, 480),
                (800, 600),
                (1000, 800)
            ]
        );
    }

    #[test]
    fn stepwise_intervals_include_the_ends() {
        assert_eq!(
            stepwise_intervals(iv(1, 100), iv(1, 20)),
            [iv(1, 100), iv(1, 90), iv(1, 60), iv(1, 30), iv(1, 20)]
        );
    }

    #[test]
    fn metadata_nodes_are_not_capture_nodes() {
        let mut cap = sys::Capability::zeroed();
        cap.capabilities = sys::CAP_DEVICE_CAPS | sys::CAP_VIDEO_CAPTURE;
        cap.device_caps = 0x0080_0000;
        assert_eq!(node_caps(&cap) & sys::CAP_VIDEO_CAPTURE, 0);
    }
}

//! Hand-written mirrors of the parts of `linux/videodev2.h` we use.
//! Unused (reserved) fields exist only to keep the layout right.

#![allow(dead_code)]

use std::ffi::{c_ulong, c_void};
use std::mem::size_of;

// ioctl request encoding, `asm-generic/ioctl.h` (MIPS, PowerPC and SPARC use
// their own direction bits).
#[cfg(not(any(
    target_arch = "mips",
    target_arch = "mips64",
    target_arch = "powerpc",
    target_arch = "powerpc64",
    target_arch = "sparc64"
)))]
mod dir {
    pub const WRITE: u64 = 1;
    pub const READ: u64 = 2;
    pub const SHIFT: u32 = 30;
}
#[cfg(any(
    target_arch = "mips",
    target_arch = "mips64",
    target_arch = "powerpc",
    target_arch = "powerpc64",
    target_arch = "sparc64"
))]
mod dir {
    pub const READ: u64 = 2;
    pub const WRITE: u64 = 4;
    pub const SHIFT: u32 = 29;
}

const fn ioc(direction: u64, nr: u8, size: usize) -> c_ulong {
    ((direction << dir::SHIFT) | ((size as u64) << 16) | ((b'V' as u64) << 8) | nr as u64)
        as c_ulong
}
const fn ior<T>(nr: u8) -> c_ulong {
    ioc(dir::READ, nr, size_of::<T>())
}
const fn iow<T>(nr: u8) -> c_ulong {
    ioc(dir::WRITE, nr, size_of::<T>())
}
const fn iowr<T>(nr: u8) -> c_ulong {
    ioc(dir::READ | dir::WRITE, nr, size_of::<T>())
}

pub const VIDIOC_QUERYCAP: c_ulong = ior::<Capability>(0);
pub const VIDIOC_ENUM_FMT: c_ulong = iowr::<FmtDesc>(2);
pub const VIDIOC_S_FMT: c_ulong = iowr::<Format>(5);
pub const VIDIOC_REQBUFS: c_ulong = iowr::<RequestBuffers>(8);
pub const VIDIOC_QUERYBUF: c_ulong = iowr::<Buffer>(9);
pub const VIDIOC_QBUF: c_ulong = iowr::<Buffer>(15);
pub const VIDIOC_DQBUF: c_ulong = iowr::<Buffer>(17);
pub const VIDIOC_STREAMON: c_ulong = iow::<i32>(18);
pub const VIDIOC_STREAMOFF: c_ulong = iow::<i32>(19);
pub const VIDIOC_S_PARM: c_ulong = iowr::<StreamParm>(22);
pub const VIDIOC_G_CTRL: c_ulong = iowr::<Control>(27);
pub const VIDIOC_S_CTRL: c_ulong = iowr::<Control>(28);
pub const VIDIOC_ENUM_FRAMESIZES: c_ulong = iowr::<FrmSizeEnum>(74);
pub const VIDIOC_ENUM_FRAMEINTERVALS: c_ulong = iowr::<FrmIvalEnum>(75);
pub const VIDIOC_QUERY_EXT_CTRL: c_ulong = iowr::<QueryExtCtrl>(103);

pub const BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
pub const MEMORY_MMAP: u32 = 1;
pub const FIELD_ANY: u32 = 0;

pub const CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
pub const CAP_STREAMING: u32 = 0x0400_0000;
pub const CAP_DEVICE_CAPS: u32 = 0x8000_0000;
/// `V4L2_CAP_TIMEPERFRAME` in `v4l2_captureparm.capability`.
pub const CAP_TIMEPERFRAME: u32 = 0x1000;

pub const BUF_FLAG_ERROR: u32 = 0x0000_0040;
pub const BUF_FLAG_TIMESTAMP_MASK: u32 = 0x0000_e000;
pub const BUF_FLAG_TIMESTAMP_MONOTONIC: u32 = 0x0000_2000;

pub const FRMSIZE_DISCRETE: u32 = 1;
pub const FRMIVAL_DISCRETE: u32 = 1;

pub const CTRL_TYPE_INTEGER: u32 = 1;
pub const CTRL_TYPE_BOOLEAN: u32 = 2;
pub const CTRL_TYPE_MENU: u32 = 3;
pub const CTRL_TYPE_INTEGER64: u32 = 5;
pub const CTRL_TYPE_INTEGER_MENU: u32 = 9;
pub const CTRL_FLAG_DISABLED: u32 = 0x0001;
pub const CTRL_FLAG_NEXT_CTRL: u32 = 0x8000_0000;

/// `struct v4l2_capability` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Capability {
    pub driver: [u8; 16],
    pub card: [u8; 32],
    pub bus_info: [u8; 32],
    pub version: u32,
    pub capabilities: u32,
    pub device_caps: u32,
    pub reserved: [u32; 3],
}

/// `struct v4l2_fmtdesc` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FmtDesc {
    pub index: u32,
    pub type_: u32,
    pub flags: u32,
    pub description: [u8; 32],
    pub pixelformat: u32,
    pub mbus_code: u32,
    pub reserved: [u32; 3],
}

/// `struct v4l2_pix_format` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PixFormat {
    pub width: u32,
    pub height: u32,
    pub pixelformat: u32,
    pub field: u32,
    pub bytesperline: u32,
    pub sizeimage: u32,
    pub colorspace: u32,
    pub priv_: u32,
    pub flags: u32,
    pub ycbcr_enc: u32,
    pub quantization: u32,
    pub xfer_func: u32,
}

/// The `fmt` union of `struct v4l2_format` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub union FormatUnion {
    pub pix: PixFormat,
    pub raw_data: [u8; 200],
    /// `struct v4l2_window` holds pointers, which aligns the union.
    align: *mut c_void,
}

/// `struct v4l2_format` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Format {
    pub type_: u32,
    pub fmt: FormatUnion,
}

/// `struct v4l2_fract` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Fract {
    pub numerator: u32,
    pub denominator: u32,
}

/// `struct v4l2_frmsize_stepwise` (linux/videodev2.h); a discrete size
/// (`v4l2_frmsize_discrete`) overlays the first two fields.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FrmSizeStepwise {
    pub min_width: u32,
    pub max_width: u32,
    pub step_width: u32,
    pub min_height: u32,
    pub max_height: u32,
    pub step_height: u32,
}

/// `struct v4l2_frmsizeenum` (linux/videodev2.h). The union is represented by
/// its largest member.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FrmSizeEnum {
    pub index: u32,
    pub pixel_format: u32,
    pub type_: u32,
    pub size: FrmSizeStepwise,
    pub reserved: [u32; 2],
}

/// `struct v4l2_frmival_stepwise` (linux/videodev2.h); a discrete interval
/// overlays `min`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FrmIvalStepwise {
    pub min: Fract,
    pub max: Fract,
    pub step: Fract,
}

/// `struct v4l2_frmivalenum` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FrmIvalEnum {
    pub index: u32,
    pub pixel_format: u32,
    pub width: u32,
    pub height: u32,
    pub type_: u32,
    pub interval: FrmIvalStepwise,
    pub reserved: [u32; 2],
}

/// `struct v4l2_captureparm` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CaptureParm {
    pub capability: u32,
    pub capturemode: u32,
    pub timeperframe: Fract,
    pub extendedmode: u32,
    pub readbuffers: u32,
    pub reserved: [u32; 4],
}

/// `struct v4l2_streamparm` (linux/videodev2.h), capture variant of the
/// 200-byte union.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct StreamParm {
    pub type_: u32,
    pub capture: CaptureParm,
    pub padding: [u8; 200 - size_of::<CaptureParm>()],
}

/// `struct v4l2_requestbuffers` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RequestBuffers {
    pub count: u32,
    pub type_: u32,
    pub memory: u32,
    pub capabilities: u32,
    pub flags: u8,
    pub reserved: [u8; 3],
}

/// `struct v4l2_timecode` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Timecode {
    pub type_: u32,
    pub flags: u32,
    pub frames: u8,
    pub seconds: u8,
    pub minutes: u8,
    pub hours: u8,
    pub userbits: [u8; 4],
}

/// The `m` union of `struct v4l2_buffer` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub union BufferM {
    pub offset: u32,
    pub userptr: c_ulong,
    pub planes: *mut c_void,
    pub fd: i32,
}

/// `struct v4l2_buffer` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Buffer {
    pub index: u32,
    pub type_: u32,
    pub bytesused: u32,
    pub flags: u32,
    pub field: u32,
    pub timestamp: libc::timeval,
    pub timecode: Timecode,
    pub sequence: u32,
    pub memory: u32,
    pub m: BufferM,
    pub length: u32,
    pub reserved2: u32,
    pub request_fd: i32,
}

/// `struct v4l2_control` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Control {
    pub id: u32,
    pub value: i32,
}

/// `struct v4l2_query_ext_ctrl` (linux/videodev2.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct QueryExtCtrl {
    pub id: u32,
    pub type_: u32,
    pub name: [u8; 32],
    pub minimum: i64,
    pub maximum: i64,
    pub step: u64,
    pub default_value: i64,
    pub flags: u32,
    pub elem_size: u32,
    pub elems: u32,
    pub nr_of_dims: u32,
    pub dims: [u32; 4],
    pub reserved: [u32; 32],
}

/// Types for which all-zero bytes are a valid value.
///
/// # Safety
/// Implementors must be plain C structs of integers, raw pointers and arrays
/// or unions thereof.
pub unsafe trait Zeroable: Copy {
    fn zeroed() -> Self {
        // SAFETY: the trait's contract makes all-zero a valid value.
        unsafe { std::mem::zeroed() }
    }
}

macro_rules! zeroable {
    ($($t:ty),*) => {
        // SAFETY: each listed type is a plain C struct as required.
        $(unsafe impl Zeroable for $t {})*
    };
}
zeroable!(
    Capability,
    FmtDesc,
    Format,
    FrmSizeEnum,
    FrmIvalEnum,
    StreamParm,
    RequestBuffers,
    Buffer,
    Control,
    QueryExtCtrl
);

// Sizes on 64-bit targets (x86_64, aarch64).
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<Capability>() == 104);
    assert!(size_of::<FmtDesc>() == 64);
    assert!(size_of::<PixFormat>() == 48);
    assert!(size_of::<FormatUnion>() == 200);
    assert!(size_of::<Format>() == 208);
    assert!(size_of::<FrmSizeEnum>() == 44);
    assert!(size_of::<FrmIvalEnum>() == 52);
    assert!(size_of::<CaptureParm>() == 40);
    assert!(size_of::<StreamParm>() == 204);
    assert!(size_of::<RequestBuffers>() == 20);
    assert!(size_of::<Timecode>() == 16);
    assert!(size_of::<Buffer>() == 88);
    assert!(size_of::<Control>() == 8);
    assert!(size_of::<QueryExtCtrl>() == 232);
};

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::offset_of;

    #[test]
    fn field_offsets() {
        assert_eq!(offset_of!(Capability, card), 16);
        assert_eq!(offset_of!(Capability, device_caps), 88);
        assert_eq!(offset_of!(FmtDesc, description), 12);
        assert_eq!(offset_of!(FmtDesc, pixelformat), 44);
        assert_eq!(offset_of!(Format, fmt), 8);
        assert_eq!(offset_of!(PixFormat, bytesperline), 16);
        assert_eq!(offset_of!(FrmSizeEnum, size), 12);
        assert_eq!(offset_of!(FrmIvalEnum, interval), 20);
        assert_eq!(offset_of!(StreamParm, capture), 4);
        assert_eq!(offset_of!(Buffer, timestamp), 24);
        assert_eq!(offset_of!(Buffer, timecode), 40);
        assert_eq!(offset_of!(Buffer, sequence), 56);
        assert_eq!(offset_of!(Buffer, m), 64);
        assert_eq!(offset_of!(Buffer, length), 72);
        assert_eq!(offset_of!(QueryExtCtrl, minimum), 40);
        assert_eq!(offset_of!(QueryExtCtrl, flags), 72);
    }

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn ioctl_numbers_match_the_kernel() {
        for (ours, kernel) in [
            (VIDIOC_QUERYCAP, 0x8068_5600 as c_ulong),
            (VIDIOC_ENUM_FMT, 0xc040_5602),
            (VIDIOC_S_FMT, 0xc0d0_5605),
            (VIDIOC_REQBUFS, 0xc014_5608),
            (VIDIOC_QUERYBUF, 0xc058_5609),
            (VIDIOC_QBUF, 0xc058_560f),
            (VIDIOC_DQBUF, 0xc058_5611),
            (VIDIOC_STREAMON, 0x4004_5612),
            (VIDIOC_STREAMOFF, 0x4004_5613),
            (VIDIOC_S_PARM, 0xc0cc_5616),
            (VIDIOC_G_CTRL, 0xc008_561b),
            (VIDIOC_S_CTRL, 0xc008_561c),
            (VIDIOC_ENUM_FRAMESIZES, 0xc02c_564a),
            (VIDIOC_ENUM_FRAMEINTERVALS, 0xc034_564b),
            (VIDIOC_QUERY_EXT_CTRL, 0xc0e8_5667),
        ] {
            assert_eq!(ours, kernel);
        }
    }
}

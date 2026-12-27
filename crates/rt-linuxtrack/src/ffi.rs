//! Exported C ABI. Signatures mirror upstream `linuxtrack.h` / `ltlib.c`.
//!
//! # Safety
//! Every pointer argument may be null; non-null pointers must be valid and
//! aligned for the C type in `linuxtrack.h`.
//!
//! The `linuxtrack_*` functions call the Rust implementations directly rather
//! than the exported `ltr_*` symbols, so a host that defines its own `ltr_*`
//! cannot interpose them.

#![allow(clippy::missing_safety_doc)]

use std::ffi::{CStr, c_char, c_int};
use std::thread;
use std::time::{Duration, Instant};

use crate::session::{self, lock, state};

/// `linuxtrack_pose_t`.
#[repr(C)]
pub struct PoseT {
    pitch: f32,
    yaw: f32,
    roll: f32,
    tx: f32,
    ty: f32,
    tz: f32,
    counter: u32,
    resolution_x: u32,
    resolution_y: u32,
    raw_pitch: f32,
    raw_yaw: f32,
    raw_roll: f32,
    raw_tx: f32,
    raw_ty: f32,
    raw_tz: f32,
    status: u8,
}

const _: () = assert!(std::mem::size_of::<PoseT>() == 64);

/// # Safety
/// `p` is null or valid for writes.
unsafe fn put<T>(p: *mut T, v: T) {
    if !p.is_null() {
        // SAFETY: non-null, validity guaranteed by the caller.
        unsafe { p.write(v) }
    }
}

fn init() -> c_int {
    // The config section name is ignored: rustytrack applies profiles itself.
    lock().init()
}

fn shutdown() -> c_int {
    lock().shutdown()
}

fn suspend() -> c_int {
    lock().set_suspended(true)
}

fn wakeup() -> c_int {
    lock().set_suspended(false)
}

fn recenter() -> c_int {
    // TODO: rt-shm has no request channel to the daemon; until it does,
    // recentre with the rustytrack hotkey.
    if lock().initialized() {
        state::OK
    } else {
        state::ERR_NOT_INITIALIZED
    }
}

fn tracking_state() -> c_int {
    lock().poll()
}

unsafe fn get_pose(out: [*mut f32; 6], counter: *mut u32) -> c_int {
    let (values, new_counter) = {
        let mut s = lock();
        if s.initialized() {
            s.poll();
            (s.values, s.counter)
        } else {
            (Default::default(), 0)
        }
    };
    let v = [
        values.heading,
        values.pitch,
        values.roll,
        values.tx,
        values.ty,
        values.tz,
    ];
    // SAFETY: pointers are null or valid per the module contract.
    unsafe {
        for (p, v) in out.into_iter().zip(v) {
            put(p, v);
        }
        let old = if counter.is_null() { 0 } else { counter.read() };
        put(counter, new_counter);
        c_int::from(new_counter != 0 && old != new_counter)
    }
}

unsafe fn get_pose_full(pose: *mut PoseT, blobs_read: *mut c_int) -> c_int {
    // SAFETY: pointers are null or valid per the module contract.
    unsafe {
        put(blobs_read, 0);
        if pose.is_null() {
            return 0;
        }
        let old = (&raw const (*pose).counter).read();
        let (v, counter) = {
            let mut s = lock();
            if s.initialized() {
                s.poll();
                (s.values, s.counter)
            } else {
                (Default::default(), 0)
            }
        };
        // Zero first so padding is defined too.
        pose.write_bytes(0, 1);
        pose.write(PoseT {
            pitch: v.pitch,
            yaw: v.heading,
            roll: v.roll,
            tx: v.tx,
            ty: v.ty,
            tz: v.tz,
            counter,
            resolution_x: 0,
            resolution_y: 0,
            raw_pitch: v.pitch,
            raw_yaw: v.heading,
            raw_roll: v.roll,
            raw_tx: v.tx,
            raw_ty: v.ty,
            raw_tz: v.tz,
            status: 0,
        });
        c_int::from(counter != 0 && old != counter)
    }
}

fn explain(status: c_int) -> *const c_char {
    let s: &CStr = match status {
        state::OK => c"Linuxtrack is OK.",
        state::INITIALIZING => c"Linuxtrack is initializing.",
        state::RUNNING => c"Linuxtrack is running.",
        state::PAUSED => c"Linuxtrack is paused.",
        state::STOPPED => c"Linuxtrack is stopped.",
        state::ERR_NOT_INITIALIZED => {
            c"Linuxtrack function was called without proper initialization."
        }
        state::ERR_SYMBOL_LOOKUP => c"Internal error (symbol lookup).",
        state::ERR_NO_CONFIG => c"Linuxtrack config not found.",
        state::ERR_NOT_FOUND => c"Linuxtrack was removed or relocated.",
        state::ERR_PROCESSING_FRAME => c"Internal error (frame processing).",
        _ => c"Unknown status code.",
    };
    s.as_ptr()
}

fn command() -> c_int {
    if lock().initialized() {
        state::OK
    } else {
        state::ERR_NOT_INITIALIZED
    }
}

/// Same results as `poll(2)` on upstream's notify pipe: 1 new data, 0 timeout,
/// -1 error. A negative timeout waits indefinitely.
fn wait(timeout_ms: c_int) -> c_int {
    let limit = u64::try_from(timeout_ms).ok().map(Duration::from_millis);
    let start = Instant::now();
    loop {
        {
            let mut s = session::lock();
            if !s.initialized() {
                return -1;
            }
            s.poll();
            if s.counter != s.notified {
                s.notified = s.counter;
                return 1;
            }
        }
        if limit.is_some_and(|l| start.elapsed() >= l) {
            return 0;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// Exports the functions whose signatures do not involve pointers we write to,
/// once under each prefix.
macro_rules! simple {
    ($($ltr:ident $lt:ident ($($a:ident: $t:ty),*) -> $r:ty = $imp:ident;)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $ltr($($a: $t),*) -> $r {
            $imp($($a),*)
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn $lt($($a: $t),*) -> $r {
            $imp($($a),*)
        }
    )*};
}

simple! {
    ltr_shutdown linuxtrack_shutdown() -> c_int = shutdown;
    ltr_suspend linuxtrack_suspend() -> c_int = suspend;
    ltr_wakeup linuxtrack_wakeup() -> c_int = wakeup;
    ltr_recenter linuxtrack_recenter() -> c_int = recenter;
    ltr_get_tracking_state linuxtrack_get_tracking_state() -> c_int = tracking_state;
    ltr_explain linuxtrack_explain(status: c_int) -> *const c_char = explain;
    // No camera frames are available; requests are accepted and never filled.
    ltr_request_frames linuxtrack_request_frames() -> c_int = command;
    ltr_notification_on linuxtrack_notification_on() -> c_int = command;
    ltr_wait linuxtrack_wait(timeout: c_int) -> c_int = wait;
}

/// Returns the tracking state; `INITIALIZING` until the daemon shows up.
#[unsafe(no_mangle)]
pub extern "C" fn ltr_init(_cust_section: *const c_char) -> c_int {
    init()
}

#[unsafe(no_mangle)]
pub extern "C" fn linuxtrack_init(_cust_section: *const c_char) -> c_int {
    init()
}

/// There is no notification pipe; use `ltr_wait`.
#[unsafe(no_mangle)]
pub extern "C" fn ltr_get_notify_pipe() -> c_int {
    -1
}

#[unsafe(no_mangle)]
pub extern "C" fn linuxtrack_get_notify_pipe() -> c_int {
    -1
}

/// Upstream is variadic. Only the format is declared and nothing is logged,
/// which is sound for callers in the C ABI (they clean up the extra arguments).
#[unsafe(no_mangle)]
pub extern "C" fn ltr_log_message(_format: *const c_char) {}

macro_rules! poses {
    ($($name:ident),*) => {$(
        /// rustytrack has no separate absolute pose, so `abs` returns the
        /// same values as the relative one.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(
            heading: *mut f32,
            pitch: *mut f32,
            roll: *mut f32,
            tx: *mut f32,
            ty: *mut f32,
            tz: *mut f32,
            counter: *mut u32,
        ) -> c_int {
            // SAFETY: forwarded under the module contract.
            unsafe { get_pose([heading, pitch, roll, tx, ty, tz], counter) }
        }
    )*};
}

poses!(
    ltr_get_pose,
    linuxtrack_get_pose,
    ltr_get_abs_pose,
    linuxtrack_get_abs_pose
);

macro_rules! full_and_frame {
    ($full:ident, $frame:ident) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $full(
            pose: *mut PoseT,
            _blobs: *mut f32,
            _num_blobs: c_int,
            blobs_read: *mut c_int,
        ) -> c_int {
            // SAFETY: forwarded under the module contract.
            unsafe { get_pose_full(pose, blobs_read) }
        }

        /// Always 0: there are no frames.
        #[unsafe(no_mangle)]
        pub extern "C" fn $frame(
            _req_width: *mut c_int,
            _req_height: *mut c_int,
            _buf_size: usize,
            _buffer: *mut u8,
        ) -> c_int {
            0
        }
    };
}

full_and_frame!(ltr_get_pose_full, ltr_get_frame);
full_and_frame!(linuxtrack_get_pose_full, linuxtrack_get_frame);

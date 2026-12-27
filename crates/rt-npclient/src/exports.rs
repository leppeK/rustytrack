//! The `NPClient` and `FreeTrackClient` APIs. One DLL exports both and is
//! installed under each of the expected file names.
//!
//! `extern "system"` is stdcall on 32-bit and the C ABI on 64-bit Windows.

use std::ffi::{c_char, c_void};
use std::sync::{Mutex, PoisonError};

use crate::abi::{FtData, TirData, TirSignature};
use crate::convert;
use crate::source::{Source, State};
use crate::win;

static SOURCE: Mutex<Source> = Mutex::new(Source::new(win::pose_path));

fn poll() -> (State, bool) {
    let mut source = SOURCE.lock().unwrap_or_else(PoisonError::into_inner);
    let state = source.poll();
    (state, source.is_open())
}

/// # Safety
/// `data` must be null or point to a writable `tir_data_t`.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NP_GetData(data: *mut TirData) -> i32 {
    let (state, _) = poll();
    // TODO: per-game encryption. Some titles expect the packet XORed with an
    // 8-byte key chosen by their profile ID. The key table is NaturalPoint's
    // and is not shipped, so the packet is always sent unencrypted.
    let out = convert::tir_data(&state.pose, state.frame as u16, state.tracking);
    let status = i32::from(out.status);
    if !data.is_null() {
        // SAFETY: non-null and writable per the caller contract.
        unsafe { data.write_unaligned(out) };
    }
    status
}

/// Returns empty strings: the genuine signatures are NaturalPoint's and are
/// not reproduced. Games that verify them will reject this DLL.
///
/// # Safety
/// `signature` must be null or point to a writable `tir_signature_t`.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NP_GetSignature(signature: *mut TirSignature) -> i32 {
    if !signature.is_null() {
        // SAFETY: non-null and writable per the caller contract.
        unsafe { signature.write_bytes(0, 1) };
    }
    0
}

/// # Safety
/// `version` must be null or point to a writable `unsigned short`.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NP_QueryVersion(version: *mut u16) -> i32 {
    if !version.is_null() {
        // SAFETY: non-null and writable per the caller contract.
        unsafe { version.write_unaligned(0x0500) };
    }
    0
}

macro_rules! no_ops {
    ($($name:ident($($arg:ty),*);)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "system" fn $name($(_: $arg),*) -> i32 {
            0
        }
    )*};
}

// Centring is done by the rustytrack daemon, so NP_ReCenter does nothing.
no_ops! {
    NP_ReCenter();
    NP_RegisterWindowHandle(*mut c_void);
    NP_UnregisterWindowHandle();
    NP_RegisterProgramProfileID(u16);
    NP_RequestData(u16);
    NP_StartCursor();
    NP_StopCursor();
    NP_StartDataTransmission();
    NP_StopDataTransmission();
    NP_GetParameter(i32, i32);
    NP_SetParameter(i32, i32);
    NPPriv_ClientNotify();
    NPPriv_GetLastError();
    NPPriv_SetData();
    NPPriv_SetLastError();
    NPPriv_SetParameter();
    NPPriv_SetSignature();
    NPPriv_SetVersion();
}

/// # Safety
/// `data` must be null or point to a writable `FTData`.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn FTGetData(data: *mut FtData) -> i32 {
    let (state, open) = poll();
    if data.is_null() || !open {
        return 0;
    }
    // SAFETY: non-null and writable per the caller contract.
    unsafe { data.write_unaligned(convert::ft_data(&state.pose, state.frame)) };
    1
}

#[unsafe(no_mangle)]
pub extern "system" fn FTReportName(_name: i32) {}

#[unsafe(no_mangle)]
pub extern "system" fn FTReportID(_id: i32) {}

#[unsafe(no_mangle)]
pub extern "system" fn FTGetDllVersion() -> *const c_char {
    c"1.0.0.0".as_ptr()
}

#[unsafe(no_mangle)]
pub extern "system" fn FTProvider() -> *const c_char {
    c"FreeTrack".as_ptr()
}

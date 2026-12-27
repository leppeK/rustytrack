//! Win32 helpers shared by the DLL and the bridge.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};

use crate::path;

/// Directory of the module (DLL or exe) containing this code.
fn module_dir() -> Option<PathBuf> {
    static ANCHOR: u8 = 0;
    let mut module = std::ptr::null_mut();
    let mut buf = [0u16; 1024];
    // SAFETY: with FROM_ADDRESS the name argument is an address inside this
    // module; the buffer length passed matches the buffer.
    let len = unsafe {
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            (&raw const ANCHOR).cast(),
            &mut module,
        ) == 0
        {
            return None;
        }
        GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) as usize
    };
    if len == 0 || len >= buf.len() {
        return None;
    }
    let file = PathBuf::from(OsString::from_wide(&buf[..len]));
    file.parent().map(PathBuf::from)
}

/// Resolve the pose file for this process. See [`path::resolve`].
pub fn pose_path() -> Option<PathBuf> {
    let var = |name| std::env::var(name).ok();
    path::resolve(
        var(path::ENV_VAR).as_deref(),
        module_dir().as_deref(),
        var("LOCALAPPDATA").as_deref(),
    )
    .map(PathBuf::from)
}

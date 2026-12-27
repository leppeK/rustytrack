//! Feeds TrackIR (`NPClient`) and FreeTrack games from the rustytrack shared
//! pose file ([`rt_shm`]), on Windows and inside Wine/Proton prefixes.
//!
//! Everything except the Win32 glue is platform independent and tested on the
//! host. The DLL exports live in `exports` (Windows only).

pub mod abi;
pub mod convert;
pub mod path;
pub mod source;

#[cfg(target_os = "windows")]
mod exports;
#[cfg(target_os = "windows")]
pub mod win;

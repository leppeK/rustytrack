//! Drop-in replacement for linuxtrack's client library, fed by rustytrack's
//! shared pose file ([`rt_shm`]).
//!
//! Upstream (<https://github.com/uglyDwarf/linuxtrack/tree/master/src>) has two
//! layers, and this library exports both:
//!
//! - `linuxtrack_*` (`linuxtrack.h`): the API games call. Upstream implements
//!   it in `linuxtrack.c`, a `dlopen` wrapper that is compiled into the game.
//! - `ltr_*` (`liblt.sym`, `ltlib.c`): what that wrapper `dlsym`s from
//!   `liblinuxtrack.so.0`.
//!
//! See `README.md` for installation.

pub mod convert;
#[cfg(target_os = "linux")]
mod ffi;
#[cfg(target_os = "linux")]
mod session;

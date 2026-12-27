//! Stub backend for platforms without a hotkey implementation.

use crate::{Binding, HotkeyEvent, InputDeviceInfo, Trigger};
use rt_core::{Error, Result};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::Duration;

pub(crate) type Compiled = ();

pub(crate) fn compile(_bindings: &[Binding]) -> Result<Compiled> {
    Err(Error::Unsupported("global hotkeys on this platform".into()))
}

pub(crate) fn spawn(
    _: Compiled,
    _: Sender<HotkeyEvent>,
    _: Arc<AtomicBool>,
) -> Result<JoinHandle<()>> {
    Err(Error::Unsupported("global hotkeys on this platform".into()))
}

pub fn list_devices() -> Vec<InputDeviceInfo> {
    Vec::new()
}

pub fn capture_next(_timeout: Duration) -> Option<Trigger> {
    None
}

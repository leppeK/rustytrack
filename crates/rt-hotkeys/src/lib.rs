//! Global hotkeys and joystick button binds.
//!
//! Bindings are read from config (TOML-friendly serde types) and turned into
//! [`HotkeyEvent`]s on a `std::sync::mpsc` channel, from a background thread.
//! Events work while a fullscreen game has focus.
//!
//! Backends:
//! - **Linux**: evdev. Reads `/dev/input/event*` directly without grabbing
//!   devices, so keys still reach the game. Requires read access to the
//!   device nodes: add the user to the `input` group or install a udev
//!   `uaccess` rule. Devices are re-scanned every 2 s for hotplug.
//! - **Windows**: `RegisterHotKey` for keyboard binds, and WinMM `joyGetPosEx`
//!   polled at 100 Hz for joystick buttons 1-32. Joystick binds must use the
//!   numeric button number on Windows.
//! - Other platforms: [`Hotkeys::start`] returns `Error::Unsupported`.
//!
//! Key names use evdev names, e.g. `KEY_F12`, optionally prefixed with
//! modifiers: `ctrl+KEY_HOME`, `ctrl+shift+KEY_F1`. Modifiers are `ctrl`,
//! `shift`, `alt` and `meta` (`super`/`win` are aliases). Numeric codes are
//! accepted too.

use rt_core::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

#[cfg(not(any(target_os = "linux", windows)))]
mod unsupported;
#[cfg(not(any(target_os = "linux", windows)))]
use unsupported as platform;

/// What a binding does. `ZeroHold` is pressed = disabled, released = enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Center,
    Toggle,
    Freeze,
    ZeroHold,
}

/// The physical input that triggers an [`Action`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    /// Keyboard key, e.g. `"KEY_F12"` or `"ctrl+KEY_HOME"`.
    Key { key: String },
    /// Joystick/HOTAS button. `device` is a case-insensitive substring of the
    /// device name (empty = any joystick); `button` is an evdev name such as
    /// `"BTN_TRIGGER_HAPPY5"` or a numeric code (Windows: `"1"`..`"32"`).
    JoyButton {
        #[serde(default)]
        device: String,
        button: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub action: Action,
    pub trigger: Trigger,
}

/// Emitted for each press (`pressed == true`) and release of a bound input.
/// Consumers that only care about presses can ignore `pressed == false`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyEvent {
    pub action: Action,
    pub pressed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Keyboard,
    Joystick,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDeviceInfo {
    /// `/dev/input/eventN` on Linux, `joyN` on Windows.
    pub path: PathBuf,
    pub name: String,
    pub kind: DeviceKind,
}

/// Running hotkey listener. Dropping it stops the background thread.
pub struct Hotkeys {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Hotkeys {
    /// Validates `bindings` and starts listening. Events arrive on the
    /// returned receiver until [`Hotkeys::stop`] or drop.
    pub fn start(bindings: Vec<Binding>) -> Result<(Hotkeys, Receiver<HotkeyEvent>)> {
        let compiled = platform::compile(&bindings)?;
        let (tx, rx): (Sender<HotkeyEvent>, _) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread = platform::spawn(compiled, tx, stop.clone())?;
        Ok((
            Hotkeys {
                stop,
                thread: Some(thread),
            },
            rx,
        ))
    }

    /// Stops the listener thread and waits for it to exit. Idempotent.
    pub fn stop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Lists keyboards and joysticks that can be read on this system. Devices
/// that cannot be opened (permissions) are skipped with a warning on stderr.
pub fn list_devices() -> Vec<InputDeviceInfo> {
    platform::list_devices()
}

/// Waits up to `timeout` for the next key or joystick button press and
/// returns it as a [`Trigger`] ready to store in a [`Binding`]. Used by the
/// GUI's "press a button to bind" feature. Returns `None` on timeout.
pub fn capture_next(timeout: Duration) -> Option<Trigger> {
    platform::capture_next(timeout)
}

/// Modifier bit flags used by key triggers.
pub(crate) mod mods {
    pub const CTRL: u8 = 1;
    pub const SHIFT: u8 = 2;
    pub const ALT: u8 = 4;
    pub const META: u8 = 8;
}

/// A parsed `"ctrl+shift+KEY_F1"` string: modifier bits plus the key name
/// (upper-cased, not yet resolved to a platform code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeySpec {
    pub mods: u8,
    pub key: String,
}

pub(crate) fn parse_key_spec(s: &str) -> Result<KeySpec> {
    let parts: Vec<&str> = s.split('+').map(str::trim).collect();
    let Some((key, prefix)) = parts.split_last() else {
        return Err(Error::Config(format!("empty key binding '{s}'")));
    };
    if key.is_empty() {
        return Err(Error::Config(format!("missing key name in '{s}'")));
    }
    let mut mods = 0;
    for m in prefix {
        mods |= match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods::CTRL,
            "shift" => mods::SHIFT,
            "alt" => mods::ALT,
            "meta" | "super" | "win" => mods::META,
            _ => return Err(Error::Config(format!("unknown modifier '{m}' in '{s}'"))),
        };
    }
    Ok(KeySpec {
        mods,
        key: key.to_ascii_uppercase(),
    })
}

/// Inverse of [`parse_key_spec`]: `format_key_spec(CTRL, "KEY_HOME")` is
/// `"ctrl+KEY_HOME"`.
pub(crate) fn format_key_spec(mods: u8, key: &str) -> String {
    let mut s = String::new();
    for (bit, name) in [
        (mods::CTRL, "ctrl+"),
        (mods::SHIFT, "shift+"),
        (mods::ALT, "alt+"),
        (mods::META, "meta+"),
    ] {
        if mods & bit != 0 {
            s.push_str(name);
        }
    }
    s.push_str(key);
    s
}

/// Case-insensitive substring match of a device name against a filter.
pub(crate) fn name_matches(name_lowercase: &str, filter_lowercase: &str) -> bool {
    name_lowercase.contains(filter_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_key() {
        let k = parse_key_spec("KEY_F12").unwrap();
        assert_eq!(k.mods, 0);
        assert_eq!(k.key, "KEY_F12");
    }

    #[test]
    fn parses_modifiers_case_insensitively() {
        let k = parse_key_spec("Ctrl+Shift+key_home").unwrap();
        assert_eq!(k.mods, mods::CTRL | mods::SHIFT);
        assert_eq!(k.key, "KEY_HOME");
        assert_eq!(
            parse_key_spec("super+alt+KEY_A").unwrap().mods,
            mods::META | mods::ALT
        );
    }

    #[test]
    fn rejects_bad_key_specs() {
        assert!(parse_key_spec("hyper+KEY_A").is_err());
        assert!(parse_key_spec("ctrl+").is_err());
        assert!(parse_key_spec("").is_err());
    }

    #[test]
    fn format_round_trips() {
        let s = format_key_spec(mods::CTRL | mods::META, "KEY_F1");
        assert_eq!(s, "ctrl+meta+KEY_F1");
        let k = parse_key_spec(&s).unwrap();
        assert_eq!(
            (k.mods, k.key.as_str()),
            (mods::CTRL | mods::META, "KEY_F1")
        );
    }

    #[test]
    fn name_filter_is_substring() {
        assert!(name_matches("thrustmaster hotas warthog", "warthog"));
        assert!(name_matches("anything", ""));
        assert!(!name_matches("logitech", "warthog"));
    }
}

//! Linux backend: evdev over `/dev/input/event*`, read with `poll(2)`.
//! Devices are opened read-only and never grabbed.

use crate::{
    Action, Binding, DeviceKind, HotkeyEvent, InputDeviceInfo, Trigger, format_key_spec, mods,
    name_matches, parse_key_spec,
};
use evdev::{Device, EventType, KeyCode};
use rt_core::{Error, Result};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const RESCAN: Duration = Duration::from_secs(2);
const POLL_MS: i32 = 100;

/// A compiled binding. `joy == None` means a keyboard key.
pub(crate) struct Bind {
    action: Action,
    code: u16,
    mods: u8,
    joy: Option<String>,
}

pub(crate) type Compiled = Vec<Bind>;

fn resolve_code(name: &str) -> Result<u16> {
    let up = name.trim().to_ascii_uppercase();
    if let Ok(n) = up.parse::<u16>() {
        return Ok(n);
    }
    KeyCode::from_str(&up)
        .map(|k| k.0)
        .map_err(|_| Error::Config(format!("unknown key or button name '{name}'")))
}

pub(crate) fn compile(bindings: &[Binding]) -> Result<Compiled> {
    bindings
        .iter()
        .map(|b| match &b.trigger {
            Trigger::Key { key } => {
                let spec = parse_key_spec(key)?;
                Ok(Bind {
                    action: b.action,
                    code: resolve_code(&spec.key)?,
                    mods: spec.mods,
                    joy: None,
                })
            }
            Trigger::JoyButton { device, button } => Ok(Bind {
                action: b.action,
                code: resolve_code(button)?,
                mods: 0,
                joy: Some(device.trim().to_lowercase()),
            }),
        })
        .collect()
}

pub(crate) fn spawn(
    binds: Compiled,
    tx: Sender<HotkeyEvent>,
    stop: Arc<AtomicBool>,
) -> Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("rt-hotkeys".into())
        .spawn(move || run(binds, tx, stop))
        .map_err(Error::from)
}

/// Keyboard-or-joystick classification of an opened device.
struct Dev {
    path: PathBuf,
    name: String,
    name_lc: String,
    dev: Device,
    is_kb: bool,
    is_joy: bool,
    mods: u8,
    /// Indices into the binding list that are currently held on this device.
    active: Vec<usize>,
}

fn modifier_bit(code: u16) -> u8 {
    match KeyCode(code) {
        KeyCode::KEY_LEFTCTRL | KeyCode::KEY_RIGHTCTRL => mods::CTRL,
        KeyCode::KEY_LEFTSHIFT | KeyCode::KEY_RIGHTSHIFT => mods::SHIFT,
        KeyCode::KEY_LEFTALT | KeyCode::KEY_RIGHTALT => mods::ALT,
        KeyCode::KEY_LEFTMETA | KeyCode::KEY_RIGHTMETA => mods::META,
        _ => 0,
    }
}

fn is_joy_code(code: u16) -> bool {
    (0x120..=0x13f).contains(&code) || (0x2c0..=0x2ff).contains(&code)
}

fn code_name(code: u16) -> String {
    let s = format!("{:?}", KeyCode(code));
    if s.starts_with("unknown key") {
        code.to_string()
    } else {
        s
    }
}

fn classify(dev: &Device) -> (bool, bool) {
    let Some(keys) = dev.supported_keys() else {
        return (false, false);
    };
    let is_kb = keys.contains(KeyCode::KEY_A);
    let is_joy = keys.iter().any(|k| is_joy_code(k.0));
    (is_kb, is_joy)
}

/// Open devices plus the bookkeeping needed for hotplug rescans.
#[derive(Default)]
struct Hub {
    devs: Vec<Dev>,
    /// Paths already probed (opened or ignored); pruned when the node vanishes.
    seen: HashSet<PathBuf>,
    /// Paths that failed with EACCES; retried on every scan and warned once.
    denied: HashSet<PathBuf>,
    warned: bool,
    fds: Vec<libc::pollfd>,
    scratch: Vec<(u16, i32)>,
}

impl Hub {
    /// Opens new `/dev/input/event*` nodes for which `keep(is_kb, is_joy, name)`
    /// is true. Never grabs a device.
    fn scan(&mut self, keep: impl Fn(bool, bool, &str) -> bool) {
        let Ok(rd) = fs::read_dir("/dev/input") else {
            return;
        };
        let mut present = HashSet::new();
        for ent in rd.flatten() {
            let path = ent.path();
            if !ent.file_name().to_string_lossy().starts_with("event") {
                continue;
            }
            present.insert(path.clone());
            if self.seen.contains(&path) {
                continue;
            }
            match Device::open(&path) {
                Ok(dev) => {
                    let (is_kb, is_joy) = classify(&dev);
                    let name = dev.name().unwrap_or("").to_string();
                    self.seen.insert(path.clone());
                    if (is_kb || is_joy)
                        && keep(is_kb, is_joy, &name)
                        && dev.set_nonblocking(true).is_ok()
                    {
                        self.devs.push(Dev {
                            path,
                            name_lc: name.to_lowercase(),
                            name,
                            dev,
                            is_kb,
                            is_joy,
                            mods: 0,
                            active: Vec::with_capacity(4),
                        });
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    if self.denied.insert(path.clone()) {
                        eprintln!(
                            "rt-hotkeys: cannot open {}: permission denied. Add your user to the \
                             'input' group or install a udev uaccess rule to enable global hotkeys.",
                            path.display()
                        );
                    }
                }
                Err(_) => {
                    self.seen.insert(path);
                }
            }
        }
        self.seen.retain(|p| present.contains(p));
        self.denied.retain(|p| present.contains(p));
        if self.devs.is_empty() && !self.denied.is_empty() && !self.warned {
            self.warned = true;
            eprintln!(
                "rt-hotkeys: no keyboard or joystick could be opened (permission denied on {} device(s)). \
                 Global hotkeys are disabled until the input devices are readable.",
                self.denied.len()
            );
        }
    }

    /// Waits up to `timeout_ms` for input and calls `on_key(dev, code, value)`
    /// for every key/button event. Devices that disappear are dropped.
    fn wait(&mut self, timeout_ms: i32, mut on_key: impl FnMut(&mut Dev, u16, i32)) {
        if self.devs.is_empty() {
            std::thread::sleep(Duration::from_millis(timeout_ms.max(0) as u64));
            return;
        }
        self.fds.clear();
        self.fds.extend(self.devs.iter().map(|d| libc::pollfd {
            fd: d.dev.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        }));
        // SAFETY: `fds` is a valid, initialised slice of pollfd for the duration of the call.
        let n = unsafe {
            libc::poll(
                self.fds.as_mut_ptr(),
                self.fds.len() as libc::nfds_t,
                timeout_ms,
            )
        };
        if n <= 0 {
            return;
        }
        let mut i = 0;
        while i < self.devs.len() {
            let revents = self.fds[i].revents;
            if revents == 0 {
                i += 1;
                continue;
            }
            let dev = &mut self.devs[i];
            let mut gone = revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0;
            if !gone {
                self.scratch.clear();
                match dev.dev.fetch_events() {
                    Ok(evs) => self.scratch.extend(
                        evs.filter(|e| e.event_type() == EventType::KEY)
                            .map(|e| (e.code(), e.value())),
                    ),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(_) => gone = true,
                }
                for &(code, value) in &self.scratch {
                    on_key(dev, code, value);
                }
            }
            if gone {
                self.seen.remove(&self.devs[i].path);
                self.devs.swap_remove(i);
                self.fds.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }
}

fn matches_device(b: &Bind, dev: &Dev) -> bool {
    match &b.joy {
        None => dev.is_kb,
        Some(filter) => dev.is_joy && name_matches(&dev.name_lc, filter),
    }
}

fn run(binds: Compiled, tx: Sender<HotkeyEvent>, stop: Arc<AtomicBool>) {
    let wants_keys = binds.iter().any(|b| b.joy.is_none());
    let keep = |is_kb: bool, is_joy: bool, name: &str| {
        (is_kb && wants_keys)
            || (is_joy
                && binds.iter().any(|b| {
                    b.joy
                        .as_deref()
                        .is_some_and(|f| name_matches(&name.to_lowercase(), f))
                }))
    };
    let mut hub = Hub::default();
    let mut last_scan: Option<Instant> = None;
    while !stop.load(Ordering::Relaxed) {
        if last_scan.is_none_or(|t| t.elapsed() >= RESCAN) {
            hub.scan(keep);
            last_scan = Some(Instant::now());
        }
        hub.wait(POLL_MS, |dev, code, value| {
            handle(dev, &binds, &tx, code, value)
        });
    }
}

fn handle(dev: &mut Dev, binds: &[Bind], tx: &Sender<HotkeyEvent>, code: u16, value: i32) {
    if dev.is_kb && modifier_bit(code) != 0 {
        match value {
            1 => dev.mods |= modifier_bit(code),
            0 => dev.mods &= !modifier_bit(code),
            _ => {}
        }
    }
    match value {
        1 => {
            for (i, b) in binds.iter().enumerate() {
                if b.code != code || !matches_device(b, dev) {
                    continue;
                }
                if b.joy.is_none() && b.mods != dev.mods {
                    continue;
                }
                dev.active.push(i);
                let _ = tx.send(HotkeyEvent {
                    action: b.action,
                    pressed: true,
                });
            }
        }
        0 => {
            let mut k = 0;
            while k < dev.active.len() {
                let b = &binds[dev.active[k]];
                if b.code == code {
                    let _ = tx.send(HotkeyEvent {
                        action: b.action,
                        pressed: false,
                    });
                    dev.active.swap_remove(k);
                } else {
                    k += 1;
                }
            }
        }
        _ => {}
    }
}

pub fn list_devices() -> Vec<InputDeviceInfo> {
    let mut hub = Hub::default();
    hub.scan(|_, _, _| true);
    hub.devs
        .into_iter()
        .map(|d| InputDeviceInfo {
            path: d.path,
            name: d.name,
            kind: if d.is_kb {
                DeviceKind::Keyboard
            } else {
                DeviceKind::Joystick
            },
        })
        .collect()
}

pub fn capture_next(timeout: Duration) -> Option<Trigger> {
    let mut hub = Hub::default();
    hub.scan(|_, _, _| true);
    let deadline = Instant::now() + timeout;
    let mut found = None;
    while found.is_none() {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let ms = (deadline - now).as_millis().min(POLL_MS as u128).max(1) as i32;
        hub.wait(ms, |dev, code, value| {
            if found.is_some() {
                return;
            }
            if dev.is_kb && modifier_bit(code) != 0 {
                match value {
                    1 => dev.mods |= modifier_bit(code),
                    0 => dev.mods &= !modifier_bit(code),
                    _ => {}
                }
                return;
            }
            if value != 1 {
                return;
            }
            if dev.is_joy && is_joy_code(code) {
                found = Some(Trigger::JoyButton {
                    device: dev.name.clone(),
                    button: code_name(code),
                });
            } else if dev.is_kb && !is_joy_code(code) {
                found = Some(Trigger::Key {
                    key: format_key_spec(dev.mods, &code_name(code)),
                });
            }
        });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs /dev/input access (input group)"]
    fn lists_devices_and_resolves_names() {
        for d in list_devices() {
            println!("{:?} {} {:?}", d.path, d.name, d.kind);
        }
        assert_eq!(resolve_code("KEY_F12").unwrap(), KeyCode::KEY_F12.0);
        assert_eq!(resolve_code("BTN_TRIGGER_HAPPY5").unwrap(), 0x2c4);
        assert_eq!(resolve_code("300").unwrap(), 300);
        assert!(resolve_code("KEY_NOPE").is_err());
        assert_eq!(code_name(KeyCode::KEY_HOME.0), "KEY_HOME");
    }
}

//! Windows backend: `RegisterHotKey` for keyboard binds (press), key-state
//! polling for their release, and WinMM `joyGetPosEx` polled at 100 Hz for
//! joystick buttons 1-32. Everything runs on one thread.

use crate::{
    Action, Binding, DeviceKind, HotkeyEvent, InputDeviceInfo, Trigger, format_key_spec, mods,
    name_matches, parse_key_spec,
};
use rt_core::{Error, Result};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, SyncSender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Media::Multimedia::{
    JOY_RETURNBUTTONS, JOYCAPSW, JOYINFOEX, joyGetDevCapsW, joyGetNumDevs, joyGetPosEx,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW, WM_HOTKEY};

const MAX_JOY: usize = 16;
const RESCAN: Duration = Duration::from_secs(2);

const NAMED_KEYS: &[(&str, u32)] = &[
    ("ESC", 0x1B),
    ("ENTER", 0x0D),
    ("TAB", 0x09),
    ("SPACE", 0x20),
    ("BACKSPACE", 0x08),
    ("INSERT", 0x2D),
    ("DELETE", 0x2E),
    ("HOME", 0x24),
    ("END", 0x23),
    ("PAGEUP", 0x21),
    ("PAGEDOWN", 0x22),
    ("UP", 0x26),
    ("DOWN", 0x28),
    ("LEFT", 0x25),
    ("RIGHT", 0x27),
    ("PAUSE", 0x13),
    ("SCROLLLOCK", 0x91),
    ("SYSRQ", 0x2C),
    ("CAPSLOCK", 0x14),
    ("NUMLOCK", 0x90),
];

fn vk_from_name(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("KEY_")?;
    if let Some(e) = NAMED_KEYS.iter().find(|e| e.0 == rest) {
        return Some(e.1);
    }
    if let [c] = rest.as_bytes() {
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(*c as u32);
        }
    }
    if let Some(n) = rest
        .strip_prefix("KP")
        .and_then(|d| d.parse::<u32>().ok())
        .filter(|n| *n <= 9)
    {
        return Some(0x60 + n);
    }
    rest.strip_prefix('F')
        .and_then(|d| d.parse::<u32>().ok())
        .filter(|n| (1..=24).contains(n))
        .map(|n| 0x6F + n)
}

fn name_from_vk(vk: u32) -> Option<String> {
    if let Some(e) = NAMED_KEYS.iter().find(|e| e.1 == vk) {
        return Some(format!("KEY_{}", e.0));
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => Some(format!("KEY_{}", vk as u8 as char)),
        0x60..=0x69 => Some(format!("KEY_KP{}", vk - 0x60)),
        0x70..=0x87 => Some(format!("KEY_F{}", vk - 0x6F)),
        _ => None,
    }
}

fn key_down(vk: i32) -> bool {
    // SAFETY: GetAsyncKeyState has no pointer arguments.
    (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
}

fn current_mods() -> u8 {
    let mut m = 0;
    if key_down(0x11) {
        m |= mods::CTRL;
    }
    if key_down(0x10) {
        m |= mods::SHIFT;
    }
    if key_down(0x12) {
        m |= mods::ALT;
    }
    if key_down(0x5B) || key_down(0x5C) {
        m |= mods::META;
    }
    m
}

fn win_mods(m: u8) -> u32 {
    let mut f = 0;
    if m & mods::CTRL != 0 {
        f |= MOD_CONTROL;
    }
    if m & mods::SHIFT != 0 {
        f |= MOD_SHIFT;
    }
    if m & mods::ALT != 0 {
        f |= MOD_ALT;
    }
    if m & mods::META != 0 {
        f |= MOD_WIN;
    }
    f
}

pub(crate) struct KeyBind {
    action: Action,
    vk: u32,
    mods: u32,
    held: bool,
}

pub(crate) struct JoyBind {
    action: Action,
    device: String,
    mask: u32,
}

pub(crate) struct Compiled {
    keys: Vec<KeyBind>,
    joys: Vec<JoyBind>,
}

pub(crate) fn compile(bindings: &[Binding]) -> Result<Compiled> {
    let mut c = Compiled {
        keys: Vec::new(),
        joys: Vec::new(),
    };
    for b in bindings {
        match &b.trigger {
            Trigger::Key { key } => {
                let spec = parse_key_spec(key)?;
                let vk = vk_from_name(&spec.key)
                    .ok_or_else(|| Error::Config(format!("unknown key '{key}' on Windows")))?;
                c.keys.push(KeyBind {
                    action: b.action,
                    vk,
                    mods: win_mods(spec.mods),
                    held: false,
                });
            }
            Trigger::JoyButton { device, button } => {
                let n = button
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (1..=32).contains(n))
                    .ok_or_else(|| {
                        Error::Config(format!(
                            "joystick button must be 1-32 on Windows, got '{button}'"
                        ))
                    })?;
                c.joys.push(JoyBind {
                    action: b.action,
                    device: device.trim().to_lowercase(),
                    mask: 1 << (n - 1),
                });
            }
        }
    }
    Ok(c)
}

pub(crate) fn spawn(
    c: Compiled,
    tx: Sender<HotkeyEvent>,
    stop: Arc<AtomicBool>,
) -> Result<JoinHandle<()>> {
    let (init_tx, init_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);
    let handle = std::thread::Builder::new()
        .name("rt-hotkeys".into())
        .spawn(move || run(c, tx, stop, init_tx))?;
    match init_rx.recv() {
        Ok(Ok(())) => Ok(handle),
        Ok(Err(e)) => {
            let _ = handle.join();
            Err(e)
        }
        Err(_) => {
            let _ = handle.join();
            Err(Error::Other("hotkey thread exited during setup".into()))
        }
    }
}

fn joy_names() -> Vec<String> {
    // SAFETY: joyGetNumDevs has no arguments.
    let n = unsafe { joyGetNumDevs() }.min(MAX_JOY as u32);
    (0..n)
        .map(|id| {
            // SAFETY: JOYCAPSW is plain old data; zero is a valid bit pattern.
            let mut caps: JOYCAPSW = unsafe { std::mem::zeroed() };
            // SAFETY: `caps` is valid for writes and the size passed matches its type.
            let rc = unsafe {
                joyGetDevCapsW(
                    id as usize,
                    &mut caps,
                    std::mem::size_of::<JOYCAPSW>() as u32,
                )
            };
            if rc != 0 {
                return String::new();
            }
            let end = caps
                .szPname
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(caps.szPname.len());
            String::from_utf16_lossy(&caps.szPname[..end])
        })
        .collect()
}

fn joy_buttons(id: u32) -> Option<u32> {
    // SAFETY: JOYINFOEX is plain old data; zero is a valid bit pattern.
    let mut info: JOYINFOEX = unsafe { std::mem::zeroed() };
    info.dwSize = std::mem::size_of::<JOYINFOEX>() as u32;
    info.dwFlags = JOY_RETURNBUTTONS as u32;
    // SAFETY: `info` is valid for writes and has dwSize set as WinMM requires.
    (unsafe { joyGetPosEx(id, &mut info) } == 0).then_some(info.dwButtons)
}

fn run(
    mut c: Compiled,
    tx: Sender<HotkeyEvent>,
    stop: Arc<AtomicBool>,
    init: SyncSender<Result<()>>,
) {
    for (i, k) in c.keys.iter().enumerate() {
        // SAFETY: a NULL window registers the hotkey for this thread's message queue.
        let ok = unsafe { RegisterHotKey(null_mut(), i as i32, k.mods | MOD_NOREPEAT, k.vk) };
        if ok == 0 {
            for j in 0..i {
                // SAFETY: unregisters ids previously registered by this thread.
                unsafe { UnregisterHotKey(null_mut(), j as i32) };
            }
            let _ = init.send(Err(Error::Device(format!(
                "RegisterHotKey failed for vk 0x{:X}; another program may own this key",
                k.vk
            ))));
            return;
        }
    }
    let _ = init.send(Ok(()));

    let mut names = joy_names_lc();
    let mut prev = [0u32; MAX_JOY];
    let mut last_scan = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        if last_scan.elapsed() >= RESCAN {
            names = joy_names_lc();
            last_scan = Instant::now();
        }
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: `msg` is valid for writes; the NULL window retrieves this thread's messages.
        while unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if msg.message == WM_HOTKEY {
                if let Some(k) = c.keys.get_mut(msg.wParam) {
                    k.held = true;
                    let _ = tx.send(HotkeyEvent {
                        action: k.action,
                        pressed: true,
                    });
                }
            }
        }
        for k in c.keys.iter_mut() {
            if k.held && !key_down(k.vk as i32) {
                k.held = false;
                let _ = tx.send(HotkeyEvent {
                    action: k.action,
                    pressed: false,
                });
            }
        }
        if !c.joys.is_empty() {
            for (id, name) in names.iter().enumerate() {
                let Some(cur) = joy_buttons(id as u32) else {
                    continue;
                };
                let changed = cur ^ prev[id];
                if changed != 0 {
                    for j in &c.joys {
                        if (changed & j.mask) != 0 && name_matches(name, &j.device) {
                            let _ = tx.send(HotkeyEvent {
                                action: j.action,
                                pressed: (cur & j.mask) != 0,
                            });
                        }
                    }
                }
                prev[id] = cur;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    for i in 0..c.keys.len() {
        // SAFETY: unregisters ids registered above on this thread.
        unsafe { UnregisterHotKey(null_mut(), i as i32) };
    }
}

fn joy_names_lc() -> Vec<String> {
    joy_names().into_iter().map(|n| n.to_lowercase()).collect()
}

pub fn list_devices() -> Vec<InputDeviceInfo> {
    joy_names()
        .into_iter()
        .enumerate()
        .map(|(i, name)| InputDeviceInfo {
            path: PathBuf::from(format!("joy{i}")),
            name,
            kind: DeviceKind::Joystick,
        })
        .collect()
}

pub fn capture_next(timeout: Duration) -> Option<Trigger> {
    let names = joy_names();
    let mut prev_joy = [0u32; MAX_JOY];
    for (id, prev) in prev_joy.iter_mut().enumerate().take(names.len()) {
        *prev = joy_buttons(id as u32).unwrap_or(0);
    }
    let mut prev_keys = [false; 256];
    for vk in 1..=0xFE_usize {
        prev_keys[vk] = key_down(vk as i32);
    }
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        for vk in 1..=0xFEu32 {
            let down = key_down(vk as i32);
            let was_down = std::mem::replace(&mut prev_keys[vk as usize], down);
            if down && !was_down {
                if let Some(name) = name_from_vk(vk) {
                    return Some(Trigger::Key {
                        key: format_key_spec(current_mods(), &name),
                    });
                }
            }
        }
        for (id, name) in names.iter().enumerate() {
            let Some(cur) = joy_buttons(id as u32) else {
                continue;
            };
            let new = cur & !prev_joy[id];
            prev_joy[id] = cur;
            if new != 0 {
                return Some(Trigger::JoyButton {
                    device: name.clone(),
                    button: (new.trailing_zeros() + 1).to_string(),
                });
            }
        }
    }
    None
}

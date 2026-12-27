//! The library must export upstream's full symbol set. Skipped without `nm`.
#![cfg(target_os = "linux")]

use std::process::Command;

/// `linuxtrack.h`
const WRAPPER: &[&str] = &[
    "init",
    "shutdown",
    "suspend",
    "wakeup",
    "recenter",
    "explain",
    "get_tracking_state",
    "get_pose",
    "get_pose_full",
    "get_abs_pose",
    "request_frames",
    "get_frame",
    "notification_on",
    "get_notify_pipe",
    "wait",
];

#[test]
fn exports_every_symbol() {
    let so = std::env::current_exe()
        .unwrap()
        .with_file_name("liblinuxtrack.so");
    let Ok(out) = Command::new("nm")
        .args(["-D", "--defined-only"])
        .arg(&so)
        .output()
    else {
        eprintln!("skipped: nm not found");
        return;
    };
    assert!(out.status.success(), "nm failed on {}", so.display());
    let text = String::from_utf8_lossy(&out.stdout);
    let exported: Vec<&str> = text
        .lines()
        .filter_map(|l| l.split_whitespace().nth(2))
        .collect();

    // liblt.sym is the wrapper API minus the prefix, plus ltr_log_message.
    let required = WRAPPER
        .iter()
        .flat_map(|n| [format!("ltr_{n}"), format!("linuxtrack_{n}")])
        .chain(["ltr_log_message".to_owned()]);
    for name in required {
        assert!(exported.contains(&name.as_str()), "missing {name}");
    }
}

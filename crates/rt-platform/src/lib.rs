//! OS abstraction layer. Platform-specific implementations live in
//! `linux.rs` / `windows.rs` behind `cfg(target_os)` and are added per phase
//! (shared memory, hotkeys, IPC, autostart).

use std::path::PathBuf;

use directories::ProjectDirs;
use rt_core::{Error, Result};

fn project_dirs() -> Result<ProjectDirs> {
    ProjectDirs::from("io.github", "leppek", "rustytrack")
        .ok_or_else(|| Error::NotFound("home directory".into()))
}

/// `~/.config/rustytrack` on Linux, `%APPDATA%\leppek\rustytrack\config` on Windows.
pub fn config_dir() -> Result<PathBuf> {
    Ok(project_dirs()?.config_dir().to_path_buf())
}

/// Directory holding per-game profiles.
pub fn profiles_dir() -> Result<PathBuf> {
    Ok(config_dir()?.join("profiles"))
}

/// User data (e.g. extracted TrackIR firmware, recordings).
pub fn data_dir() -> Result<PathBuf> {
    Ok(project_dirs()?.data_dir().to_path_buf())
}

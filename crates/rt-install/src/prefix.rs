//! Installs the NPClient / FreeTrack bridge into a Wine or Proton prefix, and
//! reverses it.
//!
//! Layout inside the prefix:
//! - `drive_c/Program Files/rustytrack/` holds the DLLs, the bridge exe and
//!   `rustytrack-shm.txt` (the Windows path of the pose file, `Z:\...`).
//! - `user.reg` gets `Path` values under the NPClient and FreeTrack keys,
//!   pointing at that directory. The original file is copied to
//!   `user.reg.rustytrack.bak` on the first install.
//!
//! Editing `user.reg` while a wineserver for that prefix is alive is unsafe:
//! the running server overwrites it. Installs and uninstalls therefore refuse
//! to run in that state unless `force` is set.

use std::fs;
use std::path::{Path, PathBuf};

use rt_core::{Error, Result};

use crate::reg;

/// Windows path (with trailing backslash) that the registry values point to.
pub const WINDOWS_DIR: &str = r"C:\Program Files\rustytrack\";
/// Install directory relative to the prefix root.
pub const INSTALL_SUBDIR: &str = "drive_c/Program Files/rustytrack";
pub const SHM_FILE_NAME: &str = "rustytrack-shm.txt";
pub const REG_FILE: &str = "user.reg";
pub const REG_BACKUP: &str = "user.reg.rustytrack.bak";
pub const NPCLIENT_KEY: &str = r"Software\NaturalPoint\NATURALPOINT\NPClient Location";
pub const FREETRACK_KEY: &str = r"Software\Freetrack\FreeTrackClient";
pub const BRIDGE_EXE_NAME: &str = "rustytrack-ft-bridge.exe";
/// File names of the copied artifacts inside the install dir.
pub const FILE_NAMES: [&str; 5] = [
    "NPClient64.dll",
    "NPClient.dll",
    "FreeTrackClient64.dll",
    "FreeTrackClient.dll",
    BRIDGE_EXE_NAME,
];

/// Built artifacts to install. Each path is a file on the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifacts {
    pub npclient64: PathBuf,
    pub npclient32: PathBuf,
    pub freetrack64: PathBuf,
    pub freetrack32: PathBuf,
    pub ft_bridge: PathBuf,
}

impl Artifacts {
    /// `(source, file name inside the install dir)` pairs.
    fn files(&self) -> [(&Path, &str); 5] {
        [
            (&self.npclient64, FILE_NAMES[0]),
            (&self.npclient32, FILE_NAMES[1]),
            (&self.freetrack64, FILE_NAMES[2]),
            (&self.freetrack32, FILE_NAMES[3]),
            (&self.ft_bridge, FILE_NAMES[4]),
        ]
    }
}

/// Directory inside the prefix where the bridge files are installed.
pub fn install_dir(prefix: &Path) -> PathBuf {
    prefix.join(INSTALL_SUBDIR)
}

/// Converts an absolute Unix path to the Wine `Z:` drive path.
pub fn shm_windows_path(unix: &Path) -> Result<String> {
    let s = unix
        .to_str()
        .ok_or_else(|| Error::Config("shm path is not valid UTF-8".into()))?;
    let rest = s
        .strip_prefix('/')
        .ok_or_else(|| Error::Config(format!("shm path must be absolute: {s}")))?;
    Ok(format!("Z:\\{}", rest.replace('/', "\\")))
}

/// Installs the bridge into `prefix`. `shm_path` is the host pose file
/// (`rt_shm::default_path()`). Returns the install directory.
pub fn install_into_prefix(
    prefix: &Path,
    artifacts: &Artifacts,
    shm_path: &Path,
) -> Result<PathBuf> {
    install_into_prefix_forced(prefix, artifacts, shm_path, false)
}

/// Like [`install_into_prefix`], but `force` skips the running-wineserver check.
pub fn install_into_prefix_forced(
    prefix: &Path,
    artifacts: &Artifacts,
    shm_path: &Path,
    force: bool,
) -> Result<PathBuf> {
    check_prefix(prefix)?;
    guard_idle(prefix, force)?;
    let shm = shm_windows_path(shm_path)?;

    let dir = install_dir(prefix);
    fs::create_dir_all(&dir)?;
    for (src, name) in artifacts.files() {
        fs::copy(src, dir.join(name))?;
    }
    fs::write(dir.join(SHM_FILE_NAME), format!("{shm}\n"))?;

    update_registry(prefix, |text, ts| {
        let text = reg::set_string(text, NPCLIENT_KEY, "Path", WINDOWS_DIR, ts);
        reg::set_string(&text, FREETRACK_KEY, "Path", WINDOWS_DIR, ts)
    })?;
    Ok(dir)
}

/// Reverses [`install_into_prefix`]: removes the registry values that point to
/// rustytrack and deletes the installed files.
pub fn uninstall_from_prefix(prefix: &Path) -> Result<()> {
    uninstall_from_prefix_forced(prefix, false)
}

/// Like [`uninstall_from_prefix`], but `force` skips the running-wineserver check.
pub fn uninstall_from_prefix_forced(prefix: &Path, force: bool) -> Result<()> {
    check_prefix(prefix)?;
    guard_idle(prefix, force)?;

    update_registry(prefix, |text, _| {
        let mut text = text.to_string();
        for key in [NPCLIENT_KEY, FREETRACK_KEY] {
            if reg::get_string(&text, key, "Path").as_deref() == Some(WINDOWS_DIR) {
                text = reg::remove_value(&text, key, "Path");
            }
        }
        text
    })?;

    let dir = install_dir(prefix);
    for name in FILE_NAMES.iter().chain(&[SHM_FILE_NAME]) {
        remove_if_exists(&dir.join(name))?;
    }
    let _ = fs::remove_dir(&dir);
    Ok(())
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn check_prefix(prefix: &Path) -> Result<()> {
    if prefix.join(REG_FILE).is_file() && prefix.join("drive_c").is_dir() {
        Ok(())
    } else {
        Err(Error::Config(format!(
            "{} is not a Wine prefix (no {REG_FILE} / drive_c)",
            prefix.display()
        )))
    }
}

fn guard_idle(prefix: &Path, force: bool) -> Result<()> {
    if !force && wine_prefix_in_use(prefix)? {
        return Err(Error::Device(format!(
            "a wineserver is running for {}; close the game (and wait for wineserver to exit) or pass force",
            prefix.display()
        )));
    }
    Ok(())
}

/// Reads `user.reg`, applies `edit`, and writes it back atomically if it
/// changed. The first time, the original is saved to `user.reg.rustytrack.bak`.
fn update_registry(prefix: &Path, edit: impl Fn(&str, u64) -> String) -> Result<()> {
    let path = prefix.join(REG_FILE);
    let text = fs::read_to_string(&path)?;
    let backup = prefix.join(REG_BACKUP);
    if !backup.exists() {
        fs::write(&backup, &text)?;
    }
    let new = edit(&text, reg::now_secs());
    if new != text {
        let tmp = prefix.join("user.reg.rustytrack.tmp");
        fs::write(&tmp, &new)?;
        fs::rename(&tmp, &path)?;
    }
    Ok(())
}

/// True if a `wineserver` process runs with `WINEPREFIX` set to `prefix`.
/// Always false on non-Linux hosts, where the check is not implemented.
pub fn wine_prefix_in_use(prefix: &Path) -> Result<bool> {
    #[cfg(target_os = "linux")]
    {
        let want = fs::canonicalize(prefix).unwrap_or_else(|_| prefix.to_path_buf());
        for entry in fs::read_dir("/proc")?.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let pid = entry.path();
            let is_server = fs::read_to_string(pid.join("comm"))
                .map(|c| c.trim() == "wineserver")
                .unwrap_or(false);
            if !is_server {
                continue;
            }
            if let Ok(env) = fs::read(pid.join("environ"))
                && environ_has_prefix(&env, &want)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = prefix;
        Ok(false)
    }
}

/// Checks a NUL-separated environ block for `WINEPREFIX=<want>`.
pub fn environ_has_prefix(environ: &[u8], want: &Path) -> bool {
    let want = fs::canonicalize(want).unwrap_or_else(|_| want.to_path_buf());
    environ
        .split(|&b| b == 0)
        .filter_map(|kv| kv.strip_prefix(b"WINEPREFIX="))
        .any(|v| {
            let p = PathBuf::from(String::from_utf8_lossy(v).into_owned());
            fs::canonicalize(&p).unwrap_or(p) == want
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_prefix(root: &Path) -> PathBuf {
        let prefix = root.join("pfx");
        fs::create_dir_all(prefix.join("drive_c/windows")).unwrap();
        fs::write(
            prefix.join(REG_FILE),
            "WINE REGISTRY Version 2\n;; header\n\n[Software\\\\Other] 1\n\"A\"=\"b\"\n\n",
        )
        .unwrap();
        prefix
    }

    fn fake_artifacts(root: &Path) -> Artifacts {
        let src = root.join("artifacts");
        fs::create_dir_all(&src).unwrap();
        let mk = |n: &str| {
            let p = src.join(n);
            fs::write(&p, format!("bin {n}")).unwrap();
            p
        };
        Artifacts {
            npclient64: mk("NPClient64.dll"),
            npclient32: mk("NPClient.dll"),
            freetrack64: mk("FreeTrackClient64.dll"),
            freetrack32: mk("FreeTrackClient.dll"),
            ft_bridge: mk("rustytrack-ft-bridge.exe"),
        }
    }

    #[test]
    fn shm_path_conversion() {
        assert_eq!(
            shm_windows_path(Path::new("/home/u/.local/state/rustytrack/pose.shm")).unwrap(),
            "Z:\\home\\u\\.local\\state\\rustytrack\\pose.shm"
        );
        assert!(shm_windows_path(Path::new("relative/pose.shm")).is_err());
    }

    #[test]
    fn install_then_uninstall_restores_registry_and_removes_files() {
        let dir = tempfile::tempdir().unwrap();
        let prefix = fake_prefix(dir.path());
        let original = fs::read(prefix.join(REG_FILE)).unwrap();
        let art = fake_artifacts(dir.path());
        let shm = Path::new("/home/u/.local/state/rustytrack/pose.shm");

        let target = install_into_prefix_forced(&prefix, &art, shm, true).unwrap();
        assert_eq!(target, prefix.join("drive_c/Program Files/rustytrack"));
        for name in [
            "NPClient64.dll",
            "NPClient.dll",
            "FreeTrackClient64.dll",
            "FreeTrackClient.dll",
            BRIDGE_EXE_NAME,
            SHM_FILE_NAME,
        ] {
            assert!(target.join(name).is_file(), "{name} missing");
        }
        assert_eq!(
            fs::read_to_string(target.join(SHM_FILE_NAME)).unwrap(),
            "Z:\\home\\u\\.local\\state\\rustytrack\\pose.shm\n"
        );

        let reg_text = fs::read_to_string(prefix.join(REG_FILE)).unwrap();
        assert_eq!(
            reg::get_string(&reg_text, NPCLIENT_KEY, "Path").as_deref(),
            Some(WINDOWS_DIR)
        );
        assert_eq!(
            reg::get_string(&reg_text, FREETRACK_KEY, "Path").as_deref(),
            Some(WINDOWS_DIR)
        );
        assert!(reg_text.contains("[Software\\\\Other] 1\n\"A\"=\"b\"\n"));
        assert_eq!(fs::read(prefix.join(REG_BACKUP)).unwrap(), original);

        let after_first = fs::read(prefix.join(REG_FILE)).unwrap();
        install_into_prefix_forced(&prefix, &art, shm, true).unwrap();
        assert_eq!(fs::read(prefix.join(REG_FILE)).unwrap(), after_first);
        assert_eq!(fs::read(prefix.join(REG_BACKUP)).unwrap(), original);

        uninstall_from_prefix_forced(&prefix, true).unwrap();
        assert_eq!(fs::read(prefix.join(REG_FILE)).unwrap(), original);
        assert!(!target.exists());
    }

    #[test]
    fn uninstall_leaves_foreign_path_values_alone() {
        let dir = tempfile::tempdir().unwrap();
        let prefix = fake_prefix(dir.path());
        let foreign =
            "[Software\\\\Freetrack\\\\FreeTrackClient] 3\n\"Path\"=\"C:\\\\opentrack\\\\\"\n\n";
        let text = fs::read_to_string(prefix.join(REG_FILE)).unwrap() + foreign;
        fs::write(prefix.join(REG_FILE), &text).unwrap();
        uninstall_from_prefix_forced(&prefix, true).unwrap();
        assert_eq!(fs::read_to_string(prefix.join(REG_FILE)).unwrap(), text);
    }

    #[test]
    fn rejects_non_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let art = fake_artifacts(dir.path());
        let err = install_into_prefix_forced(dir.path(), &art, Path::new("/x/pose.shm"), true);
        assert!(matches!(err, Err(Error::Config(_))));
    }

    #[test]
    fn environ_matching() {
        let dir = tempfile::tempdir().unwrap();
        let pfx = dir.path().join("pfx");
        fs::create_dir_all(&pfx).unwrap();
        let env = format!("HOME=/h\0WINEPREFIX={}\0X=1\0", pfx.display());
        assert!(environ_has_prefix(env.as_bytes(), &pfx));
        assert!(!environ_has_prefix(b"WINEPREFIX=/nope\0", &pfx));
        assert!(!environ_has_prefix(b"HOME=/h\0", &pfx));
    }
}

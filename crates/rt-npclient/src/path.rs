//! Locating the pose file from inside a game process.

use std::path::Path;

/// Environment variable naming the pose file.
pub const ENV_VAR: &str = "RUSTYTRACK_SHM";
/// File next to the DLL (or bridge exe) containing the pose file path.
pub const CONFIG_FILE: &str = "rustytrack-shm.txt";

/// Convert an absolute Unix path to Wine's `Z:` drive; other paths are
/// returned unchanged.
pub fn to_windows(path: &str) -> String {
    if path.starts_with('/') {
        format!("Z:{}", path.replace('/', "\\"))
    } else {
        path.to_owned()
    }
}

fn clean(text: &str) -> Option<String> {
    let line = text.trim_start_matches('\u{feff}').lines().next()?.trim();
    (!line.is_empty()).then(|| to_windows(line))
}

/// Pick the pose file path: environment, then the config file in `module_dir`,
/// then `%LOCALAPPDATA%\rustytrack\pose.shm`.
pub fn resolve(
    env: Option<&str>,
    module_dir: Option<&Path>,
    local_app_data: Option<&str>,
) -> Option<String> {
    env.and_then(clean)
        .or_else(|| {
            let text = std::fs::read_to_string(module_dir?.join(CONFIG_FILE)).ok()?;
            clean(&text)
        })
        .or_else(|| {
            let base = local_app_data?.trim_end_matches('\\');
            Some(format!("{base}\\rustytrack\\{}", rt_shm::FILE_NAME))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_paths_use_z_drive() {
        assert_eq!(to_windows("/home/x/pose.shm"), r"Z:\home\x\pose.shm");
        assert_eq!(to_windows(r"C:\a\pose.shm"), r"C:\a\pose.shm");
    }

    #[test]
    fn precedence() {
        let dir = tempfile::tempdir().unwrap();
        let lad = Some(r"C:\Users\x\AppData\Local");
        assert_eq!(
            resolve(None, Some(dir.path()), lad).unwrap(),
            r"C:\Users\x\AppData\Local\rustytrack\pose.shm"
        );
        std::fs::write(dir.path().join(CONFIG_FILE), "\u{feff}D:\\p.shm\r\n").unwrap();
        assert_eq!(resolve(None, Some(dir.path()), lad).unwrap(), r"D:\p.shm");
        assert_eq!(
            resolve(Some("/tmp/p"), Some(dir.path()), lad).unwrap(),
            r"Z:\tmp\p"
        );
        assert_eq!(
            resolve(Some(" "), Some(dir.path()), None).unwrap(),
            r"D:\p.shm"
        );
        assert_eq!(resolve(None, None, None), None);
    }
}

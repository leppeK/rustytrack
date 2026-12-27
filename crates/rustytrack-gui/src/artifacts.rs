//! Locates the built game bridge files.

use std::path::PathBuf;

use rt_install::Artifacts;

const BRIDGE_FILES: [&str; 5] = [
    "NPClient64.dll",
    "NPClient.dll",
    "FreeTrackClient64.dll",
    "FreeTrackClient.dll",
    "rustytrack-ft-bridge.exe",
];

/// The installed shim name first, then cargo's output name.
const LINUXTRACK_NAMES: [&str; 2] = ["liblinuxtrack.so.0", "liblinuxtrack.so"];

pub fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(PathBuf::from))
    {
        dirs.push(dir.clone());
        dirs.push(dir.join("bridges"));
        // target/release/rustytrack-gui -> target/win/dist
        dirs.extend(dir.parent().map(|t| t.join("win/dist")));
    }
    for t in ["target/release", "target/debug", "target/win/dist"] {
        dirs.push(PathBuf::from(t));
    }
    if let Ok(data) = rt_platform::data_dir() {
        dirs.push(data.join("bridges"));
    }
    dirs
}

fn find(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// The Wine bridge files, or the names of the missing ones.
pub fn bridge(dirs: &[PathBuf]) -> Result<Artifacts, Vec<&'static str>> {
    let found = BRIDGE_FILES.map(|n| find(dirs, n));
    match found {
        [Some(a), Some(b), Some(c), Some(d), Some(e)] => Ok(Artifacts {
            npclient64: a,
            npclient32: b,
            freetrack64: c,
            freetrack32: d,
            ft_bridge: e,
        }),
        found => Err(BRIDGE_FILES
            .iter()
            .zip(found)
            .filter_map(|(n, f)| f.is_none().then_some(*n))
            .collect()),
    }
}

pub fn linuxtrack(dirs: &[PathBuf]) -> Option<PathBuf> {
    LINUXTRACK_NAMES.iter().find_map(|n| find(dirs, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_missing_then_finds_all() {
        let dir = std::env::temp_dir().join(format!("rt-gui-art-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dirs = [dir.clone()];
        std::fs::write(dir.join(BRIDGE_FILES[0]), "").unwrap();
        assert_eq!(bridge(&dirs).unwrap_err(), BRIDGE_FILES[1..]);
        for f in BRIDGE_FILES {
            std::fs::write(dir.join(f), "").unwrap();
        }
        assert!(bridge(&dirs).is_ok());
        assert_eq!(linuxtrack(&dirs), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}

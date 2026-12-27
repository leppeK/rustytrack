//! Steam launch-option strings. These are returned, never written: Steam
//! rewrites `localconfig.vdf` on exit, so the user pastes the string into
//! Properties → Launch Options.

use std::path::Path;

use crate::prefix::BRIDGE_EXE_NAME;
use crate::prefix::install_dir;

/// Single-quotes a string for POSIX `sh`.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Launch option for a Steam Proton game using the FreeTrack/NPClient bridge.
///
/// Steam substitutes `%command%` with `"<proton>" waitforexitandrun ...`. The
/// wrapper takes the Proton script path from `$1`, finds Proton's `wine`
/// (`files/bin/wine`, or `dist/bin/wine` on older Proton), starts the bridge
/// exe in the same prefix in the background, and then `exec`s the game
/// command. The bridge uses the game's wineserver and exits with it.
pub fn proton_bridge(prefix: &Path) -> String {
    let exe = install_dir(prefix).join(BRIDGE_EXE_NAME);
    let script = format!(
        "P=\"$1\"; D=\"$(dirname \"$P\")\"; W=\"$D/files/bin/wine\"; \
         [ -x \"$W\" ] || W=\"$D/dist/bin/wine\"; \
         WINEPREFIX={} \"$W\" {} >/dev/null 2>&1 & exec \"$@\"",
        sh_quote(&prefix.display().to_string()),
        sh_quote(&exe.display().to_string()),
    );
    format!("sh -c {} rustytrack %command%", sh_quote(&script))
}

/// Launch option for native Linux War Thunder (or any linuxtrack client):
/// points the loader at the shim first.
pub fn native_linuxtrack(library: &Path) -> String {
    format!(
        "LINUXTRACK_LIBS={} %command%",
        sh_quote(&library.display().to_string())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("a b"), "'a b'");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn proton_option_points_at_prefix_and_exe() {
        let opt = proton_bridge(Path::new("/games/pfx"));
        assert!(opt.starts_with("sh -c '"));
        assert!(opt.ends_with("' rustytrack %command%"));
        assert!(opt.contains("WINEPREFIX="));
        assert!(
            opt.contains("/games/pfx/drive_c/Program Files/rustytrack/rustytrack-ft-bridge.exe")
        );
        assert!(opt.contains("exec \"$@\""));
    }

    #[test]
    fn native_option() {
        assert_eq!(
            native_linuxtrack(Path::new(
                "/home/u/.local/lib/rustytrack/liblinuxtrack.so.0"
            )),
            "LINUXTRACK_LIBS='/home/u/.local/lib/rustytrack/liblinuxtrack.so.0' %command%"
        );
    }
}

//! Discovers games and installs rustytrack's game bridges.
//!
//! - [`discover`] / [`discover_default`]: Steam (incl. Flatpak, all libraries),
//!   Lutris YAML, Heroic, and native Linux War Thunder.
//! - [`install_into_prefix`] / [`uninstall_from_prefix`]: NPClient and FreeTrack
//!   DLLs plus the bridge exe in a Wine/Proton prefix, with `user.reg` edits.
//! - [`native::install_native_linuxtrack`]: liblinuxtrack shim for native Linux games.
//! - [`launch`]: Steam launch-option strings (returned, never written).

pub mod discover;
pub mod launch;
pub mod native;
pub mod prefix;
pub mod reg;
pub mod vdf;

use std::path::PathBuf;

pub use discover::{discover, discover_default};
pub use prefix::{
    Artifacts, install_into_prefix, install_into_prefix_forced, uninstall_from_prefix,
    uninstall_from_prefix_forced,
};

/// Where a game was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Steam { appid: u32 },
    Lutris,
    Heroic,
    Native,
}

/// Runtime of the game: Wine/Proton (has a prefix) or native Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Proton,
    Native,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    pub name: String,
    pub source: Source,
    /// Wine prefix (`.../pfx`), if the game runs under Wine.
    pub prefix: Option<PathBuf>,
    /// Game files, if known.
    pub install_dir: Option<PathBuf>,
    pub kind: Kind,
}

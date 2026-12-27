//! The profile being edited, its dirty state, and profile files.

use std::path::{Path, PathBuf};

use rt_core::{Error, Result};
use rt_pipeline::Profile;

pub struct Document {
    /// `None` until the profile has been saved under a name.
    pub name: Option<String>,
    pub profile: Profile,
    saved: Profile,
}

impl Document {
    pub fn new() -> Self {
        Self {
            name: None,
            profile: Profile::default(),
            saved: Profile::default(),
        }
    }

    pub fn dirty(&self) -> bool {
        self.profile != self.saved
    }

    pub fn load(&mut self, dir: &Path, name: &str) -> Result<()> {
        self.profile = Profile::load(&path(dir, name)?)?;
        self.saved = self.profile.clone();
        self.name = Some(name.to_owned());
        Ok(())
    }

    pub fn save_as(&mut self, dir: &Path, name: &str) -> Result<()> {
        self.profile.save(&path(dir, name)?)?;
        self.saved = self.profile.clone();
        self.name = Some(name.to_owned());
        Ok(())
    }

    /// Deletes the current profile's file and starts over with defaults.
    pub fn delete(&mut self, dir: &Path) -> Result<()> {
        if let Some(name) = &self.name {
            std::fs::remove_file(path(dir, name)?)?;
        }
        *self = Self::new();
        Ok(())
    }
}

/// Whether applying `current` to a pipeline started with `running` needs a
/// restart. Filter and mapping are applied live.
pub fn needs_restart(running: &Profile, current: &Profile) -> bool {
    running.input != current.input || running.outputs != current.outputs
}

fn path(dir: &Path, name: &str) -> Result<PathBuf> {
    if name.trim().is_empty() || name.starts_with('.') || name.contains(['/', '\\']) {
        return Err(Error::Config(format!("invalid profile name {name:?}")));
    }
    Ok(dir.join(format!("{name}.toml")))
}

pub fn list(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .filter_map(|p| Some(p.file_stem()?.to_str()?.to_owned()))
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use rt_pipeline::profile::OutputConfig;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rt-gui-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn dirty_tracks_edits_and_reverts() {
        let mut doc = Document::new();
        assert!(!doc.dirty());
        doc.profile.mapping.yaw.invert = true;
        assert!(doc.dirty());
        doc.profile.mapping.yaw.invert = false;
        assert!(!doc.dirty());
    }

    #[test]
    fn save_load_delete() {
        let dir = temp_dir("doc");
        let mut doc = Document::new();
        doc.profile.mapping.relative_translation = true;
        doc.save_as(&dir, "wt").unwrap();
        assert!(!doc.dirty());
        assert_eq!(list(&dir), ["wt"]);
        let mut other = Document::new();
        other.load(&dir, "wt").unwrap();
        assert_eq!(other.profile, doc.profile);
        other.delete(&dir).unwrap();
        assert!(list(&dir).is_empty() && other.name.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_bad_names() {
        let mut doc = Document::new();
        for name in ["", " ", "../x", ".hidden", "a/b"] {
            assert!(doc.save_as(Path::new("/nonexistent"), name).is_err());
        }
    }

    #[test]
    fn restart_only_for_input_and_outputs() {
        let a = Profile::default();
        let mut b = a.clone();
        b.mapping.pitch.invert = true;
        assert!(!needs_restart(&a, &b));
        b.outputs.push(OutputConfig::Joystick(Default::default()));
        assert!(needs_restart(&a, &b));
    }
}

//! The profile being edited, its dirty state, and profile files.

use std::path::{Path, PathBuf};

use rt_camera::types::cid;
use rt_core::{Error, Result};
use rt_pipeline::profile::InputConfig;
use rt_pipeline::{ExposureMode, Profile, SourceCommand};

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
/// restart. Filter, mapping, hotkeys and camera and tracker settings are
/// applied live.
pub fn needs_restart(running: &Profile, current: &Profile) -> bool {
    fixed_input(&running.input) != fixed_input(&current.input) || running.outputs != current.outputs
}

/// The parts of the input that only take effect when it is opened.
fn fixed_input(input: &InputConfig) -> InputConfig {
    let mut input = input.clone();
    if let InputConfig::Point {
        camera,
        tracker,
        model,
    } = &mut input
    {
        let default = rt_camera::CameraConfig::default();
        camera.exposure = default.exposure;
        camera.gain = default.gain;
        camera.auto_exposure = default.auto_exposure;
        camera.dynamic_framerate = default.dynamic_framerate;
        *tracker = Default::default();
        *model = Default::default();
    }
    input
}

/// The commands that bring a running input up to date with `current`, updating
/// `applied` to match. Changes that need a restart are left alone.
pub fn live_changes(applied: &mut InputConfig, current: &InputConfig) -> Vec<SourceCommand> {
    let mut out = Vec::new();
    let (
        InputConfig::Point {
            camera: a,
            tracker: at,
            model: am,
        },
        InputConfig::Point {
            camera: c,
            tracker: ct,
            model: cm,
        },
    ) = (applied, current)
    else {
        return out;
    };
    // The tracker settings go first: the exposure mode has the last word.
    let exposure_changed = (a.auto_exposure, a.exposure, at.auto_exposure)
        != (c.auto_exposure, c.exposure, ct.auto_exposure);
    if at != ct {
        *at = ct.clone();
        out.push(SourceCommand::SetTrackerConfig(ct.clone()));
    }
    if exposure_changed {
        (a.auto_exposure, a.exposure) = (c.auto_exposure, c.exposure);
        let mode = if c.auto_exposure {
            Some(ExposureMode::Camera)
        } else if let Some(value) = c.exposure {
            Some(ExposureMode::Manual(value))
        } else {
            ct.auto_exposure.then_some(ExposureMode::Led)
        };
        out.push(mode.map_or(
            // Hold the current value: just make sure the camera is manual.
            SourceCommand::SetCameraControl {
                id: cid::EXPOSURE_AUTO,
                value: 1,
            },
            SourceCommand::SetExposure,
        ));
    }
    // Unsetting a control leaves the camera at its current value.
    if a.gain != c.gain {
        a.gain = c.gain;
        out.extend(c.gain.map(|v| SourceCommand::SetCameraControl {
            id: cid::GAIN,
            value: v.into(),
        }));
    }
    if a.dynamic_framerate != c.dynamic_framerate {
        a.dynamic_framerate = c.dynamic_framerate;
        out.extend(
            c.dynamic_framerate
                .map(|on| SourceCommand::SetCameraControl {
                    id: cid::EXPOSURE_AUTO_PRIORITY,
                    value: on.into(),
                }),
        );
    }
    if am != cm {
        *am = cm.clone();
        out.push(SourceCommand::SetModel(cm.clone()));
    }
    out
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
    fn exposure_and_tracker_edits_are_live() {
        let a = Profile::default();
        let mut b = a.clone();
        let InputConfig::Point {
            camera, tracker, ..
        } = &mut b.input
        else {
            panic!()
        };
        camera.exposure = Some(200);
        tracker.blob.threshold = 90;
        assert!(!needs_restart(&a, &b));
        let mut applied = a.input.clone();
        let commands = live_changes(&mut applied, &b.input);
        assert!(matches!(
            commands[..],
            [
                SourceCommand::SetTrackerConfig(_),
                SourceCommand::SetExposure(ExposureMode::Manual(200))
            ]
        ));
        assert_eq!(applied, b.input);
        assert!(live_changes(&mut applied, &b.input).is_empty());
        assert_eq!(
            live_changes(&mut applied, &a.input)[1],
            SourceCommand::SetExposure(ExposureMode::Led)
        );

        let InputConfig::Point { camera, .. } = &mut b.input else {
            panic!()
        };
        camera.fps = 60;
        assert!(needs_restart(&a, &b));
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

//! Profiles: one TOML file describing a complete tracking setup.

use std::path::Path;

use rt_camera::CameraConfig;
use rt_core::{Error, Output, PoseSource, Result};
use rt_filter::FilterConfig;
use rt_mapping::MappingConfig;
use rt_output_joystick::JoystickConfig;
use rt_point::PointModel;
use rt_tracker_pt::{PointTrackerConfig, PreviewHandle};
use rt_udp::{UdpInputConfig, UdpOutputConfig};
use serde::{Deserialize, Serialize};

use crate::ShmOutput;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub input: InputConfig,
    pub filter: FilterConfig,
    pub mapping: MappingConfig,
    pub outputs: Vec<OutputConfig>,
    /// Global key / joystick-button bindings.
    pub hotkeys: Vec<rt_hotkeys::Binding>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            input: InputConfig::default(),
            filter: FilterConfig::Accela(Default::default()),
            mapping: MappingConfig::default(),
            outputs: vec![OutputConfig::Shm { path: None }],
            hotkeys: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputConfig {
    /// IR point tracking with a UVC/V4L2 camera.
    Point {
        #[serde(default)]
        camera: CameraConfig,
        #[serde(default)]
        tracker: PointTrackerConfig,
        #[serde(default)]
        model: ModelConfig,
    },
    /// opentrack-compatible UDP (phone apps, other trackers).
    Udp(UdpInputConfig),
}

impl Default for InputConfig {
    fn default() -> Self {
        InputConfig::Point {
            camera: CameraConfig::default(),
            tracker: PointTrackerConfig::default(),
            model: ModelConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelConfig {
    pub kind: ModelKind,
    /// Pivot offset from the reference LED to the head centre, cm.
    pub head_offset: [f64; 3],
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            kind: ModelKind::Delanclip,
            head_offset: [0.0; 3],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModelKind {
    Delanclip,
    Trackclip,
    /// Custom clip, cm (opentrack "Clip" parameters).
    Clip {
        top_y: f64,
        top_z: f64,
        bottom_y: f64,
        bottom_z: f64,
    },
    /// Custom cap, cm (opentrack "Cap" parameters).
    Cap {
        x: f64,
        y: f64,
        z: f64,
    },
}

impl ModelConfig {
    pub fn build(&self) -> PointModel {
        let mut m = match self.kind {
            ModelKind::Delanclip => PointModel::delanclip(),
            ModelKind::Trackclip => PointModel::trackclip(),
            ModelKind::Clip {
                top_y,
                top_z,
                bottom_y,
                bottom_z,
            } => PointModel::clip(top_y, top_z, bottom_y, bottom_z),
            ModelKind::Cap { x, y, z } => PointModel::cap(x, y, z),
        };
        m.head_offset = self.head_offset;
        m
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OutputConfig {
    /// Shared pose file read by the linuxtrack shim and NPClient/FreeTrack DLLs.
    Shm {
        path: Option<std::path::PathBuf>,
    },
    Udp(UdpOutputConfig),
    Joystick(JoystickConfig),
}

impl Profile {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)?;
        toml::from_str(&text).map_err(|e| Error::Config(format!("{}: {e}", path.display())))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| Error::Config(e.to_string()))?;
        std::fs::write(path, text)?;
        Ok(())
    }

    pub fn build_input(&self) -> Result<Box<dyn PoseSource>> {
        Ok(self.build_input_with_preview()?.0)
    }

    /// [`Profile::build_input`], plus the camera preview if the input has one.
    pub fn build_input_with_preview(&self) -> Result<(Box<dyn PoseSource>, Option<PreviewHandle>)> {
        Ok(match &self.input {
            InputConfig::Point {
                camera,
                tracker,
                model,
            } => {
                let cam = rt_camera::Camera::open(camera)?;
                let tracker =
                    rt_tracker_pt::PointTracker::new(Box::new(cam), model.build(), tracker.clone());
                let preview = tracker.preview();
                (Box::new(tracker), Some(preview))
            }
            InputConfig::Udp(c) => (Box::new(rt_udp::UdpInput::bind(c.clone())?), None),
        })
    }

    /// Builds all outputs; failing outputs are logged and skipped.
    pub fn build_outputs(&self) -> Vec<Box<dyn Output>> {
        self.build_outputs_reported().0
    }

    /// [`Profile::build_outputs`], plus one message per skipped output.
    pub fn build_outputs_reported(&self) -> (Vec<Box<dyn Output>>, Vec<String>) {
        let mut failures = Vec::new();
        let outputs = self
            .outputs
            .iter()
            .filter_map(|o| match build_output(o) {
                Ok(out) => Some(out),
                Err(e) => {
                    log::warn!("output {o:?} disabled: {e}");
                    let kind = match o {
                        OutputConfig::Shm { .. } => "shared memory",
                        OutputConfig::Udp(_) => "UDP",
                        OutputConfig::Joystick(_) => "joystick",
                    };
                    failures.push(format!("{kind} output disabled: {e}"));
                    None
                }
            })
            .collect();
        (outputs, failures)
    }
}

fn build_output(o: &OutputConfig) -> Result<Box<dyn Output>> {
    Ok(match o {
        OutputConfig::Shm { path } => {
            let path = match path {
                Some(p) => p.clone(),
                None => rt_shm::default_path()?,
            };
            Box::new(ShmOutput::create(&path)?)
        }
        OutputConfig::Udp(c) => Box::new(rt_udp::UdpOutput::new(c.clone())?),
        OutputConfig::Joystick(c) => Box::new(rt_output_joystick::JoystickOutput::new(*c)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_roundtrips_through_toml() {
        let p = Profile::default();
        let text = toml::to_string_pretty(&p).unwrap();
        assert_eq!(toml::from_str::<Profile>(&text).unwrap(), p);
    }

    #[test]
    fn minimal_profile_parses() {
        let p: Profile = toml::from_str(
            r#"
            [input]
            type = "point"
            camera = { device = "/dev/video2", fps = 75 }
            model = { kind = { type = "cap", x = 4.0, y = 6.0, z = 10.0 } }

            [filter]
            type = "one_euro"

            [[outputs]]
            type = "udp"
            address = "127.0.0.1:5555"

            [[outputs]]
            type = "shm"

            [[hotkeys]]
            action = "center"
            trigger = { type = "key", key = "ctrl+KEY_HOME" }

            [[hotkeys]]
            action = "zero_hold"
            trigger = { type = "joy_button", device = "Throttle", button = "BTN_TRIGGER_HAPPY5" }
            "#,
        )
        .unwrap();
        assert_eq!(p.outputs.len(), 2);
        assert_eq!(p.hotkeys.len(), 2);
        let InputConfig::Point { camera, model, .. } = &p.input else {
            panic!()
        };
        assert_eq!(camera.fps, 75);
        assert_eq!(model.build().kind, rt_point::ModelKind::Cap);
    }
}

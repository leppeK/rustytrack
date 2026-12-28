//! Window and view preferences, kept in `ui.toml` next to the profiles.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const DEFAULT_SIZE: [f32; 2] = [1200.0, 800.0];
pub const MIN_SIZE: [f32; 2] = [960.0, 640.0];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub light: bool,
    pub page: String,
    pub size: [f32; 2],
    /// Not available on every platform (Wayland).
    pub position: Option<[f32; 2]>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            light: false,
            page: String::new(),
            size: DEFAULT_SIZE,
            position: None,
        }
    }
}

impl Prefs {
    /// Keeps a damaged or hand-edited file from producing an unusable window.
    fn sanitized(mut self) -> Self {
        for (v, (min, default)) in self
            .size
            .iter_mut()
            .zip(MIN_SIZE.into_iter().zip(DEFAULT_SIZE))
        {
            *v = if v.is_finite() {
                v.clamp(min, 10_000.0)
            } else {
                default
            };
        }
        self.position = self.position.filter(|p| p.iter().all(|v| v.is_finite()));
        self
    }

    fn parse(text: &str) -> Self {
        toml::from_str::<Self>(text).unwrap_or_default().sanitized()
    }

    pub fn load() -> Self {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map_or_else(Self::default, |t| Self::parse(&t))
    }

    pub fn save(&self) {
        let Some(path) = path() else { return };
        let result = toml::to_string(self)
            .map_err(std::io::Error::other)
            .and_then(|text| {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&path, text)
            });
        if let Err(e) = result {
            log::warn!("cannot save {}: {e}", path.display());
        }
    }
}

fn path() -> Option<PathBuf> {
    Some(rt_platform::config_dir().ok()?.join("ui.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_sanitize() {
        let p = Prefs {
            light: true,
            page: "games".into(),
            size: [1000.0, 700.0],
            position: Some([10.0, 20.0]),
        };
        assert_eq!(Prefs::parse(&toml::to_string(&p).unwrap()), p);
        assert_eq!(Prefs::parse("size = [1.0, nan]").size, [960.0, 800.0]);
        assert_eq!(Prefs::parse("garbage ["), Prefs::default());
    }
}

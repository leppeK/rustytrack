use crate::curve::Curve;
use rt_core::Axis;
use serde::{Deserialize, Serialize};

/// Mapping for one axis. Pipeline: invert, curve, offset, limit. A disabled
/// axis outputs zero.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AxisConfig {
    pub enabled: bool,
    pub invert: bool,
    /// Response for positive input (and for negative input when `curve_neg` is unset).
    pub curve: Curve,
    /// Response for negative input, as a positive magnitude curve. The
    /// output is negated, so `[[0,0],[30,10]]` means -30 -> -10.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub curve_neg: Option<Curve>,
    /// Output is clamped to `[-limit, limit]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// Added to the output after the curve.
    pub offset: f64,
}

impl Default for AxisConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            invert: false,
            curve: Curve::default(),
            curve_neg: None,
            limit: None,
            offset: 0.0,
        }
    }
}

/// Mapping for all six axes plus the translation mode.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MappingConfig {
    pub yaw: AxisConfig,
    pub pitch: AxisConfig,
    pub roll: AxisConfig,
    pub x: AxisConfig,
    pub y: AxisConfig,
    pub z: AxisConfig,
    /// Rotate centred translation into the head's yaw/pitch frame.
    pub relative_translation: bool,
}

impl MappingConfig {
    pub fn axis(&self, axis: Axis) -> &AxisConfig {
        match axis {
            Axis::Yaw => &self.yaw,
            Axis::Pitch => &self.pitch,
            Axis::Roll => &self.roll,
            Axis::X => &self.x,
            Axis::Y => &self.y,
            Axis::Z => &self.z,
        }
    }
}

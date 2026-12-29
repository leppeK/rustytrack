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

/// What happens to sideways (X) output when the output yaw looks backwards.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RearView {
    /// X is left as is.
    #[default]
    Off,
    /// X is inverted while the output yaw is beyond ±90°.
    Flip,
    /// X is scaled by cos(output yaw): unchanged ahead, zero at ±90°,
    /// inverted at ±180°. No jump when turning through 90°.
    Smooth,
}

impl RearView {
    /// Factor applied to X for an output yaw in degrees.
    pub fn factor(self, yaw_deg: f64) -> f64 {
        match self {
            RearView::Off => 1.0,
            RearView::Flip if yaw_deg.abs() > 90.0 => -1.0,
            RearView::Flip => 1.0,
            RearView::Smooth => yaw_deg.to_radians().cos(),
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
    /// Adjust sideways (X) output when the output yaw looks backwards, so
    /// leaning left still moves the view to your left (see [`RearView`]).
    pub rear_view_x: RearView,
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

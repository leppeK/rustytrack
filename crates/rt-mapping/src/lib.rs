//! Response mapping for rustytrack: centering, relative translation,
//! per-axis curves, inversion, offsets and limits.
//!
//! Conventions follow `rt_core`: rotations in degrees, translations in cm.
//! Head rotation is `R = Ry(-yaw) * Rx(pitch) * Rz(-roll)`, so positive yaw
//! turns right, positive pitch looks up and positive roll tilts right, with
//! +X right, +Y up and forward along -Z.

mod config;
mod curve;
mod mapper;

pub use config::{AxisConfig, MappingConfig, RearView};
pub use curve::{CompiledCurve, Curve};
pub use mapper::Mapper;

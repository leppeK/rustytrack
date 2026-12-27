//! IR blob detection and point-model definitions for the point tracker.
//!
//! - [`blob`]: single-pass run-length connected-component labelling over the
//!   luminance of a [`rt_core::Frame`] (Gray8 or YUYV).
//! - [`model`]: 3-point IR clip/cap geometry (opentrack-compatible), presets,
//!   and [`order_points`] to assign detected blobs to model points.
//!
//! Pixel coordinates: integer `(x, y)` is the pixel centre, origin top-left,
//! +y down. Model coordinates: cm, X image-right, Y up, Z out of the face
//! (see [`model`] for the exact frame).

pub mod blob;
pub mod model;
pub mod shape;

pub use blob::{BlobConfig, BlobDetector};
pub use model::{ModelKind, PointModel, order_points};
pub use shape::ShapeModel;

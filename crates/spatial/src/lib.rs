//! Deterministic operations on the spatial data contract (CFA4-SPATIAL-MOTION-INTELLIGENCE-001,
//! chapter 5.2). No file access, no model, no GPU: the same input always gives the same result.
//!
//! The results name what to keep; nothing here deletes a detection. See the crate README.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

pub mod depth;
mod events;
mod fit;
pub mod join;
pub mod lift;
pub mod motion;
pub mod ops;
mod path;
pub mod relations;

pub use events::scene_events;
pub use path::{Anchor, PathSample, TrackPath};

use cfa4_spatial_model::SpatialError;

pub(crate) fn invalid(at: impl Into<String>, why: &'static str) -> SpatialError {
    SpatialError::Invalid { at: at.into(), why }
}

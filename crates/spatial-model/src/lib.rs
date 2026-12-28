//! The CFA4 spatial data contract (CFA4-SPATIAL-MOTION-INTELLIGENCE-001, chapter 6).
//!
//! One [`SpatialDocument`] carries what an analysis found in one media stream: detections,
//! trajectories, motion segments, relations, events and an optional scene. It is plain data: no
//! file access, no GPU, no model, no project types. See the crate README for the rules.
//!
//! A document is hostile until it is checked (docs/rules/never-crash.md §0.4).
//! [`SpatialDocument::from_json`] and [`SpatialDocument::to_json`] always check; code that builds
//! a document by hand calls [`SpatialDocument::validate`].

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

mod check;
mod detection;
mod document;
mod frame;
mod motion;
mod reference;
mod scene;

pub use detection::{Detection, Keypoint};
pub use document::{Header, ModelInfo, Provenance, SpatialDocument};
pub use frame::{CoordinateFrame, FrameId, FrameKind, FrameRef, Geometry, Unit, Vec3};
pub use motion::{MotionKind, MotionSegment, MotionTrajectory, TrajectorySample};
pub use reference::{ArtifactKind, ArtifactRef, MaskRef, TrackKey};
pub use scene::{CameraLink, EventKind, RelationKind, SampleSource, SceneEvent, SceneObject, SpatialRelation, SpatialSample, SpatialScene};

/// The contract version this crate writes. A change of meaning needs a new number.
pub const SCHEMA_VERSION: u32 = 1;
/// Largest JSON document accepted, in bytes.
pub const MAX_JSON_BYTES: usize = 256 * 1024 * 1024;
/// Most entries of one list (detections, trajectories, events, …), and most samples in one track.
pub const MAX_ITEMS: usize = 1_000_000;
/// Most coordinate frames in one document.
pub const MAX_FRAMES: usize = 256;
/// Most points of one polygon.
pub const MAX_POLYGON_POINTS: usize = 4_096;
/// Most keypoints of one detection.
pub const MAX_KEYPOINTS: usize = 1_024;
/// Most tracks one event or scene object may name.
pub const MAX_SUBJECTS: usize = 256;
/// Longest text field in bytes.
pub const MAX_TEXT: usize = 256;
/// Longest image side in pixels.
pub const MAX_IMAGE_SIDE: u32 = 65_536;
/// Largest absolute value of a coordinate.
pub const MAX_COORDINATE: f64 = 1e12;

/// Why a value or a document was refused. `at` names the field, with list positions.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SpatialError {
    #[error("the document is larger than {MAX_JSON_BYTES} bytes")]
    TooLarge,
    #[error("the document is not valid: {0}")]
    Malformed(String),
    #[error("contract version {found} is not supported (this build reads version {SCHEMA_VERSION})")]
    UnsupportedVersion { found: u32 },
    #[error("{at}: {why}")]
    Invalid { at: String, why: &'static str },
}

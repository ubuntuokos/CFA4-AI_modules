//! Preparation and results of a 3D reconstruction (CFA4-SPATIAL-MOTION-INTELLIGENCE-001, chapters
//! 5.2, 6.4 and 7.3, step SMI-11).
//!
//! The crate reads a finished COLMAP dataset, checks and undistorts its images, writes the dataset
//! an engine is trained on, checks the splat file that comes back, and describes the result in
//! `recon-manifest.json`. It starts no process, uses no GPU and opens no network connection: the
//! engine, its sandbox and its adapter are SMI-12.
//!
//! Every file it reads is hostile (docs/rules/never-crash.md §0.4).

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

pub mod colmap;
pub mod manifest;
pub mod ply;
pub mod pose;
pub mod quality;
pub mod undistort;

use std::io;
use std::path::Path;

/// Why a file, a dataset or an image was refused.
#[derive(Debug, thiserror::Error)]
pub enum ReconError {
    #[error("{path}: {source}")]
    Io { path: String, source: io::Error },
    #[error("{at}: {why}")]
    Invalid { at: String, why: String },
}

impl ReconError {
    pub(crate) fn invalid(at: impl Into<String>, why: impl Into<String>) -> Self {
        Self::Invalid { at: at.into(), why: why.into() }
    }
    pub(crate) fn io(path: &Path) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Io { path: path.display().to_string(), source }
    }
}

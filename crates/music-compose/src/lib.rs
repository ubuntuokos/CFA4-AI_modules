// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 the CFA4 contributors

//! Music Studio core: the standalone music project and its portable `.cfamusic` package.
//!
//! MIDI, score, DSP, mixer and timeline belong to the CFA4-editor (ADR 0021). Here a MIDI file or a
//! score is only an asset of the project.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

mod model;
mod package;
mod wav;

pub use model::*;
pub use package::{EXTENSION, Limits, open, open_with, save, save_with};
pub use wav::{wav24_header, wav24_sample};

/// Why a project or a package was refused.
#[derive(Debug, thiserror::Error)]
pub enum MusicError {
    #[error("invalid music project: {0}")]
    Invalid(String),
    #[error("invalid .cfamusic package: {0}")]
    Package(String),
    #[error("limit exceeded: {0}")]
    Limit(&'static str),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! CFA4 AI-F3 core: English subtitle timing by CTC forced alignment.
//!
//! Plan: ADR-0008 F3 and `docs/ai/modellvalasztas-091.md` §3.3 and §4. The model
//! (`facebook/wav2vec2-base-960h`, downloaded by the user) and its ONNX worker are **not** here:
//! this crate takes the model's log-probability matrix (20 ms frames) and the text, and returns
//! timed words and subtitle lines. Everything is pure Rust, bounded and panic-free (R2.1, R2.4).
//!
//! Chain: [`normalize`] (text to model tokens) → [`ctc::align`] (Viterbi) → [`lines`] (words to
//! subtitle lines, low-confidence marks, no overlap) → [`timemap`] (source time to project time).
//! [`metrics`] computes the thresholds of the measurement plan.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

pub mod ctc;
pub mod lines;
pub mod metrics;
pub mod normalize;
pub mod timemap;
pub mod vocab;
pub mod window;

use cfa4_time::Tick;

/// Errors of the alignment chain. None of them is fatal for the caller.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum AlignError {
    #[error("the text has no word the model can align")]
    EmptyText,
    #[error("the emission matrix is malformed: {0}")]
    BadEmission(String),
    #[error("{tokens} tokens do not fit into {frames} frames")]
    TooShort { tokens: usize, frames: usize },
    #[error("alignment problem too large ({cells} cells, limit {limit}); align in segments")]
    TooLarge { cells: u64, limit: u64 },
    #[error("the vocabulary is unusable: {0}")]
    BadVocab(String),
    #[error("the clip cannot be mapped: {0}")]
    Unmappable(&'static str),
}

pub type Result<T> = std::result::Result<T, AlignError>;

/// Model frame stride: wav2vec2 gives one frame per 320 samples at 16 kHz (20 ms).
pub const SAMPLE_RATE: i64 = 16_000;
pub const FRAME_SAMPLES: i64 = 320;

/// Source-time start of model frame `frame` (relative to the start of the analysed audio).
pub fn frame_to_tick(frame: usize) -> Tick {
    Tick::from_units((frame as i64).saturating_mul(FRAME_SAMPLES), SAMPLE_RATE)
}

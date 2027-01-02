// SPDX-License-Identifier: GPL-3.0-or-later
// Rust port of FA3 `src/fa3_screenplay.py` (ubuntuokos/Final-Architecture-v3.0,
// commit 2476ee7d8844a4964fabbd4e565dabfcd4cb982e, Apache-2.0, Copyright István Horváth).
//! Screenplay document model and interchange (CFA4-CREATIVE-AI-WORKFLOW-001, 29.2, phase B).
//!
//! The canonical form is CFA4 JSON ([`json`]). [`fountain`] and [`fdx`] are deliberately bounded
//! subsets: whatever cannot be carried over is listed in a [`Receipt`], and the conversion fails
//! unless the caller allows the loss. Every export is read back and compared, so a silent change
//! of the script cannot pass. No model, network or database access.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing))]

pub mod development;
pub mod edit;
pub mod fdx;
pub mod filmdsl;
pub mod fountain;
pub mod index;
pub mod json;
mod model;
pub mod shots;
pub mod text;

pub use model::*;
pub use shots::{Frame, Framing, Movement, Shot};

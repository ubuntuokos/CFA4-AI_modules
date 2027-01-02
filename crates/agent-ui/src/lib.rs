//! CFA4 agent UI core (CFA4-AG-UI-INTEGRATION-001, phase F1).
//!
//! * [`agui`]: AG-UI 1.0 events, enforcement, chunk expansion, verification and
//!   the message / state reducer.
//! * [`a2ui`]: A2UI 1.0 `agent_to_renderer` messages into the CFA4 surface model.
//! * [`surface`] and [`catalog`]: the model the Qt6 renderer (F2) draws.
//! * [`action`]: what a person's interaction with a surface is allowed to do (F3).
//!
//! The crate does no I/O. Every input is untrusted: sizes, depth and counts are
//! bounded ([`Limits`]), and nothing here executes an agent's text.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing))]

pub mod a2ui;
pub mod action;
pub mod agui;
pub mod bridge;
pub mod catalog;
mod error;
pub mod patch;
pub mod shape;
pub mod surface;

pub use error::{ProtocolError, Warning};

/// Bounds on untrusted input (plan section 5.1; adjustable after measurement).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// One wire message or event, in bytes.
    pub message_bytes: usize,
    /// Components in one surface.
    pub components: usize,
    /// Nesting depth of the component tree and of JSON documents.
    pub depth: usize,
    /// Surfaces open in one session.
    pub surfaces: usize,
    /// Component instances a surface may expand to (shared children multiply).
    pub expanded_components: u64,
    /// The data model of one surface, or the AG-UI shared state, in bytes.
    pub document_bytes: usize,
    /// Operations in one JSON Patch.
    pub patch_ops: usize,
    /// Messages a session keeps.
    pub messages: usize,
    /// Everything a session keeps (messages, activity, tool arguments), in bytes.
    pub session_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            message_bytes: 1 << 20,
            components: 2000,
            depth: 32,
            surfaces: 16,
            expanded_components: 10_000,
            document_bytes: 1 << 20,
            patch_ops: 1000,
            messages: 10_000,
            session_bytes: 32 << 20,
        }
    }
}

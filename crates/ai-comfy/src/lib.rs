//! Managed ComfyUI, gates CU-F1, CU-F2 and CU-F4 (`CFA4-COMFYUI-001`, ADR-0008 §11; layer L2, no UI, no FFI, no `unsafe`).
//!
//! CFA4 installs ComfyUI itself, into a directory the user chose, only after the user's one-time
//! approval, from a pinned release and with a SHA-256 check. This crate has **no network code**:
//! the download goes through the [`install::Source`] trait (the real source is wired in a later
//! gate; the tests use a fake one), so nothing can be fetched without an approval.
//!
//! Rules kept here:
//! - a pin names a tag and a commit, never `latest` or a branch ([`pin::Pin::validate`]);
//! - no approval for this exact pin, no source call ([`install::install`]);
//! - an approval is a human decision (R5.12): it can only be made from a [`approval::HumanGesture`],
//!   which the GUI's own user-gesture path creates; control channel, MCP and CLI never do;
//! - a failed or interrupted install leaves nothing half-placed, and an existing install is never overwritten.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod approval;
pub mod capability;
pub mod config;
pub mod error;
pub mod extract;
pub mod install;
pub mod nodes;
pub mod pin;
pub mod repair;
pub mod state;
pub mod supervise;
pub mod uv;
pub mod workflow;

pub use error::ComfyError;

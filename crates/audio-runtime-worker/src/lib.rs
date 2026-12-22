//! Isolated audio runtime worker (layer L4, ADR 0022).
//!
//! Persistent session, SHM PCM, deterministic cancel, mock backend for tests, optional
//! dynamic `libaudiocpp` load. No network, no model download, no bundled weights (R4.7).
//! `unsafe` lives only in [`sys`].

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

mod ffi;
mod mock;
mod native;
mod serve;
mod sys;

pub use serve::serve;
pub use sys::probe_library;

/// ABI packed version of the pinned v0.9.9 header (0.7.0).
pub const PINNED_ABI_PACKED: u32 = 7 << 8;

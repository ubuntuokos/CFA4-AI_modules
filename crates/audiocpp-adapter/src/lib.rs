//! CFA4 audio.cpp adapter (layer L3, AUDIO-LAYER F2, ADR 0022).
//!
//! Implements [`cfa4_ai_runtime_api::InferenceRuntime`] by talking to the isolated
//! `cfa4-audio-runtime-worker` process. This crate never loads `libaudiocpp`, never
//! downloads a model, and contains no `unsafe`.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

mod floor;
mod phase;
pub mod protocol;
mod runtime;
mod shm;
mod supervise;

pub use cfa4_runtime_supervisor::AiHardwareFloor;
pub use floor::{AI_RAM_FLOOR_BYTES, AI_VRAM_FLOOR_BYTES, HardwareSnapshot, admit_ai, admit_ai_with};
pub use phase::job_state_to_phase_name;
pub use protocol::{PROTOCOL, ToWorker, WorkerEvent};
pub use runtime::{AudioRuntime, AudioRuntimeConfig, WorkerBackend};
pub use shm::{PcmMeta, SHM_DIR, ShmError, read_pcm, shm_path, write_pcm};
pub use supervise::{record_provenance, start_supervised};

/// Pinned upstream commit of audio.cpp v0.9.9 (ADR 0022).
pub const AUDIOCPP_GIT_COMMIT: &str = "488cdc6f4b2e16ce01f000c5d93e717e70c0ff76";
/// ABI major the worker accepts.
pub const AUDIOCPP_ABI_MAJOR: u32 = 0;
/// Minimum ABI minor: the pinned v0.9.9 header is 0.7.0.
pub const AUDIOCPP_ABI_MINOR_MIN: u32 = 7;

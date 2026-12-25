//! CFA4 Training Core, gate TR-F1 (`https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-AI-MODEL-TRAINING-001.md`; layer L2, no UI, no
//! FFI, no network, no `unsafe`).
//!
//! The Rust side of local training: it owns state, supervision, checkpoints and shutdown; the
//! training itself is done by a separate worker process that speaks the line protocol of
//! [`protocol`]. This crate holds no model code and loads no weights; it never downloads anything.
//! Persistence in PostgreSQL (the `train` schema) is the job of `cfa4-ai-train-store`.
//!
//! Rules kept here:
//! - the worker is untrusted: bounded lines, refused unknown fields, plain file names only;
//! - a checkpoint is valid only after its safetensors header was checked, its SHA-256 recorded and
//!   its manifest committed ([`checkpoint`]); a resume verifies the SHA-256 again;
//! - pause is a checkpoint plus a stop, resume is a new run from that checkpoint;
//! - a worker failure stays in the worker process and ends only that run.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod checkpoint;
pub mod error;
pub mod protocol;
pub mod safetensors;
pub mod session;
pub mod supervisor;

pub use checkpoint::{Checkpoint, RunDir, sha256_file};
pub use error::TrainError;
pub use session::{Event, RunState, SessionConfig, TrainSession};
pub use supervisor::{Worker, WorkerCommand};

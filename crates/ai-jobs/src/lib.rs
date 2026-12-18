//! The execution layer of the AI region (CFA4-AI-JOBS-001; layer L2, no UI, no FFI, no `unsafe`).
//!
//! The crate gives what the AI region is missing: an agent role, the decision loop, per-step
//! approval, handoff and resumption (plan 0.7). It touches no database, no model file, no sandbox
//! and no inference engine: storage, approval and output budget are ports, and the engine binds
//! the real types (D-A, D-C, D-I).
//!
//! - **WP1: types and manifest.** [`AiJobSpec`] (the `ai.job` row, like `IndexJob`),
//!   [`AgentManifest`] with [`Limits`] and its validation against the tool catalog, [`AgentStage`]
//!   with numbered checkpoints, and [`Step`] (observation, model response, tool call and result).
//!   Every bad manifest, job or step is a typed error with a stable code ([`AiJobsError::code`]).
//! - **WP2 (here now): planning for the queue.** [`paths_from_manifest`] reads the validated
//!   execution paths from the worker manifest (v5 `paths`, v7 `validated.golden.worst`),
//!   [`plan_job`] hands the job and the paths to the `cfa4-tasks` planner, and [`Disposition`]
//!   maps its decision to the queue state (`running`, `waiting`, `blocked` with the reason) or to
//!   the approval ledger's `PENDING_REVIEW`.
//!
//! - **WP4 (here now): the tool host port.** [`ToolHost`] is the engine command registry behind a
//!   port; the engine binding lives in the AI repository's engine
//!   (`crates/engine/src/ai_tools.rs`).
//!
//! The crate depends only on AI-repository crates (`cfa4-ai-runtime-api`, `cfa4-tasks`): no
//! `CFA4-editor` crate, no `cfa4-ai-store` (D-I).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod agent;
pub mod error;
pub mod job;
pub mod plan;
pub mod step;
pub mod tool;

pub use agent::{AgentManifest, AgentStage, Limits, MANIFEST_VERSION, MAX_MANIFEST_BYTES, MAX_TOOLS};
pub use error::AiJobsError;
pub use job::{AiJobSpec, ID_PREFIX};
pub use plan::{APPROVAL_PENDING_REVIEW, Disposition, MAX_PATHS_MANIFEST_BYTES, paths_from_manifest, plan_job};
pub use step::{MAX_STEP_BYTES, Step, ToolCall, ToolResult};
pub use tool::ToolHost;

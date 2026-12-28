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
//! - **WP2: planning for the queue.** [`paths_from_manifest`] reads the validated
//!   execution paths from the worker manifest (v5 `paths`, v7 `validated.golden.worst`),
//!   [`plan_job`] hands the job and the paths to the `cfa4-tasks` planner, and [`Disposition`]
//!   maps its decision to the queue state (`running`, `waiting`, `blocked` with the reason) or to
//!   the approval ledger's `PENDING_REVIEW`.
//!
//! - **WP3: the decision loop.** [`run_job`] drives the model over
//!   `InferenceRuntime::submit`/`submit_stream`/`cancel_job` with the manifest's limits ([`AiJobsError`]
//!   codes `AIJOB_STEP_LIMIT`, `AIJOB_WALL_TIME`, `AIJOB_TOOL_BUDGET`, `AIJOB_OUTPUT_BUDGET`),
//!   calls tools through [`ToolHost`], and journals each finished step, its checkpoint (the step
//!   count) and its audit event ([`AuditChain`], `cfa4-audit`) through [`JobJournal`].
//! - **WP4: the tool host port.** [`ToolHost`] is the engine command registry behind a port; the
//!   engine binding lives in the AI repository's engine (`crates/engine/src/ai_tools.rs`).
//! - **WP5: step-level approval.** [`ApprovalPort`] carries the `cfa4-approval` states
//!   and the person's decision; the crate asks for `PENDING_REVIEW` and reads the decision, and
//!   has no way to write `APPROVED` ([`ApprovalStatus`], [`ApprovalDecision`], [`ApprovalRequest`],
//!   AC-15). A writing tool call runs only after `Approved`; rejection or expiry ends the run
//!   (`AIJOB_APPROVAL_REJECTED`, `AIJOB_APPROVAL_EXPIRED`), and the decision enters the audit
//!   chain.
//! - **WP6 (here now): handoff.** [`Handoff`] carries the state, the responsibility and the
//!   return of a one-level handoff (D3); [`handoff_run`] runs the first job, records it in the
//!   `run_history` port ([`RunRecord`], [`RunHistory`]), closes its audit chain with one
//!   `ai.job.handoff` event, then runs the second job from the handoff state and records that
//!   run too (AC-07). The WP7 adapter maps [`RunRecord`] to `TaskStore::record_run`.
//!
//! - **J9: the AI task plan.** [`AiPlan`] is the chain Analysis → Proposal → Preview → Apply with
//!   chunking and dependencies; [`run_plan`] walks it, one audit event per node, and the Apply
//!   checks the project version first and is one undoable step ([`ApplyPort`], AC-17…AC-19).
//!
//! - **CPU rule (MR-04, AC-08):** [`TaskClassPolicy`] holds the per-operation-class CPU flag
//!   (D4); a GPU-bound class queues or rejects without an eligible accelerator. The audio path
//!   keeps `allow_cpu_fallback: true` ([`audio_runtime_config`]).
//!
//! The crate depends only on AI-repository crates (`cfa4-ai-runtime-api`, `cfa4-tasks`,
//! `cfa4-audit`): no `CFA4-editor` crate, no `cfa4-ai-store` (D-I).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod agent;
pub mod approval;
pub mod audio;
pub mod audit;
pub mod cache;
pub mod chain;
pub mod class;
pub mod cpu_policy;
pub mod error;
pub mod handoff;
pub mod job;
pub mod plan;
pub mod prepare;
pub mod report;
pub mod resource;
pub mod run;
pub mod step;
pub mod store;
pub mod tool;

pub use agent::{AgentManifest, AgentStage, Limits, MANIFEST_VERSION, MAX_MANIFEST_BYTES, MAX_TOOLS};
pub use approval::{ApprovalDecision, ApprovalPort, ApprovalRequest, ApprovalStatus};
pub use audio::{
    AudioCapability, AudioJobProvenance, AudioJobRun, Caller, InMemoryProvenanceStore, ProvenanceStore, accept_license, audio_runtime_config, run_audio_job,
    run_audio_job_with_policy, start_model_download,
};
pub use audit::AuditChain;
pub use chain::{
    AiPlan, ApplyOutcome, ApplyPort, ChainStage, Chunk, MAX_ASSET_REF, MAX_CHUNKS, MAX_DEPENDENCIES, MAX_NODE_ID, MAX_PLAN_BYTES, MAX_PLAN_NODES, NodeExecutor,
    PlanNode, PlanOutcome, PlanRunInput, run_plan,
};
pub use class::{FailureKind, JobClass, JobPhase, JobProfile, PhaseLog};
pub use cpu_policy::{Admission, CpuDecision, CpuInference, OperationClass, TaskClassPolicy};
pub use error::AiJobsError;
pub use handoff::{Handoff, HandoffOutcome, HandoffRuns, MAX_HANDOFF_STATE_BYTES, RunHistory, RunRecord, handoff_run};
pub use job::{AiJobSpec, ID_PREFIX};
pub use plan::{APPROVAL_PENDING_REVIEW, Disposition, MAX_PATHS_MANIFEST_BYTES, paths_from_manifest, plan_job};
pub use run::{MAX_STREAM_TEXT_BYTES, RunInput, RunOutcome, run_job, run_job_with_policy};
pub use step::{MAX_STEP_BYTES, Step, ToolCall, ToolResult};
pub use store::{Checkpoint, JobJournal};
pub use tool::ToolHost;

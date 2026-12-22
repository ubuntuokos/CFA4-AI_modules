//! Workforce contracts for CFA4 orchestration (plan `CFA4-ORCHESTRATION-WORKFORCE-001` F1).
//!
//! Layer L2: immutable [`WorkPlan`] (`cfa4.work-plan/v1`), allowlisted [`Condition`]
//! operators, `boundary` / `human_gate` separation, the durable `WAITING` / resume
//! state machine, the secret-free [`WorkforceEventEnvelope`], and the TOML
//! [`WorkforceRoleManifest`] (`cfa4.workforce-role/v1`).
//!
//! This crate does **not** implement the Competency Router (F2), the Director
//! (F3) or the Media Production Director (F4). It does not depend on
//! `cfa4-ai-jobs`; agent manifests are referenced by id only. There is no
//! `ModelRouter` or `AgentExecutor` trait, no database, no UI and no HTTP/LLM
//! client.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

pub mod condition;
pub mod digest;
pub mod error;
pub mod event;
pub mod human;
pub mod limits;
pub mod registry;
pub mod retry;
pub mod scan;
pub mod state;
pub mod workplan;

pub use condition::{ALLOWED_OPERATORS, Condition};
pub use digest::{digest_of, idempotency_key, sha256_hex, verify_digest};
pub use error::WorkforceError;
pub use event::{EVENT_SCHEMA_ID, EVENT_VERSION, TraceRecord, WorkforceEventEnvelope};
pub use human::{ActorKind, FailurePolicy, HumanDecision, HumanDecisionKind, enforce_boundary, reject_non_human_approval, satisfy_human_gate};
pub use registry::{EvidenceState, Health, ROLE_KIND, ResourceProfile, WorkforceRoleManifest};
pub use retry::{OperationType, RetryRequest, RetryRule, admit_retry, retry_rule};
pub use state::{SubtaskState, WaitReason, WorkPlanInstance, WorkPlanState, WorkPlanStateKind};
pub use workplan::{
    ApprovalNeed, AssetRef, FrozenWorkPlan, NodeType, OutputContract, ResourceNeed, Subtask, WORKPLAN_KIND, WorkPlan, WorkPlanLimits, WorkPlanPolicy,
    WorkPlanRequest,
};

#[cfg(test)]
mod tests;

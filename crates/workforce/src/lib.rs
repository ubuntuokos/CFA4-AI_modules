//! Workforce contracts, Competency Router and Orchestration Director core
//! (plan `CFA4-ORCHESTRATION-WORKFORCE-001` F1–F3a).
//!
//! Layer L2: immutable [`WorkPlan`] (`cfa4.work-plan/v1`), allowlisted [`Condition`]
//! operators, `boundary` / `human_gate` separation, the durable `WAITING` / resume
//! state machine, the secret-free [`WorkforceEventEnvelope`], the TOML
//! [`WorkforceRoleManifest`] (`cfa4.workforce-role/v1`), the deterministic
//! [`CompetencyRouter`] with an explainable [`DecisionRecord`], and the F3a
//! [`OrchestrationDirector`] with pure delegation ports.
//!
//! This crate does **not** implement the Media Production Director (F4) or live
//! `cfa4-tasks` / `cfa4-ai-jobs` wiring (F3b). It does not depend on
//! `cfa4-ai-jobs`; agent manifests are referenced by id only. There is no
//! `ModelRouter` or `AgentExecutor` trait, no database, no UI and no HTTP/LLM
//! client. The router consumes authority snapshots; it does not call
//! `cfa4-tasks`, `cfa4-ai-model-registry` or `cfa4-route`.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

pub mod capability;
pub mod condition;
pub mod decision;
pub mod digest;
pub mod director;
pub mod error;
pub mod event;
pub mod human;
pub mod language;
pub mod limits;
pub mod mapping;
pub mod mock;
pub mod ports;
pub mod registry;
pub mod retry;
pub mod router;
pub mod run;
pub mod scan;
pub mod snapshot;
pub mod state;
pub mod validation;
pub mod workplan;

pub use capability::{CAPABILITY_MAP, canonical_capability_id, is_mapped_capability};
pub use condition::{ALLOWED_OPERATORS, Condition};
pub use decision::{
    AutoPolicyRule, DECISION_KIND, DecisionRecord, ExclusionRecord, FallbackTrace, HardFilterStage, ProposalDifference, RankedAlternative, RoutingMode,
    RoutingOutcome, SelectedRef, SkillBasis, SpecialistProposal, UserOverrideRecord, UserOverrideRequest,
};
pub use digest::{digest_of, idempotency_key, sha256_hex, verify_digest};
pub use director::{
    CompletionEvent, DOMAIN_CREATIVE, DelegationClass, DirectorBlocker, DirectorIntent, DirectorPlanBundle, DirectorRunState, DirectorRuntime,
    DirectorSnapshots, DirectorSummary, DispatchReport, KNOWN_DOMAINS, OrchestrationDirector, ResumeOutcome, StepBinding, TARGET_CREATIVE_ENGINE,
    TARGET_ENGINE_MANUAL, ValidationOutcome,
};
pub use error::WorkforceError;
pub use event::{EVENT_SCHEMA_ID, EVENT_VERSION, TraceRecord, WorkforceEventEnvelope};
pub use human::{ActorKind, FailurePolicy, HumanDecision, HumanDecisionKind, enforce_boundary, reject_non_human_approval, satisfy_human_gate};
pub use language::{SUPPORTED_LANGUAGES, is_supported_language};
pub use mapping::{TaskQueueState, subtask_state_for};
pub use mock::{MockAiJobDelegationPort, MockHumanApprovalPort, MockTaskDelegationPort};
pub use ports::{
    AiJobDelegationPort, DelegatedAiJobRequest, DelegatedTaskRequest, DelegationAck, DelegationStatus, DirectorPorts, HumanApprovalPort, HumanGateRequest,
    MAX_HANDOFF_DEPTH, TaskDelegationPort,
};
pub use registry::{EvidenceState, Health, ROLE_KIND, ResourceProfile, RoleSkill, WorkforceRegistry, WorkforceRoleManifest, is_full_sha256};
pub use retry::{OperationType, RetryRequest, RetryRule, admit_retry, retry_rule};
pub use router::{CompetencyRouter, POLICY_VERSION, RoutingPolicy, RoutingRequest, WEIGHT_LATENCY, WEIGHT_LOAD, WEIGHT_PERFORMANCE, WEIGHT_SUCCESS};
pub use run::{
    ChildRef, FailureClass, FallbackProfile, Hold, MAX_SUBWORKFLOW_DEPTH, RETRY_BASE_MS, RETRY_MAX_MS, RUN_PROFILE_KIND, RUN_STATE_SCHEMA, RetryAllowance,
    RunProfile, RunStateDocument, StartPolicy, StepProfile, retry_delay_ms,
};
pub use snapshot::{
    AdmissionDecision, ComputePath, ModelEligibility, PLATFORM_TARGET, PlatformSnapshot, QualityProfile, RoutingCandidate, RuntimeSnapshot, SecuritySnapshot,
    SkillProjection, SkillState, SoftMetrics,
};
pub use state::{SubtaskState, WaitReason, WorkPlanInstance, WorkPlanState, WorkPlanStateKind};
pub use validation::{
    Assessment, CheckType, Executor, ExecutorKind, MAX_CHECKS, MAX_REPORT_BYTES, VALIDATION_SCHEMA, ValidatedOutput, ValidationCheck, ValidationReport,
    ValidationVerdict,
};
pub use workplan::{
    ApprovalNeed, AssetRef, FrozenWorkPlan, NodeType, OutputContract, ResourceNeed, Subtask, WORKPLAN_KIND, WorkPlan, WorkPlanLimits, WorkPlanPolicy,
    WorkPlanRequest,
};

#[cfg(test)]
mod tests;

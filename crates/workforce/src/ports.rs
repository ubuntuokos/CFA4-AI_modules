//! Pure L2 delegation ports. No database, no async runtime, no durable queue.
//!
//! Live `cfa4-tasks` / `cfa4-ai-jobs` adapters belong to F3b. F3a defines the
//! traits and in-memory test doubles only.

use serde::{Deserialize, Serialize};

use crate::error::WorkforceError;
use crate::human::{ActorKind, HumanDecision, HumanDecisionKind, satisfy_human_gate};
use crate::limits::MAX_ID_CHARS;
use crate::scan::{is_id, is_sha256_hex, reject_injection};

/// Single-level handoff: the Director may delegate once; nested spawn is refused.
pub const MAX_HANDOFF_DEPTH: u32 = 1;

/// Outcome of a port submission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationStatus {
    Accepted,
    WaitingAdmission,
    Rejected,
}

/// Acknowledgement returned by a delegation port.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DelegationAck {
    pub subtask_id: String,
    pub idempotency_key: String,
    pub status: DelegationStatus,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Secret-free task delegation toward the `cfa4-tasks` authority (F3b wiring).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DelegatedTaskRequest {
    pub workplan_id: String,
    pub step_id: String,
    pub graph_digest: String,
    pub idempotency_key: String,
    pub correlation_id: String,
    pub causation_id: String,
    pub selected_candidate_id: String,
    pub decision_digest: String,
    pub payload_ref: String,
}

/// Secret-free AI-job delegation. References an `AgentManifest` id only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DelegatedAiJobRequest {
    pub workplan_id: String,
    pub step_id: String,
    pub graph_digest: String,
    pub idempotency_key: String,
    pub correlation_id: String,
    pub causation_id: String,
    pub selected_candidate_id: String,
    pub decision_digest: String,
    pub payload_ref: String,
    pub agent_manifest_id: String,
    pub handoff_depth: u32,
    pub human_only: bool,
}

/// Registration of a `human_only` (R5.12) gate. Agents cannot resolve it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HumanGateRequest {
    pub gate_id: String,
    pub workplan_id: String,
    pub step_id: String,
    pub graph_digest: String,
    pub correlation_id: String,
    pub policy_version: String,
    pub requested_by: ActorKind,
}

/// Submits a WorkPlan step to the durable task authority.
pub trait TaskDelegationPort {
    /// Accepts, waits or rejects. Duplicate idempotency keys must not double-execute.
    fn submit_task(&mut self, request: &DelegatedTaskRequest) -> Result<DelegationAck, WorkforceError>;
}

/// Submits an AI-specialist step. Single-level handoff; never self-approves `human_only`.
pub trait AiJobDelegationPort {
    /// Accepts, waits or rejects. Nested spawn is refused.
    fn submit_ai_job(&mut self, request: &DelegatedAiJobRequest) -> Result<DelegationAck, WorkforceError>;
}

/// Registers and resolves `human_gate` decisions. Only a verified human actor unlocks.
pub trait HumanApprovalPort {
    /// Records a pending gate. The requester cannot approve it.
    fn register_gate(&mut self, request: &HumanGateRequest) -> Result<(), WorkforceError>;

    /// Resolves a gate. Non-human actors are hard-rejected (R5.12).
    fn resolve_gate(&mut self, gate_id: &str, decision: &HumanDecision) -> Result<HumanDecisionKind, WorkforceError>;
}

/// Ports used by one dispatch call.
pub struct DirectorPorts<'a> {
    pub tasks: &'a mut dyn TaskDelegationPort,
    pub ai_jobs: &'a mut dyn AiJobDelegationPort,
    pub human: &'a mut dyn HumanApprovalPort,
}

impl DelegatedTaskRequest {
    /// Validates ids, digests and a secret-free payload reference.
    pub fn validate(&self) -> Result<(), WorkforceError> {
        check_id("workplan_id", &self.workplan_id)?;
        check_id("step_id", &self.step_id)?;
        check_digest("graph_digest", &self.graph_digest)?;
        check_digest("idempotency_key", &self.idempotency_key)?;
        check_id("correlation_id", &self.correlation_id)?;
        check_id("causation_id", &self.causation_id)?;
        check_id("selected_candidate_id", &self.selected_candidate_id)?;
        check_digest("decision_digest", &self.decision_digest)?;
        check_id("payload_ref", &self.payload_ref)?;
        Ok(())
    }
}

impl DelegatedAiJobRequest {
    /// Validates ids, single-level handoff and that the request is not a self-approval.
    pub fn validate(&self) -> Result<(), WorkforceError> {
        check_id("workplan_id", &self.workplan_id)?;
        check_id("step_id", &self.step_id)?;
        check_digest("graph_digest", &self.graph_digest)?;
        check_digest("idempotency_key", &self.idempotency_key)?;
        check_id("correlation_id", &self.correlation_id)?;
        check_id("causation_id", &self.causation_id)?;
        check_id("selected_candidate_id", &self.selected_candidate_id)?;
        check_digest("decision_digest", &self.decision_digest)?;
        check_id("payload_ref", &self.payload_ref)?;
        check_id("agent_manifest_id", &self.agent_manifest_id)?;
        if self.handoff_depth > MAX_HANDOFF_DEPTH {
            return Err(WorkforceError::HandoffDepth(self.handoff_depth));
        }
        if self.human_only {
            return Err(WorkforceError::HumanOnly("ai_job.human_only".to_owned()));
        }
        Ok(())
    }
}

impl HumanGateRequest {
    /// Validates gate identity. The requester kind is recorded, not trusted as approval.
    pub fn validate(&self) -> Result<(), WorkforceError> {
        check_id("gate_id", &self.gate_id)?;
        check_id("workplan_id", &self.workplan_id)?;
        check_id("step_id", &self.step_id)?;
        check_digest("graph_digest", &self.graph_digest)?;
        check_id("correlation_id", &self.correlation_id)?;
        if !crate::scan::is_policy_version(&self.policy_version) {
            return Err(WorkforceError::Field("policy_version"));
        }
        reject_injection("policy_version", &self.policy_version)?;
        Ok(())
    }
}

/// Shared R5.12 check used by every [`HumanApprovalPort`] implementation.
pub fn resolve_human_gate_decision(decision: &HumanDecision) -> Result<HumanDecisionKind, WorkforceError> {
    satisfy_human_gate(decision)
}

fn check_id(field: &'static str, value: &str) -> Result<(), WorkforceError> {
    if !is_id(value) || value.len() > MAX_ID_CHARS {
        return Err(WorkforceError::Field(field));
    }
    reject_injection(field, value)
}

fn check_digest(field: &'static str, value: &str) -> Result<(), WorkforceError> {
    if !is_sha256_hex(value) {
        return Err(WorkforceError::Field(field));
    }
    Ok(())
}

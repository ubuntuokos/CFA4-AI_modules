//! `boundary` vs `human_gate` and R5.12 `human_only` enforcement.

use serde::{Deserialize, Serialize};

use crate::error::WorkforceError;

/// Who is attempting a decision or a gate transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    Human,
    Agent,
    Provider,
    Cli,
    Mcp,
    Automation,
    Model,
}

impl ActorKind {
    /// Stable name used in errors and events.
    pub fn name(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
            Self::Provider => "provider",
            Self::Cli => "cli",
            Self::Mcp => "mcp",
            Self::Automation => "automation",
            Self::Model => "model",
        }
    }

    /// Only a human GUI gesture may satisfy `human_only` (R5.12).
    pub fn is_human(self) -> bool {
        matches!(self, Self::Human)
    }
}

/// A recorded human-gate decision. Agents cannot construct an approved record
/// through [`satisfy_human_gate`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HumanDecision {
    pub actor: ActorKind,
    pub decision: HumanDecisionKind,
    pub decided_by: String,
    pub reason: String,
    pub decided_at: String,
    pub policy_version: String,
}

/// Outcome of a human gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HumanDecisionKind {
    Approved,
    Rejected,
    Expired,
}

/// What a rejected or expired gate does, as declared on the node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailurePolicy {
    Stop,
    Alternate { subtask_id: String },
}

/// Accepts a human-gate decision only from [`ActorKind::Human`].
pub fn satisfy_human_gate(decision: &HumanDecision) -> Result<HumanDecisionKind, WorkforceError> {
    if !decision.actor.is_human() {
        return Err(WorkforceError::HumanOnly(decision.actor.name().to_owned()));
    }
    if decision.decided_by.is_empty() || decision.policy_version.is_empty() {
        return Err(WorkforceError::Field("human_gate.decision"));
    }
    crate::scan::reject_injection("human_gate.reason", &decision.reason)?;
    Ok(decision.decision)
}

/// A `boundary` is a deterministic policy/safety/resource/cost gate. Agents and
/// models cannot skip it.
pub fn enforce_boundary(_actor: ActorKind, passed: bool) -> Result<(), WorkforceError> {
    if !passed {
        return Err(WorkforceError::BoundaryBypass);
    }
    Ok(())
}

/// Agents, CLI, MCP and automation cannot write `APPROVED`.
pub fn reject_non_human_approval(actor: ActorKind) -> Result<(), WorkforceError> {
    if actor.is_human() { Ok(()) } else { Err(WorkforceError::HumanOnly(actor.name().to_owned())) }
}

//! In-memory test doubles for the F3a delegation ports.
//!
//! These are **not** a production queue or durable store. Live `cfa4-tasks` /
//! `cfa4-ai-jobs` adapters belong to F3b.

use std::collections::{HashMap, HashSet};

use crate::error::WorkforceError;
use crate::human::{HumanDecision, HumanDecisionKind};
use crate::ports::{
    AiJobDelegationPort, DelegatedAiJobRequest, DelegatedTaskRequest, DelegationAck, DelegationStatus, HumanApprovalPort, HumanGateRequest, TaskDelegationPort,
    resolve_human_gate_decision,
};

/// Records task delegations and honours idempotency keys.
#[derive(Clone, Debug, Default)]
pub struct MockTaskDelegationPort {
    pub submitted: Vec<DelegatedTaskRequest>,
    seen_keys: HashSet<String>,
    acks: HashMap<String, DelegationAck>,
    next_status: Option<DelegationStatus>,
}

impl MockTaskDelegationPort {
    /// Forces the next new submission to return `status`.
    pub fn set_next_status(&mut self, status: DelegationStatus) {
        self.next_status = Some(status);
    }
}

impl TaskDelegationPort for MockTaskDelegationPort {
    fn submit_task(&mut self, request: &DelegatedTaskRequest) -> Result<DelegationAck, WorkforceError> {
        request.validate()?;
        if let Some(prev) = self.acks.get(&request.idempotency_key) {
            return Ok(prev.clone());
        }
        let status = self.next_status.unwrap_or(DelegationStatus::Accepted);
        let ack = DelegationAck { subtask_id: request.step_id.clone(), idempotency_key: request.idempotency_key.clone(), status, reason: None };
        self.seen_keys.insert(request.idempotency_key.clone());
        self.acks.insert(request.idempotency_key.clone(), ack.clone());
        self.submitted.push(request.clone());
        Ok(ack)
    }
}

/// Records AI-job delegations. Nested handoff is refused by request validation.
#[derive(Clone, Debug, Default)]
pub struct MockAiJobDelegationPort {
    pub submitted: Vec<DelegatedAiJobRequest>,
    acks: HashMap<String, DelegationAck>,
}

impl AiJobDelegationPort for MockAiJobDelegationPort {
    fn submit_ai_job(&mut self, request: &DelegatedAiJobRequest) -> Result<DelegationAck, WorkforceError> {
        request.validate()?;
        if let Some(prev) = self.acks.get(&request.idempotency_key) {
            return Ok(prev.clone());
        }
        let ack = DelegationAck {
            subtask_id: request.step_id.clone(),
            idempotency_key: request.idempotency_key.clone(),
            status: DelegationStatus::Accepted,
            reason: None,
        };
        self.acks.insert(request.idempotency_key.clone(), ack.clone());
        self.submitted.push(request.clone());
        Ok(ack)
    }
}

/// In-memory human-gate register. Only [`crate::human::ActorKind::Human`] resolves.
#[derive(Clone, Debug, Default)]
pub struct MockHumanApprovalPort {
    pub registered: Vec<HumanGateRequest>,
    pending: HashMap<String, HumanGateRequest>,
    resolved: HashMap<String, HumanDecisionKind>,
}

impl HumanApprovalPort for MockHumanApprovalPort {
    fn register_gate(&mut self, request: &HumanGateRequest) -> Result<(), WorkforceError> {
        request.validate()?;
        if self.pending.contains_key(&request.gate_id) || self.resolved.contains_key(&request.gate_id) {
            return Ok(());
        }
        self.pending.insert(request.gate_id.clone(), request.clone());
        self.registered.push(request.clone());
        Ok(())
    }

    fn resolve_gate(&mut self, gate_id: &str, decision: &HumanDecision) -> Result<HumanDecisionKind, WorkforceError> {
        let kind = resolve_human_gate_decision(decision)?;
        if !self.pending.contains_key(gate_id) && !self.resolved.contains_key(gate_id) {
            return Err(WorkforceError::MissingRef(gate_id.to_owned()));
        }
        self.pending.remove(gate_id);
        self.resolved.insert(gate_id.to_owned(), kind);
        Ok(kind)
    }
}

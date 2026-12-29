// SPDX-License-Identifier: GPL-3.0-or-later
//! The Director's ports during one advance: they only collect, the store writes afterwards in the
//! same transaction.

use cfa4_tasks::{Priority, Request};
use cfa4_workforce::{
    AiJobDelegationPort, DelegatedAiJobRequest, DelegatedTaskRequest, DelegationAck, DelegationStatus, HumanApprovalPort, HumanDecision, HumanDecisionKind,
    HumanGateRequest, OperationType, Subtask, TaskDelegationPort, WorkPlan, WorkforceError,
};

/// The resources of one step's task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskPlan {
    pub request: Request,
    pub priority: Priority,
    pub resumable: bool,
}

/// What the caller knows about a step and the WorkPlan does not.
pub trait StepPlanner {
    /// Resources of the step's task; `None` rejects the step.
    fn plan(&self, step: &Subtask) -> Option<TaskPlan>;
    /// Decides whether a lost or damaged step may run again without a person.
    fn operation(&self, step: &Subtask) -> OperationType;
}

/// A step the Director delegated and the store still has to submit.
pub(crate) struct Delegated {
    pub step_id: String,
    pub plan: TaskPlan,
}

pub(crate) struct Collect<'a> {
    pub plan: &'a WorkPlan,
    pub planner: &'a dyn StepPlanner,
    pub delegated: Vec<Delegated>,
}

impl Collect<'_> {
    fn take(&mut self, step_id: &str, idempotency_key: &str) -> Result<DelegationAck, WorkforceError> {
        let step = self.plan.subtasks.iter().find(|s| s.id == step_id).ok_or_else(|| WorkforceError::MissingRef(step_id.to_owned()))?;
        let (status, reason) = match self.planner.plan(step) {
            Some(plan) => {
                self.delegated.push(Delegated { step_id: step_id.to_owned(), plan });
                (DelegationStatus::Accepted, None)
            }
            None => (DelegationStatus::Rejected, Some("no resource plan for this step".to_owned())),
        };
        Ok(DelegationAck { subtask_id: step_id.to_owned(), idempotency_key: idempotency_key.to_owned(), status, reason })
    }
}

impl TaskDelegationPort for Collect<'_> {
    fn submit_task(&mut self, request: &DelegatedTaskRequest) -> Result<DelegationAck, WorkforceError> {
        self.take(&request.step_id, &request.idempotency_key)
    }
}

impl AiJobDelegationPort for Collect<'_> {
    fn submit_ai_job(&mut self, request: &DelegatedAiJobRequest) -> Result<DelegationAck, WorkforceError> {
        self.take(&request.step_id, &request.idempotency_key)
    }
}

/// Gates to show to a person after the commit.
#[derive(Default)]
pub(crate) struct Gates(pub Vec<HumanGateRequest>);

impl HumanApprovalPort for Gates {
    fn register_gate(&mut self, request: &HumanGateRequest) -> Result<(), WorkforceError> {
        request.validate()?;
        self.0.push(request.clone());
        Ok(())
    }

    fn resolve_gate(&mut self, gate_id: &str, _decision: &HumanDecision) -> Result<HumanDecisionKind, WorkforceError> {
        Err(WorkforceError::HumanOnly(gate_id.to_owned()))
    }
}

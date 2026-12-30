// SPDX-License-Identifier: GPL-3.0-or-later
//! The Director's ports during one advance: they only collect, the store writes afterwards in the
//! same transaction.

use cfa4_tasks::{Estimate, Priority, Request};
use cfa4_workforce::{
    AiJobDelegationPort, ChildRef, DelegatedAiJobRequest, DelegatedTaskRequest, DelegationAck, DelegationStatus, DirectorPlanBundle, HumanApprovalPort,
    HumanDecision, HumanDecisionKind, HumanGateRequest, MAX_SUBWORKFLOW_DEPTH, OperationType, RunProfile, Subtask, TaskDelegationPort, WorkPlan,
    WorkforceError,
};

use crate::profile::{fallback_request, requested};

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
    /// How long the step is expected to take; `None` when nothing is known.
    fn estimate(&self, _step: &Subtask) -> Option<Estimate> {
        None
    }

    /// Whether this class of operation may fall back to the CPU. No unless the installation says so.
    fn cpu_allowed(&self, _step: &Subtask) -> bool {
        false
    }

    /// Decides whether a lost or damaged step may run again without a person.
    fn operation(&self, step: &Subtask) -> OperationType;

    /// Whether this installation can still run `step` with the provider the run recorded.
    fn available(&self, _step: &Subtask, _provider_id: Option<&str>) -> bool {
        true
    }

    /// The child plan a step's profile refers to, with its run profile.
    fn child(&self, _child: &ChildRef) -> Option<(DirectorPlanBundle, RunProfile)> {
        None
    }
}

/// What a delegated step becomes.
pub(crate) enum Work {
    Task(Box<Chosen>),
    Child(Box<(DirectorPlanBundle, RunProfile)>),
}

/// The request of one attempt and which profile it comes from.
pub(crate) struct Chosen {
    pub task: TaskPlan,
    pub fallback: bool,
    pub precision: Option<String>,
}

/// A step the Director delegated and the store still has to submit.
pub(crate) struct Delegated {
    pub step_id: String,
    pub work: Work,
}

pub(crate) struct Collect<'a> {
    pub plan: &'a WorkPlan,
    pub planner: &'a dyn StepPlanner,
    pub profile: &'a RunProfile,
    /// Steps whose next attempt uses the fallback profile.
    pub fallbacks: &'a std::collections::BTreeSet<String>,
    /// Depth of this run, and the graphs of this run and its ancestors: a child may not repeat one.
    pub depth: u16,
    pub lineage: &'a [String],
    pub delegated: Vec<Delegated>,
}

impl Collect<'_> {
    fn take(&mut self, step_id: &str, idempotency_key: &str) -> Result<DelegationAck, WorkforceError> {
        let step = self.plan.subtasks.iter().find(|s| s.id == step_id).ok_or_else(|| WorkforceError::MissingRef(step_id.to_owned()))?;
        let work = match self.profile.steps.get(step_id).and_then(|p| p.subworkflow.as_ref()) {
            Some(child) => self.child(child),
            None => self.task(step).map(|chosen| Work::Task(Box::new(chosen))),
        };
        let (status, reason) = match work {
            Ok(work) => {
                self.delegated.push(Delegated { step_id: step_id.to_owned(), work });
                (DelegationStatus::Accepted, None)
            }
            Err(reason) => (DelegationStatus::Rejected, Some(reason.to_owned())),
        };
        Ok(DelegationAck { subtask_id: step_id.to_owned(), idempotency_key: idempotency_key.to_owned(), status, reason })
    }
}

impl Collect<'_> {
    fn task(&self, step: &Subtask) -> Result<Chosen, &'static str> {
        let profile = self.profile.steps.get(&step.id);
        let mut task = self.planner.plan(step).ok_or("no resource plan for this step").and_then(|base| requested(base, profile))?;
        let fallback = profile.and_then(|p| p.fallback.as_ref()).filter(|_| self.fallbacks.contains(&step.id));
        let mut precision = None;
        if let Some(fallback) = fallback {
            task.request = fallback_request(&task.request, fallback, self.planner.cpu_allowed(step)).ok_or("the fallback profile cannot be used here")?;
            precision = fallback.precision.clone();
        }
        Ok(Chosen { task, fallback: fallback.is_some(), precision })
    }

    fn child(&self, child: &ChildRef) -> Result<Work, &'static str> {
        if self.depth >= MAX_SUBWORKFLOW_DEPTH {
            return Err("subworkflow too deep");
        }
        if self.lineage.contains(&child.graph_digest) {
            return Err("circular subworkflow");
        }
        let found = self.planner.child(child).ok_or("child plan not available")?;
        let plan = found.0.frozen.as_ref().map(|f| (f.plan(), f.graph_digest()));
        match plan {
            Some((plan, digest))
                if plan.workplan_id == child.workplan_id && plan.workplan_version == child.workplan_version && digest == child.graph_digest =>
            {
                Ok(Work::Child(Box::new(found)))
            }
            _ => Err("child plan does not match its reference"),
        }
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

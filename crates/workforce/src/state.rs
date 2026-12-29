//! Durable WorkPlan / subtask state machine, wait reasons and idempotent resume.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::error::WorkforceError;
use crate::scan::is_id;

/// Why a WorkPlan or subtask is in `WAITING`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitReason {
    Approval,
    ResourceLease,
    UserInput,
    ExternalEvent,
}

/// WorkPlan lifecycle states (plan §6.2.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WorkPlanState {
    Draft,
    Validated,
    Ready,
    Running,
    Waiting { reason: WaitReason },
    RecoveryRequired,
    RequiresReconciliation,
    Succeeded,
    Failed,
    Cancelled,
}

impl WorkPlanState {
    /// Data-free kind used by the transition table.
    pub fn kind(&self) -> WorkPlanStateKind {
        match self {
            Self::Draft => WorkPlanStateKind::Draft,
            Self::Validated => WorkPlanStateKind::Validated,
            Self::Ready => WorkPlanStateKind::Ready,
            Self::Running => WorkPlanStateKind::Running,
            Self::Waiting { .. } => WorkPlanStateKind::Waiting,
            Self::RecoveryRequired => WorkPlanStateKind::RecoveryRequired,
            Self::RequiresReconciliation => WorkPlanStateKind::RequiresReconciliation,
            Self::Succeeded => WorkPlanStateKind::Succeeded,
            Self::Failed => WorkPlanStateKind::Failed,
            Self::Cancelled => WorkPlanStateKind::Cancelled,
        }
    }

    /// Applies `next` if the guard table allows it.
    pub fn transition(&self, next: WorkPlanState) -> Result<WorkPlanState, WorkforceError> {
        if allowed(self.kind(), next.kind()) { Ok(next) } else { Err(WorkforceError::InvalidTransition) }
    }
}

/// Kind of a [`WorkPlanState`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkPlanStateKind {
    Draft,
    Validated,
    Ready,
    Running,
    Waiting,
    RecoveryRequired,
    RequiresReconciliation,
    Succeeded,
    Failed,
    Cancelled,
}

/// Subtask lifecycle states.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubtaskState {
    Pending,
    Ready,
    Running,
    Waiting { reason: WaitReason },
    Succeeded,
    Failed,
    Skipped,
    Cancelled,
}

fn allowed(from: WorkPlanStateKind, to: WorkPlanStateKind) -> bool {
    use WorkPlanStateKind as K;
    matches!(
        (from, to),
        (K::Draft, K::Validated)
            | (K::Validated, K::Ready)
            | (K::Ready, K::Running)
            | (K::Ready, K::Cancelled)
            | (K::Running, K::Waiting)
            | (K::Running, K::Succeeded)
            | (K::Running, K::Failed)
            | (K::Running, K::Cancelled)
            | (K::Running, K::RecoveryRequired)
            | (K::Running, K::RequiresReconciliation)
            | (K::Waiting, K::Running)
            | (K::Waiting, K::Failed)
            | (K::Waiting, K::Cancelled)
            | (K::Waiting, K::RequiresReconciliation)
            | (K::RecoveryRequired, K::Running)
            | (K::RecoveryRequired, K::Failed)
            | (K::RecoveryRequired, K::Cancelled)
            | (K::RecoveryRequired, K::RequiresReconciliation)
            | (K::RequiresReconciliation, K::Running)
            | (K::RequiresReconciliation, K::Succeeded)
            | (K::RequiresReconciliation, K::Failed)
            | (K::RequiresReconciliation, K::Cancelled)
    )
}

/// Runtime instance of a frozen WorkPlan: state plus seen completion events.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkPlanInstance {
    pub workplan_id: String,
    pub workplan_version: u32,
    pub correlation_id: String,
    pub state: WorkPlanState,
    seen_events: BTreeSet<String>,
}

impl WorkPlanInstance {
    /// Starts a draft instance.
    pub fn new(workplan_id: String, workplan_version: u32, correlation_id: String) -> Result<Self, WorkforceError> {
        if !is_id(&workplan_id) || !is_id(&correlation_id) {
            return Err(WorkforceError::Field("instance.id"));
        }
        Ok(Self { workplan_id, workplan_version, correlation_id, state: WorkPlanState::Draft, seen_events: BTreeSet::new() })
    }

    /// Moves to `next` when the guard table allows it.
    pub fn transition(&mut self, next: WorkPlanState) -> Result<(), WorkforceError> {
        self.state = self.state.transition(next)?;
        Ok(())
    }

    /// Takes a finished run back to `RUNNING` because a person asked for steps to run again
    /// (plan 5.2). A cancelled run stays cancelled.
    pub fn reopen(&mut self) -> Result<(), WorkforceError> {
        match self.state {
            WorkPlanState::Succeeded | WorkPlanState::Failed | WorkPlanState::RequiresReconciliation => self.state = WorkPlanState::Running,
            WorkPlanState::Running | WorkPlanState::Waiting { .. } | WorkPlanState::Ready => {}
            _ => return Err(WorkforceError::InvalidTransition),
        }
        Ok(())
    }

    /// Enters `WAITING` with a mandatory reason.
    pub fn wait(&mut self, reason: WaitReason) -> Result<(), WorkforceError> {
        self.transition(WorkPlanState::Waiting { reason })
    }

    /// Applies a completion event idempotently. A repeated `event_id` is a no-op
    /// success that does not start a second execution.
    pub fn apply_completion(
        &mut self,
        event_id: &str,
        correlation_id: &str,
        causation_id: &str,
        workplan_id: &str,
        subtask_id: &str,
    ) -> Result<bool, WorkforceError> {
        if !is_id(event_id) || !is_id(correlation_id) || !is_id(causation_id) || !is_id(subtask_id) {
            return Err(WorkforceError::Field("event.id"));
        }
        if correlation_id != self.correlation_id || workplan_id != self.workplan_id {
            return Err(WorkforceError::Correlation);
        }
        if !self.seen_events.insert(event_id.to_owned()) {
            return Ok(false);
        }
        if !matches!(self.state, WorkPlanState::Waiting { .. } | WorkPlanState::Running) {
            return Err(WorkforceError::InvalidTransition);
        }
        self.state = WorkPlanState::Running;
        Ok(true)
    }
}

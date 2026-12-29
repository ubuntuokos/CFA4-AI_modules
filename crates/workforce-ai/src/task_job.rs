// SPDX-License-Identifier: GPL-3.0-or-later
//! `TaskDelegationPort` adapter (N3b): turns a validated Director request into a `cfa4-tasks` [`NewTask`].
//!
//! Like the AI-job adapter it is a pure join: no queue, database or clock of its own. The resources a task needs
//! (class, RAM, CPU, GPU) are the planner's decision (ACS-3), not the WorkPlan's, so a [`TaskPlanner`] supplies
//! them; a request the planner cannot cover is rejected, never guessed.
//!
//! - The task id is `wf-<first 32 hex of the idempotency key>`: the same request always names the same task, and a
//!   repeated key never reaches the sink a second time.
//! - Only the task queue retries; this adapter never resubmits.
//! - The task is started [`StartMode::WhenResources`]: the workforce never forces a start time.

use std::collections::HashSet;

use cfa4_tasks::{MissedStart, NewTask, Priority, Queue, QueueError, Request, StartMode, UtcMs};
use cfa4_workforce::{DelegatedTaskRequest, DelegationAck, DelegationStatus, TaskDelegationPort, WorkforceError};

use crate::ai_job::{MAX_REMEMBERED_KEYS, SinkOutcome, TASK_PREFIX};

/// What the planner decides for one delegated step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskPlan {
    pub request: Request,
    pub priority: Priority,
    pub resumable: bool,
}

/// Resolves the resources of a step from its payload reference. `None`: no plan, the step is rejected.
pub trait TaskPlanner {
    fn plan(&self, request: &DelegatedTaskRequest) -> Option<TaskPlan>;
}

/// Persists the task. Submitting the same task id twice must not run it twice.
pub trait TaskSink {
    fn submit(&mut self, task: NewTask) -> SinkOutcome;
}

/// The adapter.
pub struct TaskDelegation<P: TaskPlanner, S: TaskSink> {
    planner: P,
    sink: S,
    seen: HashSet<String>,
}

impl<P: TaskPlanner, S: TaskSink> TaskDelegation<P, S> {
    pub fn new(planner: P, sink: S) -> Self {
        Self { planner, sink, seen: HashSet::new() }
    }

    /// The sink, for inspection.
    pub fn sink(&self) -> &S {
        &self.sink
    }
}

/// The task id of a request.
pub fn task_id_for(request: &DelegatedTaskRequest) -> Result<String, WorkforceError> {
    request.validate()?;
    let digest = request.idempotency_key.get(0..32).ok_or(WorkforceError::Field("idempotency_key"))?;
    Ok(format!("{TASK_PREFIX}-{digest}"))
}

impl<P: TaskPlanner, S: TaskSink> TaskDelegationPort for TaskDelegation<P, S> {
    fn submit_task(&mut self, request: &DelegatedTaskRequest) -> Result<DelegationAck, WorkforceError> {
        let id = task_id_for(request)?;
        let ack = |status, reason: Option<String>| DelegationAck {
            subtask_id: request.step_id.clone(),
            idempotency_key: request.idempotency_key.clone(),
            status,
            reason,
        };
        if self.seen.contains(&request.idempotency_key) {
            return Ok(ack(DelegationStatus::Accepted, Some("duplicate idempotency key: not submitted again".to_owned())));
        }
        if self.seen.len() >= MAX_REMEMBERED_KEYS {
            return Ok(ack(DelegationStatus::Rejected, Some("too many delegated tasks remembered".to_owned())));
        }
        let Some(plan) = self.planner.plan(request) else {
            return Ok(ack(DelegationStatus::Rejected, Some("no resource plan for this step".to_owned())));
        };
        let task = NewTask {
            id,
            request: plan.request,
            priority: plan.priority,
            start: StartMode::WhenResources,
            missed: MissedStart::RunLate,
            resumable: plan.resumable,
            time_zone: None,
            batch_key: None,
        };
        Ok(match self.sink.submit(task) {
            SinkOutcome::Accepted => {
                self.seen.insert(request.idempotency_key.clone());
                ack(DelegationStatus::Accepted, None)
            }
            SinkOutcome::Waiting { reason } => {
                self.seen.insert(request.idempotency_key.clone());
                ack(DelegationStatus::WaitingAdmission, Some(reason))
            }
            SinkOutcome::Rejected { reason } => ack(DelegationStatus::Rejected, Some(reason)),
        })
    }
}

/// The live task sink: submits to a `cfa4-tasks` [`Queue`] at the time the clock gives.
///
/// A task id the queue already holds is the same request again, so it counts as accepted and is not run twice.
/// A full queue or an invalid task is rejected (not remembered by the adapter, so the step can be sent again).
pub struct QueueSink<'a> {
    queue: &'a mut Queue,
    now: UtcMs,
}

impl<'a> QueueSink<'a> {
    /// `now` is the submit time in UTC milliseconds, read once by the caller.
    pub fn new(queue: &'a mut Queue, now: UtcMs) -> Self {
        Self { queue, now }
    }
}

impl TaskSink for QueueSink<'_> {
    fn submit(&mut self, task: NewTask) -> SinkOutcome {
        match self.queue.submit(task, self.now) {
            Ok(_) | Err(QueueError::DuplicateId { .. }) => SinkOutcome::Accepted,
            Err(QueueError::Full) => SinkOutcome::Rejected { reason: "task queue is full".to_owned() },
            Err(other) => SinkOutcome::Rejected { reason: format!("task refused: {other:?}") },
        }
    }
}

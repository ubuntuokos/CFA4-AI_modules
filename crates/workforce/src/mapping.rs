//! Mapping from the `cfa4-tasks` queue state to the WorkPlan subtask state (N5).
//!
//! `cfa4-workforce` has no crate dependency on `cfa4-tasks` (L2 contracts only), so [`TaskQueueState`] mirrors
//! `cfa4_tasks::State` by its serialized names; `python/tests/test_ai_workforce_mapping.py` fails when the two
//! variant lists drift apart. The mapping is total and one-way: the queue owns the task, the WorkPlan only
//! reports what it can read back.
//!
//! Identifiers are three different things and are never converted into one another: the WorkPlan idempotency key
//! (one per delegated subtask attempt), the `cfa4-tasks` `task_id`, and the `cfa4-ai-jobs` `cache_key`
//! (a result-cache key). A retry of an AI job belongs to the `ai-runner` alone; this layer sees only the final
//! `FAILED` after its attempts are used up.

use serde::{Deserialize, Serialize};

use crate::state::{SubtaskState, WaitReason};

/// Mirror of `cfa4_tasks::State` (serialized names, camelCase).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskQueueState {
    Scheduled,
    Queued,
    Waiting,
    Blocked,
    Running,
    Paused,
    Cancelling,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskQueueState {
    /// Every variant, in the order of `cfa4_tasks::State`.
    pub const ALL: [TaskQueueState; 10] = [
        Self::Scheduled,
        Self::Queued,
        Self::Waiting,
        Self::Blocked,
        Self::Running,
        Self::Paused,
        Self::Cancelling,
        Self::Succeeded,
        Self::Failed,
        Self::Cancelled,
    ];
}

/// The subtask state that corresponds to a queue state.
///
/// - `Scheduled` waits for its start time: `WAITING(external_event)`.
/// - `Queued` and `Waiting` wait for admission of resources: `WAITING(resource_lease)`.
/// - `Blocked` (no path fits, licence acceptance needed) and `Paused` need the user: `WAITING(user_input)`.
/// - `Cancelling` is still running; the terminal `Cancelled` arrives later.
/// - A subtask that waits for another subtask is `PENDING` in the WorkPlan and never reaches the queue.
pub fn subtask_state_for(task: TaskQueueState) -> SubtaskState {
    match task {
        TaskQueueState::Scheduled => SubtaskState::Waiting { reason: WaitReason::ExternalEvent },
        TaskQueueState::Queued | TaskQueueState::Waiting => SubtaskState::Waiting { reason: WaitReason::ResourceLease },
        TaskQueueState::Blocked | TaskQueueState::Paused => SubtaskState::Waiting { reason: WaitReason::UserInput },
        TaskQueueState::Running | TaskQueueState::Cancelling => SubtaskState::Running,
        TaskQueueState::Succeeded => SubtaskState::Succeeded,
        TaskQueueState::Failed => SubtaskState::Failed,
        TaskQueueState::Cancelled => SubtaskState::Cancelled,
    }
}

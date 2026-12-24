use cfa4_workforce::{SubtaskState, TaskQueueState, WaitReason, subtask_state_for};

#[test]
fn every_queue_state_maps_to_exactly_the_documented_subtask_state() {
    use SubtaskState as S;
    use TaskQueueState as T;
    use WaitReason as W;
    let table = [
        (T::Scheduled, S::Waiting { reason: W::ExternalEvent }),
        (T::Queued, S::Waiting { reason: W::ResourceLease }),
        (T::Waiting, S::Waiting { reason: W::ResourceLease }),
        (T::Blocked, S::Waiting { reason: W::UserInput }),
        (T::Paused, S::Waiting { reason: W::UserInput }),
        (T::Running, S::Running),
        (T::Cancelling, S::Running),
        (T::Succeeded, S::Succeeded),
        (T::Failed, S::Failed),
        (T::Cancelled, S::Cancelled),
    ];
    assert_eq!(table.len(), TaskQueueState::ALL.len(), "the table must cover every queue state");
    for (task, expected) in table {
        assert_eq!(subtask_state_for(task), expected, "{task:?}");
    }
}

#[test]
fn queue_state_names_match_the_serialized_cfa4_tasks_names() {
    let names: Vec<String> =
        TaskQueueState::ALL.iter().map(|state| serde_json::to_value(state).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()).collect();
    assert_eq!(names, ["scheduled", "queued", "waiting", "blocked", "running", "paused", "cancelling", "succeeded", "failed", "cancelled"]);
}

#[test]
fn only_the_queue_states_that_end_the_task_map_to_a_terminal_subtask_state() {
    for task in TaskQueueState::ALL {
        let terminal = matches!(subtask_state_for(task), SubtaskState::Succeeded | SubtaskState::Failed | SubtaskState::Cancelled);
        let ends = matches!(task, TaskQueueState::Succeeded | TaskQueueState::Failed | TaskQueueState::Cancelled);
        assert_eq!(terminal, ends, "{task:?}");
    }
}

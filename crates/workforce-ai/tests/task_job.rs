// SPDX-License-Identifier: GPL-3.0-or-later
use cfa4_tasks::{Class, NewTask, Priority, Request, StartMode};
use cfa4_workforce::{DelegatedTaskRequest, DelegationStatus, TaskDelegationPort, sha256_hex};
use cfa4_workforce_ai::ai_job::SinkOutcome;
use cfa4_workforce_ai::task_job::{TaskDelegation, TaskPlan, TaskPlanner, TaskSink, task_id_for};

struct Planner(bool);
impl TaskPlanner for Planner {
    fn plan(&self, _: &DelegatedTaskRequest) -> Option<TaskPlan> {
        self.0.then_some(TaskPlan {
            request: Request { npu: None, class: Class::Background, ram_bytes: 1 << 30, cpu_milli: 2000, gpu: None },
            priority: Priority::Normal,
            resumable: true,
        })
    }
}

#[derive(Default)]
struct Sink {
    tasks: Vec<NewTask>,
    answer: Option<SinkOutcome>,
}
impl TaskSink for Sink {
    fn submit(&mut self, task: NewTask) -> SinkOutcome {
        self.tasks.push(task);
        self.answer.clone().unwrap_or(SinkOutcome::Accepted)
    }
}

fn request(key: &str) -> DelegatedTaskRequest {
    DelegatedTaskRequest {
        workplan_id: "wp-1".into(),
        step_id: "render".into(),
        graph_digest: sha256_hex(b"graph"),
        idempotency_key: sha256_hex(key.as_bytes()),
        correlation_id: "corr-1".into(),
        causation_id: "cause-1".into(),
        selected_candidate_id: "cand-1".into(),
        decision_digest: sha256_hex(b"decision"),
        payload_ref: "ref-render".into(),
    }
}

#[test]
fn a_planned_request_becomes_a_queued_task_named_by_its_key() {
    let mut d = TaskDelegation::new(Planner(true), Sink::default());
    let r = request("k1");
    let ack = d.submit_task(&r).expect("ack");
    assert_eq!(ack.status, DelegationStatus::Accepted);
    let task = &d.sink().tasks[0];
    assert_eq!(task.id, task_id_for(&r).expect("id"));
    assert!(task.id.starts_with("wf-"));
    assert_eq!(task.start, StartMode::WhenResources);
}

#[test]
fn a_repeated_key_never_reaches_the_sink_twice() {
    let mut d = TaskDelegation::new(Planner(true), Sink::default());
    let r = request("k1");
    d.submit_task(&r).expect("first");
    let again = d.submit_task(&r).expect("second");
    assert_eq!(again.status, DelegationStatus::Accepted);
    assert_eq!(d.sink().tasks.len(), 1);
}

#[test]
fn a_step_without_a_plan_is_rejected_and_not_submitted() {
    let mut d = TaskDelegation::new(Planner(false), Sink::default());
    let ack = d.submit_task(&request("k1")).expect("ack");
    assert_eq!(ack.status, DelegationStatus::Rejected);
    assert!(d.sink().tasks.is_empty());
}

#[test]
fn waiting_is_remembered_and_rejected_is_not() {
    let mut d = TaskDelegation::new(Planner(true), Sink { answer: Some(SinkOutcome::Waiting { reason: "gpu busy".into() }), ..Sink::default() });
    let r = request("k1");
    assert_eq!(d.submit_task(&r).expect("ack").status, DelegationStatus::WaitingAdmission);
    d.submit_task(&r).expect("again");
    assert_eq!(d.sink().tasks.len(), 1);
    let mut d = TaskDelegation::new(Planner(true), Sink { answer: Some(SinkOutcome::Rejected { reason: "full".into() }), ..Sink::default() });
    d.submit_task(&r).expect("ack");
    d.submit_task(&r).expect("retry");
    assert_eq!(d.sink().tasks.len(), 2);
}

#[test]
fn an_invalid_request_is_an_error() {
    let mut d = TaskDelegation::new(Planner(true), Sink::default());
    let mut r = request("k1");
    r.idempotency_key = "short".into();
    assert!(d.submit_task(&r).is_err());
    assert!(d.sink().tasks.is_empty());
}

#[test]
fn the_queue_sink_puts_the_task_in_the_real_queue_once() {
    use cfa4_tasks::{Queue, QueueConfig, State};
    use cfa4_workforce_ai::task_job::QueueSink;
    let mut queue = Queue::new(QueueConfig::default());
    let r = request("k1");
    let id = task_id_for(&r).expect("id");
    {
        let mut d = TaskDelegation::new(Planner(true), QueueSink::new(&mut queue, 1_000));
        assert_eq!(d.submit_task(&r).expect("ack").status, DelegationStatus::Accepted);
    }
    assert_eq!(queue.get(&id).map(|t| t.state), Some(State::Queued));
    // A new adapter (for example after a restart) sends the same request: the queue already holds it.
    let mut d = TaskDelegation::new(Planner(true), QueueSink::new(&mut queue, 2_000));
    assert_eq!(d.submit_task(&r).expect("ack").status, DelegationStatus::Accepted);
}

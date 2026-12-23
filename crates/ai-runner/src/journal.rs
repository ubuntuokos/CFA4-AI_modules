//! The database adapter of the job journal (AI-JOBS-001 WP7, D6): a [`JobJournal`] that keeps one
//! run of one AI job in PostgreSQL.
//!
//! The run never waits for the database (the `JobJournal` contract): a call only queues the entry,
//! and one writer task writes the entries in order. A finished stage goes to the queue's
//! `tasks.checkpoint` (the stage number, [`AgentStage::number`]), a finished step to `ai.job_step`
//! and an audit event, with its hash and `prev_hash`, to `ai.job_audit`. Every write is idempotent,
//! so an entry written twice after a restart is one row (AC-06). A write that fails does not stop
//! the run; the journal counts it, and [`PgJobJournal::finish`] says how many entries were lost.

use std::sync::Arc;

use cfa4_ai_jobs::{Checkpoint, JobJournal, Step};
use cfa4_ai_store::AiStore;
use cfa4_store::TaskBackend;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

enum Entry {
    Checkpoint(Checkpoint),
    Step(Value),
    Audit(Value),
}

/// What the writer did by the time the run was over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct JournalReport {
    /// Entries written (or already there).
    pub written: u64,
    /// Entries that could not be written (the database was away or refused them).
    pub lost: u64,
}

/// The journal of one run of one job (see the module docs).
pub struct PgJobJournal {
    sender: Option<mpsc::UnboundedSender<Entry>>,
    writer: Option<JoinHandle<JournalReport>>,
}

impl PgJobJournal {
    /// Start the journal of the run of `task_id`. `owner` is the lease owner of the run, as the queue
    /// wants it for a checkpoint. Needs a running tokio runtime.
    pub fn start<B>(ai: AiStore, tasks: Arc<B>, owner: String, task_id: String) -> Self
    where
        B: TaskBackend + Send + Sync + 'static,
    {
        let (sender, mut receiver) = mpsc::unbounded_channel::<Entry>();
        let writer = tokio::spawn(async move {
            let mut report = JournalReport::default();
            while let Some(entry) = receiver.recv().await {
                let ok = match entry {
                    Entry::Checkpoint(c) => tasks.checkpoint(&task_id, &owner, c.stage.number()).await.is_ok(),
                    Entry::Step(doc) => match doc.get("number").and_then(Value::as_u64) {
                        Some(n) => ai.put_job_step(&task_id, n, &doc).await.is_ok(),
                        None => false,
                    },
                    Entry::Audit(doc) => ai.put_job_audit(&task_id, &doc).await.is_ok(),
                };
                if ok {
                    report.written = report.written.saturating_add(1);
                } else {
                    report.lost = report.lost.saturating_add(1);
                }
            }
            report
        });
        PgJobJournal { sender: Some(sender), writer: Some(writer) }
    }

    /// Close the journal, wait for the queued entries to be written and say what became of them.
    /// A writer that died counts as nothing written.
    pub async fn finish(mut self) -> JournalReport {
        self.sender = None;
        match self.writer.take() {
            Some(handle) => handle.await.unwrap_or_default(),
            None => JournalReport::default(),
        }
    }

    fn queue(&self, entry: Entry) {
        if let Some(sender) = &self.sender {
            // A closed channel means the writer is gone; the entry is dropped, the run goes on.
            let _ = sender.send(entry);
        }
    }
}

impl JobJournal for PgJobJournal {
    fn checkpoint(&mut self, checkpoint: &Checkpoint) {
        self.queue(Entry::Checkpoint(checkpoint.clone()));
    }

    fn step(&mut self, step: &Step) {
        if let Ok(doc) = serde_json::to_value(step) {
            self.queue(Entry::Step(doc));
        }
    }

    fn audit(&mut self, event: &Value) {
        self.queue(Entry::Audit(event.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cfa4_ai_jobs::AgentStage;
    use cfa4_ai_store::NewAiJob;
    use cfa4_store::MemoryTaskStore;
    use cfa4_store::testdb::{count, setup};
    use cfa4_tasks::QueueConfig;
    use serde_json::json;

    fn step(number: u64) -> Step {
        Step { number, observation: format!("step {number}"), response: None, tool_call: None, tool_result: None }
    }

    fn event(seq: u64, hash_char: char, prev: &str) -> Value {
        json!({"seq": seq, "prev_hash": prev, "action": "ai.job.step", "hash": hash_char.to_string().repeat(64)})
    }

    #[tokio::test]
    async fn steps_and_audit_events_are_kept_once_and_in_order_and_a_lost_entry_is_counted() {
        let Some((_db, store)) = setup().await else { return };
        let ai = AiStore::new(store.clone());
        let id = "0190a000-0000-7000-8000-000000000001";
        ai.put_job(&NewAiJob { id: id.into(), task_id: "t-j".into(), capability: "asr".into(), implementation: "whisper".into(), route_decision: json!({}) })
            .await
            .expect("job");
        let tasks = Arc::new(MemoryTaskStore::new(QueueConfig::default()));
        let mut journal = PgJobJournal::start(ai.clone(), tasks, "sup".into(), "t-j".into());
        // the run journals every entry twice, as a restart that replays a step would
        for _ in 0..2 {
            journal.step(&step(1));
            journal.step(&step(2));
            journal.audit(&event(0, 'a', ""));
            journal.audit(&event(1, 'b', &"a".repeat(64)));
        }
        // the queue has no such task, so this checkpoint cannot be written: it is counted, not fatal
        journal.checkpoint(&Checkpoint { task_id: "t-j".into(), stage: AgentStage::Step, step: 2 });
        // an event without a hash is refused and counted as lost
        journal.audit(&json!({"seq": 9}));
        let report = journal.finish().await;
        assert_eq!(report, JournalReport { written: 8, lost: 2 });
        assert_eq!(count(&store, "SELECT count(*) FROM ai.job_step").await, 2, "two steps, journalled twice, are two rows");
        assert_eq!(count(&store, "SELECT count(*) FROM ai.job_audit").await, 2);
        let audit = ai.job_audit("t-j").await.expect("audit");
        assert_eq!(audit.iter().map(|e| e["seq"].as_u64()).collect::<Vec<_>>(), vec![Some(0), Some(1)]);
        assert_eq!(audit[1]["prev_hash"], audit[0]["hash"], "the stored chain links");
        assert_eq!(ai.job_steps("t-j").await.expect("steps").len(), 2);
    }
}

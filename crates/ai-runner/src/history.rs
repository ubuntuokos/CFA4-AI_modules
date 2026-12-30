//! The database adapter of the run history (AI-JOBS-001 WP7, D6): a [`RunHistory`] that appends a
//! finished run to `tasks.run_history` through `TaskStore::record_run`.

use async_trait::async_trait;
use cfa4_ai_jobs::{AiJobsError, RunHistory, RunRecord};
use cfa4_store::tasks::TaskStore;

/// `tasks.run_history` behind the [`RunHistory`] port.
pub struct PgRunHistory {
    tasks: TaskStore,
}

impl PgRunHistory {
    /// The history kept by `tasks`.
    pub fn new(tasks: TaskStore) -> Self {
        Self { tasks }
    }
}

#[async_trait]
impl RunHistory for PgRunHistory {
    async fn record_run(&self, run: &RunRecord) -> Result<(), AiJobsError> {
        run.validate()?;
        let row = cfa4_store::tasks::RunRecord {
            task_id: run.task_id.clone(),
            implementation: run.implementation.clone(),
            path: run.path.clone(),
            hardware: run.hardware.clone(),
            input_bytes: run.input_bytes,
            duration_ms: run.duration_ms,
            peak_ram_bytes: run.peak_ram_bytes,
            peak_vram_bytes: run.peak_vram_bytes,
        };
        self.tasks.record_run(&row).await.map_err(|e| AiJobsError::History(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cfa4_store::testdb::setup;
    use cfa4_tasks::QueueConfig;

    fn run(task_id: &str) -> RunRecord {
        RunRecord {
            task_id: task_id.into(),
            implementation: "local-llm".into(),
            path: "reference".into(),
            hardware: "hw-1".into(),
            input_bytes: 12,
            duration_ms: 34,
            peak_ram_bytes: 56,
            peak_vram_bytes: 0,
        }
    }

    #[tokio::test]
    async fn a_run_is_read_back_and_a_bad_record_is_refused() {
        let Some((_db, store)) = setup().await else { return };
        let history = PgRunHistory::new(store.tasks(QueueConfig::default()));
        history.record_run(&run("t-1")).await.expect("record");

        let rows = store.tasks(QueueConfig::default()).runs_for("local-llm", "hw-1", 10).await.expect("runs");
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].task_id.as_str(), rows[0].input_bytes, rows[0].duration_ms, rows[0].peak_ram_bytes), ("t-1", 12, 34, 56));

        let refused = history.record_run(&run("")).await.expect_err("empty task id");
        assert_eq!(refused.code(), "AIJOB_RUN_RECORD");
        // a number the database cannot hold is an error, not a silent cut
        let huge = RunRecord { duration_ms: u64::MAX, ..run("t-2") };
        assert_eq!(history.record_run(&huge).await.expect_err("too big").code(), "AIJOB_HISTORY");
    }
}

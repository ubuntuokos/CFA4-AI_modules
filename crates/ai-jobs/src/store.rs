//! The storage ports of the crate (D-A, D-C, D-D): the run talks to a [`JobJournal`], never to a
//! database. The adapter (`cfa4-store`/`cfa4-ai-store`, WP7) writes the checkpoints into
//! `tasks.checkpoint`, the steps and audit events behind the run.

use serde::{Deserialize, Serialize};

use crate::agent::AgentStage;
use crate::step::Step;

/// One finished checkpoint of an AI job run: the stage and, for the step loop, the number of
/// finished steps. The queue's `tasks.checkpoint` row keeps the stage; the step count is carried
/// here so a resumed run continues from the last finished step (D-D).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    /// The `cfa4-tasks` task id of the job.
    pub task_id: String,
    /// The stage that finished.
    pub stage: AgentStage,
    /// The number of finished steps of the run (0 before the first step).
    pub step: u64,
}

/// The write-behind journal of one AI job run (D-A). The contract is the `TaskJournal` contract of
/// `cfa4-tasks`: a call never blocks and never fails the run; a journal that cannot keep up drops
/// entries and says so itself. Calls come once per finished step or stage, in order.
pub trait JobJournal: Send {
    /// A stage finished (the queue checkpoint, `tasks.checkpoint`).
    fn checkpoint(&mut self, checkpoint: &Checkpoint);
    /// One step finished (its observation, response, tool call and result).
    fn step(&mut self, step: &Step);
    /// One audit event of the run, with its canonical hash and `prev_hash` link (AC-03, AC-12).
    fn audit(&mut self, event: &serde_json::Value);
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Durable WorkPlan runs (plan `CFA4-DONOR-UPSTASH-WORKFLOW-001`, phase W1, ADR 0030).
//!
//! The task table is the truth about execution. [`WorkforceStore::advance`] does everything in one
//! transaction: it locks the run, applies the finished tasks through the Director, submits the
//! steps that became ready and records both, so a crash leaves either the old or the new state and
//! calling it again is always safe. Events and `NOTIFY` only wake a caller up.
//!
//! No scheduler here: admission, leases and execution stay with `cfa4-tasks`.

mod output;
mod ports;
mod profile;
mod run;

pub use output::{FileVerifier, OutputRef, OutputVerifier};
pub use ports::{StepPlanner, TaskPlan};
pub use run::{NewRun, ResourceBlock, RunReport, StepForecast, StepRecord, WorkforceStore, forecast};

use cfa4_store::StoreError;
use cfa4_workforce::WorkforceError;

/// Outbox subject prefix of run state changes.
pub const SUBJECT_PREFIX: &str = "cfa4.execution.workplan";
/// Envelope schema of those events.
pub const SCHEMA_ID: &str = "cfa4.execution.workplan.v1";
/// Attempts one step may have over the life of a run.
pub const MAX_ATTEMPTS: u32 = 16;

/// Why a run operation failed. Nothing is written when an operation fails.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Workforce(#[from] WorkforceError),
    #[error("run {0} does not exist")]
    NotFound(String),
    #[error("run {0} already exists with another plan")]
    Conflict(String),
    #[error("step {step} attempt {attempt} does not take a result: {reason}")]
    OutputRefused { step: String, attempt: u32, reason: &'static str },
    #[error("refused: {0}")]
    Refused(&'static str),
    #[error("stored run {run_id} is damaged: {detail}")]
    Corrupt { run_id: String, detail: String },
}

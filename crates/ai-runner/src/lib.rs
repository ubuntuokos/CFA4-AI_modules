//! CFA4 AI job runner (AI-F2 WP4b; layer L5; no UI, no network, no `unsafe`).
//!
//! Takes one AI job through its phases (`pending`, `preparing_model`, `loading`, `running`,
//! `finishing`, then `succeeded`, `failed` or `cancelled`) with **every change written to the
//! database first** (`cfa4-ai-store`, a compare-and-set in one transaction), and runs the model in
//! a worker process (`cfa4-ai-workers`).
//!
//! The rules it keeps (ADR-0008, the AI-F2 exit gate):
//!
//! - **At most one start per attempt.** The claim is the change `pending` to `preparing_model`;
//!   the database lets exactly one caller make it, so two runners (or a runner that was killed and
//!   a second one) never both start the worker for the same attempt. A caller that loses the race
//!   gets [`Finished::AlreadyClaimed`] and does nothing.
//! - **The licence flag comes only from the database.** The worker is told `licenseAccepted` only
//!   after `ai.license_acceptance` has the user's acceptance of exactly this model
//!   (never a silent fallback; without it the job fails as `license_missing`).
//! - **A failure is a recorded kind**, never a lost job: worker crash, out of memory and timeout
//!   come from the supervisor; a refused licence or a bad request is recorded the same way.
//! - **A database error is an error value.** The runner stops where it is and returns it; the
//!   job stays in the phase the database last saw, and [`Runner::recover`] settles it when the
//!   database is back (the supervisor that moved it is gone, so the attempt failed as
//!   `worker_crash`; a retryable kind starts a new attempt, up to `MAX_ATTEMPTS`).
//!
//! Not here (later steps): scheduling and leases (that is `cfa4-tasks`, already gated by PG-2),
//! the result cache and the project's undo (F3 and later), sandboxing (F7).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod cache;
pub mod history;
pub mod journal;
pub mod live_sink;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use cfa4_ai_jobs::class::{ClassError, MAX_ATTEMPTS};
use cfa4_ai_jobs::{FailureKind, JobClass, JobPhase, JobProfile};
use cfa4_ai_store::{AiStore, PhaseResult};
use cfa4_ai_workers::{RunOutcome, RunRequest, Timeouts, Worker, WorkerCommand, WorkerFailure};
use cfa4_store::StoreError;
use serde_json::{Map, Value};

/// The snake_case name the database uses for a phase.
pub fn phase_name(phase: JobPhase) -> &'static str {
    match phase {
        JobPhase::Pending => "pending",
        JobPhase::PreparingModel => "preparing_model",
        JobPhase::Loading => "loading",
        JobPhase::Running => "running",
        JobPhase::Finishing => "finishing",
        JobPhase::Succeeded => "succeeded",
        JobPhase::Failed => "failed",
        JobPhase::Cancelled => "cancelled",
    }
}

/// The snake_case name the database uses for a failure kind.
pub fn failure_name(kind: FailureKind) -> &'static str {
    match kind {
        FailureKind::WorkerCrash => "worker_crash",
        FailureKind::OutOfMemory => "out_of_memory",
        FailureKind::Timeout => "timeout",
        FailureKind::ModelIntegrity => "model_integrity",
        FailureKind::LicenseMissing => "license_missing",
        FailureKind::SecurityRejected => "security_rejected",
        FailureKind::InvalidRequest => "invalid_request",
        FailureKind::DatabaseUnavailable => "database_unavailable",
    }
}

/// Every phase, for the test that keeps the database's table and the Job Manager's equal.
pub const ALL_PHASES: [JobPhase; 8] = [
    JobPhase::Pending,
    JobPhase::PreparingModel,
    JobPhase::Loading,
    JobPhase::Running,
    JobPhase::Finishing,
    JobPhase::Succeeded,
    JobPhase::Failed,
    JobPhase::Cancelled,
];

/// A point of a run, for the kill-point tests: the runner stops *before* it does this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// After the claim (`preparing_model`), before the licence check.
    Licence,
    /// Before the move to `loading` and the worker start.
    Start,
    /// After the worker is up, before the move to `running`.
    Run,
    /// After the result, before the move to `finishing`.
    Finish,
}

/// One job to run: the spec and what the worker needs.
#[derive(Clone)]
pub struct JobRun {
    /// The `cfa4-tasks` task the job belongs to (the AI job row must exist: `AiStore::put_job`).
    pub task_id: String,
    pub profile: JobProfile,
    /// The project the user accepted the model's terms for (`ai.license_acceptance`).
    pub project_ref: String,
    pub worker: WorkerCommand,
    pub timeouts: Timeouts,
    /// How long the run may take.
    pub deadline: Duration,
    /// The worker's input: a JSON object. The runner sets `modelSha256` and `licenseAccepted`
    /// itself; whatever the caller put under those names is replaced.
    pub input: Value,
    /// Set it to cancel the run.
    pub cancel: Arc<AtomicBool>,
}

/// Hears what a running worker says beside its result: how far it is, and the text of a failure
/// (the database keeps only the failure's kind).
pub trait RunWatch: Send + Sync {
    /// Thousandths done.
    fn progress(&self, permille: u32);
    /// The worker or its supervisor failed, with this explanation.
    fn failed(&self, detail: &str);
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Finished {
    Succeeded(Value),
    Cancelled,
    Failed(FailureKind),
    /// Another caller already claimed this attempt (or the job is past `pending`); nothing was done.
    AlreadyClaimed {
        phase: String,
    },
}

#[derive(Debug)]
pub enum RunnerError {
    /// The database refused or was unreachable. The job stays in the phase the database last saw.
    Store(StoreError),
    /// The spec or the input is not valid; nothing was started.
    Invalid(String),
    /// No AI job row for the task.
    NoJob,
    /// A kill-point was hit (tests only).
    Stopped(Step),
}

impl std::fmt::Display for RunnerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunnerError::Store(e) => write!(f, "database: {e}"),
            RunnerError::Invalid(d) => write!(f, "invalid job: {d}"),
            RunnerError::NoJob => write!(f, "no AI job for the task"),
            RunnerError::Stopped(s) => write!(f, "stopped before {s:?}"),
        }
    }
}

impl std::error::Error for RunnerError {}

impl From<StoreError> for RunnerError {
    fn from(e: StoreError) -> Self {
        RunnerError::Store(e)
    }
}

impl From<ClassError> for RunnerError {
    fn from(e: ClassError) -> Self {
        RunnerError::Invalid(e.to_string())
    }
}

/// What [`Runner::recover`] did with one job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recovered {
    pub task_id: String,
    /// The phase the job was left in.
    pub was: String,
    /// A new attempt was opened (`pending` again).
    pub restarted: bool,
}

#[derive(Clone)]
pub struct Runner {
    store: AiStore,
    /// Tests only: stop (return [`RunnerError::Stopped`]) before this step.
    pub stop_before: Option<Step>,
}

impl Runner {
    pub fn new(store: AiStore) -> Self {
        Runner { store, stop_before: None }
    }

    fn hit(&self, step: Step) -> Result<(), RunnerError> {
        if self.stop_before == Some(step) { Err(RunnerError::Stopped(step)) } else { Ok(()) }
    }

    async fn advance(&self, task: &str, from: JobPhase, to: JobPhase, failure: Option<FailureKind>) -> Result<PhaseResult, RunnerError> {
        Ok(self.store.advance_phase(task, phase_name(from), phase_name(to), failure.map(failure_name)).await?)
    }

    /// Move a job we own; a refused change here means someone else moved it, which must not happen
    /// after the claim, so it is reported as an error instead of being ignored.
    async fn step(&self, task: &str, from: JobPhase, to: JobPhase, failure: Option<FailureKind>) -> Result<(), RunnerError> {
        match self.advance(task, from, to, failure).await? {
            PhaseResult::Changed(_) => Ok(()),
            PhaseResult::Stale { current } => Err(RunnerError::Invalid(format!("the job is in `{current}`, not `{}`", phase_name(from)))),
            PhaseResult::NoJob => Err(RunnerError::NoJob),
        }
    }

    async fn fail(&self, task: &str, from: JobPhase, kind: FailureKind) -> Result<Finished, RunnerError> {
        self.step(task, from, JobPhase::Failed, Some(kind)).await?;
        Ok(Finished::Failed(kind))
    }

    /// Run one attempt of a job from `pending` to an end phase.
    pub async fn run(&self, job: JobRun) -> Result<Finished, RunnerError> {
        self.run_watched(job, None).await
    }

    /// [`Runner::run`], telling `watch` the progress and the text of a failure.
    pub async fn run_watched(&self, job: JobRun, watch: Option<Arc<dyn RunWatch>>) -> Result<Finished, RunnerError> {
        let key = job.profile.cache_key()?;
        let Value::Object(input) = &job.input else {
            return Err(RunnerError::Invalid("the worker input must be a JSON object".into()));
        };
        if !self.store.set_job_profile(&job.task_id, class_name(job.profile.class), &key).await? {
            return Err(RunnerError::NoJob);
        }
        // The claim: one winner per attempt.
        match self.advance(&job.task_id, JobPhase::Pending, JobPhase::PreparingModel, None).await? {
            PhaseResult::Changed(_) => {}
            PhaseResult::Stale { current } => return Ok(Finished::AlreadyClaimed { phase: current }),
            PhaseResult::NoJob => return Err(RunnerError::NoJob),
        }
        self.hit(Step::Licence)?;
        let task = job.task_id.as_str();
        if !self.store.license_accepted(&job.profile.implementation, &job.profile.model_sha256, &job.project_ref).await? {
            return self.fail(task, JobPhase::PreparingModel, FailureKind::LicenseMissing).await;
        }
        self.hit(Step::Start)?;
        self.step(task, JobPhase::PreparingModel, JobPhase::Loading, None).await?;
        let (cmd, timeouts) = (job.worker.clone(), job.timeouts);
        let started = tokio::task::spawn_blocking(move || Worker::start(&cmd, timeouts)).await;
        let mut worker = match started {
            Ok(Ok(w)) => w,
            Ok(Err(f)) => {
                if let Some(watch) = &watch {
                    watch.failed(&f.detail);
                }
                return self.fail(task, JobPhase::Loading, f.kind).await;
            }
            Err(_) => return self.fail(task, JobPhase::Loading, FailureKind::WorkerCrash).await,
        };
        self.hit(Step::Run)?;
        self.step(task, JobPhase::Loading, JobPhase::Running, None).await?;
        let mut input: Map<String, Value> = input.clone();
        input.insert("modelSha256".into(), Value::String(job.profile.model_sha256.clone()));
        input.insert("licenseAccepted".into(), Value::Bool(true));
        let request = RunRequest { job_id: job.task_id.clone(), seed: job.profile.seed, params: job.profile.params.clone(), input: Value::Object(input) };
        let (cancel, deadline) = (job.cancel.clone(), job.deadline);
        let heard = watch.clone();
        let ran = tokio::task::spawn_blocking(move || {
            let outcome = worker.run(&request, deadline, &cancel, |permille| {
                if let Some(watch) = &heard {
                    watch.progress(permille);
                }
            });
            worker.shutdown();
            outcome
        })
        .await;
        let outcome: Result<RunOutcome, WorkerFailure> = match ran {
            Ok(o) => o,
            Err(_) => Err(WorkerFailure { kind: FailureKind::WorkerCrash, detail: "the run task was lost".into() }),
        };
        match outcome {
            Ok(RunOutcome::Done(value)) => {
                self.hit(Step::Finish)?;
                self.step(task, JobPhase::Running, JobPhase::Finishing, None).await?;
                self.step(task, JobPhase::Finishing, JobPhase::Succeeded, None).await?;
                Ok(Finished::Succeeded(value))
            }
            Ok(RunOutcome::Cancelled) => {
                self.step(task, JobPhase::Running, JobPhase::Cancelled, None).await?;
                Ok(Finished::Cancelled)
            }
            Err(f) => {
                if let Some(watch) = &watch {
                    watch.failed(&f.detail);
                }
                self.fail(task, JobPhase::Running, f.kind).await
            }
        }
    }

    /// After a restart of CFA4 (or of the database): settle every job a vanished supervisor left
    /// in the middle. Each one fails as `worker_crash` (recorded), and is opened as a new attempt
    /// when that is allowed. Jobs that another recovery pass moved in the meantime are skipped.
    pub async fn recover(&self) -> Result<Vec<Recovered>, RunnerError> {
        let mut out = Vec::new();
        for (task, phase) in self.store.unfinished_jobs().await? {
            let Some(from) = ALL_PHASES.iter().copied().find(|p| phase_name(*p) == phase) else { continue };
            match self.advance(&task, from, JobPhase::Failed, Some(FailureKind::WorkerCrash)).await? {
                PhaseResult::Changed(_) => {}
                PhaseResult::Stale { .. } | PhaseResult::NoJob => continue,
            }
            let max = i32::try_from(MAX_ATTEMPTS).unwrap_or(1);
            let restarted = FailureKind::WorkerCrash.retryable() && matches!(self.store.restart_job(&task, max).await, Ok(PhaseResult::Changed(_)));
            out.push(Recovered { task_id: task, was: phase, restarted });
        }
        Ok(out)
    }
}

fn class_name(class: JobClass) -> &'static str {
    match class {
        JobClass::Preview => "preview",
        JobClass::Background => "background",
        JobClass::Final => "final",
    }
}

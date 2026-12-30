// SPDX-License-Identifier: GPL-3.0-or-later
//! The live [`AiJobSink`] (N3d): where a job the workforce delegates is written to the `ai` schema and run.
//!
//! `cfa4-workforce-ai` (L4) turns a validated Director request into an [`AiJobSpec`] and hands it to an
//! [`AiJobSink`]; this is the sink that lives on the runner side (L5). It does three things and nothing else:
//!
//! 1. asks a [`JobResolver`] for what the spec does not carry (model hash, input hash, resources, worker command,
//!    project, input). A job the resolver cannot describe is **rejected**, never guessed; the class and the seed the
//!    request named must be the ones the resolver's profile has;
//! 2. writes the `ai.job` row (`AiStore::put_job`); a task the database already holds is the same job again and is
//!    not run a second time, except a job still `pending` that this sink does not know (left behind by a restart),
//!    which is picked up again (the claim in [`Runner::run`] keeps it to one start per attempt);
//! 3. runs it with the [`Runner`], at most `max_active` at a time (default 1, the runner's "one worker at a time");
//!    a job that finds all slots taken is stored, queued in order and answered [`SinkOutcome::Waiting`].
//!
//! Rules that hold here:
//! - Only the runner retries an AI job; this sink never submits a job twice and never re-runs a failed one.
//! - `submit` is synchronous (the port is) and blocks on the database; it must not be called from a task of the
//!   runtime that runs the jobs. Called from inside one, it answers `Rejected` (a refusal that is not remembered by
//!   the adapter, so the step can be sent again) and does nothing.
//! - Every database error is an answer, never a panic; a run task that is lost is recorded as an error value.
//! - The outcome of a run is in the database (`ai.job` phase and failure); [`LiveAiJobSink::with_observer`] lets the
//!   caller see it too (for example the provenance connector, N10).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use cfa4_ai_jobs::{AiJobSpec, JobClass, JobProfile};
use cfa4_ai_store::{AiStore, NewAiJob};
use cfa4_ai_workers::{Timeouts, WorkerCommand};
use cfa4_workforce_ai::ai_job::{AiJobSink, JobExtras, SinkOutcome};
use serde_json::Value;
use tokio::runtime::Handle;

use crate::{Finished, JobRun, Runner, RunnerError};

/// Most jobs that wait for a free slot; further jobs are rejected (bounded memory).
pub const MAX_QUEUED: usize = 256;

/// Everything a job needs that the [`AiJobSpec`] and [`JobExtras`] do not carry.
#[derive(Clone)]
pub struct ResolvedJob {
    pub profile: JobProfile,
    /// The project the user accepted the model's terms for (`ai.license_acceptance`).
    pub project_ref: String,
    pub worker: WorkerCommand,
    pub timeouts: Timeouts,
    /// How long one run may take.
    pub deadline: Duration,
    /// The worker's input: a JSON object.
    pub input: Value,
}

/// Describes a delegated job. `Err(reason)`: the job cannot be described, so it is rejected.
///
/// The resolver also applies `extras.device` (for example the worker's environment); the sink does not interpret it.
pub trait JobResolver: Send {
    fn resolve(&self, spec: &AiJobSpec, extras: &JobExtras) -> Result<ResolvedJob, String>;
}

/// Called once per finished run, from the task that ran it.
pub type Observer = Arc<dyn Fn(&str, &Result<Finished, RunnerError>) + Send + Sync>;

#[derive(Default)]
struct State {
    active: usize,
    queue: VecDeque<JobRun>,
    /// Task id of every job that is running or queued here, with its cancel flag.
    known: HashMap<String, Arc<AtomicBool>>,
}

struct Shared {
    state: Mutex<State>,
    observer: Option<Observer>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A run is over: forget the job and hand back the next queued one (the slot stays taken), or free the slot.
    fn finish(&self, task_id: &str) -> Option<JobRun> {
        let mut state = self.lock();
        state.known.remove(task_id);
        let next = state.queue.pop_front();
        if next.is_none() {
            state.active = state.active.saturating_sub(1);
        }
        next
    }
}

/// The live sink (see the module docs).
pub struct LiveAiJobSink<R: JobResolver> {
    handle: Handle,
    runner: Runner,
    store: AiStore,
    resolver: R,
    max_active: usize,
    shared: Arc<Shared>,
}

impl<R: JobResolver> LiveAiJobSink<R> {
    /// `handle` is the runtime the jobs run on; the sink is called from outside it.
    pub fn new(handle: Handle, store: AiStore, resolver: R) -> Self {
        Self::build(handle, store, resolver, None)
    }

    /// Like [`Self::new`], with a callback for every finished run.
    pub fn with_observer(handle: Handle, store: AiStore, resolver: R, observer: Observer) -> Self {
        Self::build(handle, store, resolver, Some(observer))
    }

    fn build(handle: Handle, store: AiStore, resolver: R, observer: Option<Observer>) -> Self {
        let runner = Runner::new(store.clone());
        Self { handle, runner, store, resolver, max_active: 1, shared: Arc::new(Shared { state: Mutex::new(State::default()), observer }) }
    }

    /// How many jobs may run at once (at least 1).
    #[must_use]
    pub fn with_max_active(mut self, n: usize) -> Self {
        self.max_active = n.max(1);
        self
    }

    /// Jobs running now and jobs waiting for a slot.
    pub fn load(&self) -> (usize, usize) {
        let state = self.shared.lock();
        (state.active, state.queue.len())
    }

    /// Ask a running or queued job to stop (the runner records the end). `false`: this sink does not know the task.
    pub fn cancel(&self, task_id: &str) -> bool {
        match self.shared.lock().known.get(task_id) {
            Some(flag) => {
                flag.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    /// Ask every job of this sink to stop.
    pub fn cancel_all(&self) -> usize {
        let state = self.shared.lock();
        for flag in state.known.values() {
            flag.store(true, Ordering::SeqCst);
        }
        state.known.len()
    }

    fn rejected(reason: impl Into<String>) -> SinkOutcome {
        SinkOutcome::Rejected { reason: reason.into() }
    }

    /// Run `first` and then whatever is queued behind it, on the runtime. The slot is already counted.
    fn drive(&self, first: JobRun) {
        let (runner, shared, handle) = (self.runner.clone(), self.shared.clone(), self.handle.clone());
        self.handle.spawn(async move {
            let mut next = Some(first);
            while let Some(job) = next.take() {
                let task_id = job.task_id.clone();
                let runner = runner.clone();
                // A panic inside the run must not keep the slot: it comes back as an error value.
                let result = match handle.spawn(async move { runner.run(job).await }).await {
                    Ok(r) => r,
                    Err(_) => Err(RunnerError::Invalid("the run task was lost".into())),
                };
                if let Some(observer) = &shared.observer {
                    observer(&task_id, &result);
                }
                next = shared.finish(&task_id);
            }
        });
    }

    /// Queue the job or start it. Called with the job already in the database.
    fn schedule(&self, job: JobRun) -> SinkOutcome {
        let mut state = self.shared.lock();
        if state.known.contains_key(&job.task_id) {
            return SinkOutcome::Accepted;
        }
        state.known.insert(job.task_id.clone(), job.cancel.clone());
        if state.active < self.max_active {
            state.active += 1;
            drop(state);
            self.drive(job);
            SinkOutcome::Accepted
        } else {
            state.queue.push_back(job);
            SinkOutcome::Waiting { reason: format!("all {} runner slot(s) are busy; {} job(s) queued", self.max_active, state.queue.len()) }
        }
    }
}

/// The profile must be the job the request named; a contradiction is a refusal, not a silent correction.
fn check_profile(spec: &AiJobSpec, extras: &JobExtras, profile: &JobProfile) -> Result<(), String> {
    if profile.capability != spec.capability || profile.implementation != spec.implementation {
        return Err("the resolved profile names another capability or implementation".into());
    }
    if let Some(seed) = extras.seed
        && profile.seed != seed
    {
        return Err("the resolved profile has another seed than the request".into());
    }
    if let Some(class) = extras.job_class.as_deref() {
        let wanted = match class {
            "interactive" | "speculative" => JobClass::Preview,
            "background" => JobClass::Background,
            "finalRender" => JobClass::Final,
            _ => return Err(format!("unknown job class `{class}`")),
        };
        if profile.class != wanted {
            return Err("the resolved profile has another job class than the request".into());
        }
    }
    Ok(())
}

impl<R: JobResolver> AiJobSink for LiveAiJobSink<R> {
    fn submit(&mut self, spec: AiJobSpec, extras: JobExtras) -> SinkOutcome {
        if Handle::try_current().is_ok() {
            return Self::rejected("the live sink blocks on the database and must not be called from inside the runtime");
        }
        let Some((_, uuid, _)) = AiJobSpec::parse_task_id(&spec.task_id) else {
            return Self::rejected("the task id is not `<prefix>-<uuid>-<n>`");
        };
        let resolved = match self.resolver.resolve(&spec, &extras) {
            Ok(r) => r,
            Err(reason) => return Self::rejected(reason),
        };
        if let Err(reason) = check_profile(&spec, &extras, &resolved.profile) {
            return Self::rejected(reason);
        }
        if self.shared.lock().queue.len() >= MAX_QUEUED {
            return Self::rejected("too many jobs are waiting for a runner slot");
        }
        let task_id = spec.task_id.clone();
        let store = self.store.clone();
        let stored: Result<bool, String> = self.handle.block_on(async move {
            // `true`: this call must run the job (it is new, or a `pending` job nobody here runs).
            match store.job_for_task(&task_id).await.map_err(|e| format!("database: {e}"))? {
                Some(_) => {
                    let state = store.job_state(&task_id).await.map_err(|e| format!("database: {e}"))?;
                    Ok(state.is_some_and(|s| s.phase == "pending"))
                }
                None => {
                    let new = NewAiJob {
                        id: uuid,
                        task_id,
                        capability: spec.capability.clone(),
                        implementation: spec.implementation.clone(),
                        route_decision: spec.route_decision.clone(),
                    };
                    store.put_job(&new).await.map_err(|e| format!("database: {e}"))?;
                    Ok(true)
                }
            }
        });
        match stored {
            Err(reason) => Self::rejected(reason),
            Ok(false) => SinkOutcome::Accepted,
            Ok(true) => self.schedule(JobRun {
                task_id: spec.task_id,
                profile: resolved.profile,
                project_ref: resolved.project_ref,
                worker: resolved.worker,
                timeouts: resolved.timeouts,
                deadline: resolved.deadline,
                input: resolved.input,
                cancel: Arc::new(AtomicBool::new(false)),
            }),
        }
    }
}

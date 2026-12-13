//! One training run: the state machine around a worker process.
//!
//! The session starts a worker (fresh, or from a verified checkpoint), turns what the worker says
//! into [`Event`]s, commits checkpoints through the [`RunDir`], and enforces the order of things:
//! a pause is answered by a checkpoint of the same step before `paused`, a run is complete only
//! when the last checkpoint is there, and a stopped or killed run never leaves a checkpoint that
//! looks valid but is not.

use std::time::{Duration, Instant};

use serde_json::Value;

use crate::checkpoint::{Checkpoint, RunDir};
use crate::error::TrainError;
use crate::protocol::{FromWorker, PROTOCOL, StartSpec, ToWorker};
use crate::supervisor::{Worker, WorkerCommand};

/// The states of a run (plan section 9: pause, resume, stop).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    Running,
    /// Pause requested: the worker is writing its checkpoint.
    Pausing,
    Paused,
    /// Stop requested: the worker leaves without a checkpoint.
    Stopping,
    Stopped,
    Completed,
    Failed,
}

/// What a run needs.
#[derive(Clone, Debug)]
pub struct SessionConfig {
    pub worker: WorkerCommand,
    pub run_dir: std::path::PathBuf,
    pub job_id: String,
    pub run_id: String,
    pub seed: u64,
    pub total_steps: u64,
    pub checkpoint_every: u64,
    pub params: Value,
    /// How long the worker may take to say `ready`.
    pub handshake_timeout: Duration,
    /// The longest silence of a running worker before it is killed.
    pub idle_timeout: Duration,
}

/// What a run reports.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Progress {
        step: u64,
        total_steps: u64,
        loss: f64,
        lr: f64,
        tokens_per_s: f64,
    },
    /// A verified, committed checkpoint.
    Checkpoint(Checkpoint),
    Paused {
        step: u64,
    },
    Finished {
        step: u64,
    },
    Stopped,
    Failed {
        code: String,
        message: String,
        retryable: bool,
    },
}

/// A run in progress.
pub struct TrainSession {
    worker: Worker,
    dir: RunDir,
    state: RunState,
    total_steps: u64,
    last_checkpoint: Option<u64>,
    idle_timeout: Duration,
    last_seen: Instant,
}

impl TrainSession {
    /// Start a run. With `resume` the checkpoint is verified (SHA-256) first and the worker
    /// continues from it; leftover `*.part` files of an earlier crash are removed.
    pub fn start(config: &SessionConfig, resume: Option<&Checkpoint>) -> Result<Self, TrainError> {
        if config.total_steps == 0 || config.checkpoint_every == 0 {
            return Err(TrainError::State("total_steps and checkpoint_every must be at least 1".into()));
        }
        let dir = RunDir::create(&config.run_dir)?;
        dir.sweep_parts()?;
        let resume_from = match resume {
            Some(c) => {
                if c.step > config.total_steps {
                    return Err(TrainError::checkpoint("checkpoint is beyond the end of the run"));
                }
                c.verify()?;
                Some(c.resume_from()?)
            }
            None => None,
        };
        let mut worker = Worker::spawn(&config.worker)?;
        worker.send(&ToWorker::Hello { protocol: PROTOCOL })?;
        let deadline = Instant::now() + config.handshake_timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(TrainError::Timeout("the worker did not say ready".into()));
            }
            match worker.recv(left)? {
                Some(FromWorker::Ready { protocol, .. }) if protocol == PROTOCOL => break,
                Some(FromWorker::Ready { protocol, .. }) => {
                    return Err(TrainError::protocol(format!("worker speaks protocol {protocol}, the core {PROTOCOL}")));
                }
                Some(FromWorker::Error { code, message, .. }) => return Err(TrainError::Worker(format!("{code}: {message}"))),
                Some(_) => return Err(TrainError::protocol("first message was not ready")),
                None => {}
            }
        }
        let out_dir = dir.path().to_str().ok_or_else(|| TrainError::State("run directory is not UTF-8".into()))?.to_owned();
        worker.send(&ToWorker::Start(Box::new(StartSpec {
            job_id: config.job_id.clone(),
            run_id: config.run_id.clone(),
            seed: config.seed,
            total_steps: config.total_steps,
            checkpoint_every: config.checkpoint_every,
            out_dir,
            params: config.params.clone(),
            resume: resume_from,
        })))?;
        Ok(Self {
            worker,
            dir,
            state: RunState::Running,
            total_steps: config.total_steps,
            last_checkpoint: resume.map(|c| c.step),
            idle_timeout: config.idle_timeout,
            last_seen: Instant::now(),
        })
    }

    pub fn state(&self) -> RunState {
        self.state
    }

    pub fn run_dir(&self) -> &RunDir {
        &self.dir
    }

    /// Ask the worker to checkpoint and pause.
    pub fn request_pause(&mut self) -> Result<(), TrainError> {
        self.require(RunState::Running, "pause")?;
        self.worker.send(&ToWorker::Pause)?;
        self.state = RunState::Pausing;
        Ok(())
    }

    /// Ask for a checkpoint now; the run keeps going.
    pub fn request_checkpoint(&mut self) -> Result<(), TrainError> {
        self.require(RunState::Running, "save a checkpoint")?;
        self.worker.send(&ToWorker::SaveCheckpoint)
    }

    /// Ask the worker to stop without a checkpoint.
    pub fn request_stop(&mut self) -> Result<(), TrainError> {
        if !matches!(self.state, RunState::Running | RunState::Pausing) {
            return Err(TrainError::State(format!("cannot stop a run that is {:?}", self.state)));
        }
        self.worker.send(&ToWorker::Stop)?;
        self.state = RunState::Stopping;
        Ok(())
    }

    /// Kill the worker at once. Committed checkpoints stay valid; half-written ones are never valid.
    pub fn kill(&mut self) {
        self.worker.kill();
        if !matches!(self.state, RunState::Completed | RunState::Paused | RunState::Failed) {
            self.state = RunState::Stopped;
        }
    }

    fn require(&self, wanted: RunState, what: &str) -> Result<(), TrainError> {
        if self.state == wanted { Ok(()) } else { Err(TrainError::State(format!("cannot {what} while the run is {:?}", self.state))) }
    }

    /// The next event, or `Ok(None)` when nothing happened within `timeout`. A worker that stays
    /// silent longer than the idle timeout is killed and the run fails.
    pub fn next_event(&mut self, timeout: Duration) -> Result<Option<Event>, TrainError> {
        if matches!(self.state, RunState::Paused | RunState::Stopped | RunState::Completed | RunState::Failed) {
            return Err(TrainError::State(format!("the run is {:?}", self.state)));
        }
        let message = match self.worker.recv(timeout) {
            Ok(Some(m)) => m,
            Ok(None) => {
                if self.last_seen.elapsed() > self.idle_timeout {
                    self.fail_hard();
                    return Err(TrainError::Timeout("the worker went silent".into()));
                }
                return Ok(None);
            }
            Err(e) => {
                if self.state == RunState::Stopping {
                    self.state = RunState::Stopped;
                    return Ok(Some(Event::Stopped));
                }
                self.fail_hard();
                return Err(e);
            }
        };
        self.last_seen = Instant::now();
        match self.handle(message) {
            Ok(event) => Ok(Some(event)),
            Err(e) => {
                self.fail_hard();
                Err(e)
            }
        }
    }

    fn fail_hard(&mut self) {
        self.worker.kill();
        self.state = RunState::Failed;
    }

    fn handle(&mut self, message: FromWorker) -> Result<Event, TrainError> {
        match message {
            FromWorker::Progress { step, total_steps, loss, lr, tokens_per_s } => {
                if total_steps != self.total_steps {
                    return Err(TrainError::protocol("worker changed total_steps"));
                }
                Ok(Event::Progress { step, total_steps, loss, lr, tokens_per_s })
            }
            FromWorker::CheckpointWritten { step, weights_file, optimizer_file } => {
                if step > self.total_steps || self.last_checkpoint.is_some_and(|last| step < last) {
                    return Err(TrainError::protocol("checkpoint step is out of order"));
                }
                let checkpoint = self.dir.promote(step, &weights_file, optimizer_file.as_deref())?;
                self.last_checkpoint = Some(step);
                Ok(Event::Checkpoint(checkpoint))
            }
            FromWorker::Paused { step } => {
                if self.state != RunState::Pausing || self.last_checkpoint != Some(step) {
                    return Err(TrainError::protocol("paused without a pause request or without its checkpoint"));
                }
                self.state = RunState::Paused;
                self.worker.finish(Duration::from_secs(5));
                Ok(Event::Paused { step })
            }
            FromWorker::Finished { step } => {
                if step != self.total_steps || self.last_checkpoint != Some(step) {
                    return Err(TrainError::protocol("finished without the last checkpoint"));
                }
                self.state = RunState::Completed;
                self.worker.finish(Duration::from_secs(5));
                Ok(Event::Finished { step })
            }
            FromWorker::Error { code, message, retryable } => {
                self.fail_hard();
                Ok(Event::Failed { code, message, retryable })
            }
            FromWorker::Ready { .. } => Err(TrainError::protocol("ready twice")),
        }
    }
}

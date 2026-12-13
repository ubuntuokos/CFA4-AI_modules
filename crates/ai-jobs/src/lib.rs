//! CFA4 AI job manager core (AI-F2, work package WP1; layer L2, no UI, no FFI, no network, no
//! `unsafe`, no storage, no process).
//!
//! `cfa4-tasks` owns the queue, the leases and the resources. This crate adds what is AI-only
//! (ADR-0008 §3, S2/S3 supplement):
//!
//! - [`JobSpec`]: what to run. The **three S3 job classes** ([`JobClass`]: preview, background,
//!   final) are a class and a quality profile of the one job store, not a separate system. Seed
//!   and parameters are pinned in every class; the [`JobSpec::cache_key`] covers the class, so a
//!   preview result can never be taken for (or overwrite) a final one.
//! - [`AiPhase`]: the AI sub-phases (`preparing_model`, `loading`, ...) on top of the task states,
//!   with a checked [`AiPhase::can_follow`] and a bounded [`AiJob`] history.
//! - [`FailureKind`]: why a job failed, and whether the Job Manager may start it again
//!   ([`FailureKind::retryable`]); integrity, licence and security failures never are.
//!
//! Hostile input: every text and number is bounded and checked ([`JobSpec::validate`]); nothing
//! here panics.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use cfa4_route::Vendor;
use cfa4_tasks::{Class, GpuRequest, MissedStart, NewTask, Priority, Request, StartMode, UtcMs};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Longest accepted capability, implementation or id text.
pub const MAX_TEXT: usize = 128;
/// Largest accepted parameter document, in its canonical form.
pub const MAX_PARAMS_BYTES: usize = 64 * 1024;
/// Deepest accepted parameter nesting.
pub const MAX_PARAMS_DEPTH: usize = 16;
/// At most this many phase changes are kept per job (the oldest are dropped first).
pub const MAX_HISTORY: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JobError {
    #[error("invalid job: {0}")]
    Invalid(String),
    #[error("phase change {from:?} -> {to:?} is not allowed")]
    BadTransition { from: AiPhase, to: AiPhase },
}

/// The three processing classes (S3). Each maps to one `cfa4-tasks` class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum JobClass {
    /// Quick, lower quality, the user is waiting on it; may be thrown away.
    Preview,
    /// Full quality in the background, started by the user.
    Background,
    /// The reproducible result that goes into the final render.
    Final,
}

impl JobClass {
    /// The queue class this job class runs in.
    pub fn task_class(self) -> Class {
        match self {
            JobClass::Preview => Class::Interactive,
            JobClass::Background => Class::Background,
            JobClass::Final => Class::FinalRender,
        }
    }

    /// The user priority the class starts with.
    pub fn priority(self) -> Priority {
        match self {
            JobClass::Preview => Priority::High,
            JobClass::Background | JobClass::Final => Priority::Normal,
        }
    }

    /// Whether the result must be bit-for-bit reproducible from the spec (S3: the final class).
    pub fn reproducible(self) -> bool {
        matches!(self, JobClass::Final)
    }

    fn tag(self) -> &'static str {
        match self {
            JobClass::Preview => "preview",
            JobClass::Background => "background",
            JobClass::Final => "final",
        }
    }
}

/// What to run. Everything that can change the result is here, so the cache key can cover it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobSpec {
    /// The capability (`audio.align.en`).
    pub capability: String,
    /// The chosen implementation (`wav2vec2-base-960h-onnx`).
    pub implementation: String,
    pub class: JobClass,
    /// Pinned in every class (S3). The caller chooses it; this crate never invents one.
    pub seed: u64,
    /// Capability parameters, pinned. Floats are allowed; `null` is not a way to say "default".
    pub params: Value,
    /// SHA-256 of the model weights (64 lowercase hex).
    pub model_sha256: String,
    /// SHA-256 over the input media/text (64 lowercase hex), made by the caller.
    pub input_sha256: String,
    pub ram_bytes: u64,
    pub cpu_milli: u64,
    /// VRAM need; `None`: CPU only.
    pub vram_bytes: Option<u64>,
    /// Only GPUs of this vendor (the runtime's), `None`: any.
    #[serde(default)]
    pub vendor: Option<Vendor>,
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn check_text(field: &str, s: &str) -> Result<(), JobError> {
    if s.is_empty() || s.len() > MAX_TEXT || s.chars().any(char::is_control) {
        return Err(JobError::Invalid(format!("{field} must be 1..={MAX_TEXT} characters without control characters")));
    }
    Ok(())
}

fn depth_ok(v: &Value, depth: usize) -> bool {
    if depth > MAX_PARAMS_DEPTH {
        return false;
    }
    match v {
        Value::Array(a) => a.iter().all(|x| depth_ok(x, depth + 1)),
        Value::Object(o) => o.values().all(|x| depth_ok(x, depth + 1)),
        _ => true,
    }
}

/// Canonical JSON: object keys sorted, no whitespace. Same value, same bytes.
fn canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String((*k).clone()).to_string());
                out.push(':');
                if let Some(x) = o.get(*k) {
                    canonical(x, out);
                }
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(x, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

impl JobSpec {
    /// Checks every field; a spec that fails is never queued.
    pub fn validate(&self) -> Result<(), JobError> {
        check_text("capability", &self.capability)?;
        check_text("implementation", &self.implementation)?;
        if !is_sha256(&self.model_sha256) {
            return Err(JobError::Invalid("modelSha256 must be 64 lowercase hex characters".into()));
        }
        if !is_sha256(&self.input_sha256) {
            return Err(JobError::Invalid("inputSha256 must be 64 lowercase hex characters".into()));
        }
        if !self.params.is_object() {
            return Err(JobError::Invalid("params must be a JSON object (use {} for none)".into()));
        }
        if !depth_ok(&self.params, 0) {
            return Err(JobError::Invalid(format!("params nest deeper than {MAX_PARAMS_DEPTH}")));
        }
        let mut text = String::new();
        canonical(&self.params, &mut text);
        if text.len() > MAX_PARAMS_BYTES {
            return Err(JobError::Invalid(format!("params are larger than {MAX_PARAMS_BYTES} bytes")));
        }
        if self.ram_bytes == 0 {
            return Err(JobError::Invalid("ramBytes must be above zero".into()));
        }
        if self.cpu_milli == 0 {
            return Err(JobError::Invalid("cpuMilli must be above zero".into()));
        }
        if self.vram_bytes == Some(0) {
            return Err(JobError::Invalid("vramBytes must be above zero or absent".into()));
        }
        Ok(())
    }

    /// The content address of the result: capability, implementation, **class**, seed, params,
    /// model weights and input. Equal keys mean the same result; a preview and a final never
    /// share a key. The spec is validated first.
    pub fn cache_key(&self) -> Result<String, JobError> {
        self.validate()?;
        let mut params = String::new();
        canonical(&self.params, &mut params);
        let mut h = Sha256::new();
        for part in [
            "cfa4-ai-job-v1",
            &self.capability,
            &self.implementation,
            self.class.tag(),
            &self.seed.to_string(),
            &params,
            &self.model_sha256,
            &self.input_sha256,
        ] {
            h.update((part.len() as u64).to_be_bytes());
            h.update(part.as_bytes());
        }
        Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }

    /// The queue task for this job. AI jobs are not resumable: after a lapsed lease the Job Manager
    /// decides (at most once, `cfa4-tasks` exactly-once rule); the model hash is the batch key, so a
    /// batch loads the model once.
    pub fn new_task(&self, task_id: &str, start: StartMode) -> Result<NewTask, JobError> {
        self.validate()?;
        check_text("task id", task_id)?;
        Ok(NewTask {
            id: task_id.to_owned(),
            request: Request {
                class: self.class.task_class(),
                ram_bytes: self.ram_bytes,
                cpu_milli: self.cpu_milli,
                gpu: self.vram_bytes.map(|vram_bytes| GpuRequest { vram_bytes, node: None, vendor: self.vendor }),
            },
            priority: self.class.priority(),
            start,
            missed: MissedStart::AskUser,
            resumable: false,
            time_zone: None,
            batch_key: Some(self.model_sha256.clone()),
        })
    }
}

/// The AI phase of a job: the sub-phases the task states do not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiPhase {
    /// Submitted; the queue decides when it starts.
    Pending,
    /// Verifying the model files and the user's licence acceptance.
    PreparingModel,
    /// The worker is loading the model.
    Loading,
    Running,
    /// Result received; checking and storing it.
    Finishing,
    Succeeded,
    Failed,
    Cancelled,
}

impl AiPhase {
    pub fn is_terminal(self) -> bool {
        matches!(self, AiPhase::Succeeded | AiPhase::Failed | AiPhase::Cancelled)
    }

    /// Whether `self` may be followed by `next`. A terminal phase is final: a failed job is never
    /// "revived"; a retry is a new attempt of the queue task and starts at `Pending` only through
    /// [`AiJob::retry`].
    pub fn can_follow(self, next: AiPhase) -> bool {
        use AiPhase::*;
        if self.is_terminal() {
            return false;
        }
        matches!(
            (self, next),
            (Pending, PreparingModel | Cancelled | Failed)
                | (PreparingModel, Loading | Failed | Cancelled)
                | (Loading, Running | Failed | Cancelled)
                | (Running, Finishing | Failed | Cancelled)
                | (Finishing, Succeeded | Failed | Cancelled)
        )
    }
}

/// Why a job failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    WorkerCrash,
    OutOfMemory,
    Timeout,
    /// Hash mismatch, wrong format, quarantined model.
    ModelIntegrity,
    /// No user acceptance of the model's terms (never a silent fallback).
    LicenseMissing,
    SecurityRejected,
    InvalidRequest,
    /// PostgreSQL was unreachable.
    DatabaseUnavailable,
}

impl FailureKind {
    /// Whether the Job Manager may start the job again by its own policy (an idempotent,
    /// transient failure). The rest never repeats on its own (runtime plan §4.6).
    pub fn retryable(self) -> bool {
        matches!(self, FailureKind::WorkerCrash | FailureKind::Timeout | FailureKind::DatabaseUnavailable)
    }
}

/// One recorded phase change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhaseChange {
    pub from: AiPhase,
    pub to: AiPhase,
    pub at: UtcMs,
    pub failure: Option<FailureKind>,
}

/// A job in the Job Manager: the spec, the phase and a bounded history.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiJob {
    pub task_id: String,
    pub spec: JobSpec,
    pub phase: AiPhase,
    /// Starts so far, including the first.
    pub attempts: u32,
    pub failure: Option<FailureKind>,
    pub history: Vec<PhaseChange>,
}

/// At most this many automatic starts of one job.
pub const MAX_ATTEMPTS: u32 = 3;

impl AiJob {
    pub fn new(task_id: &str, spec: JobSpec) -> Result<Self, JobError> {
        spec.validate()?;
        check_text("task id", task_id)?;
        Ok(Self { task_id: task_id.to_owned(), spec, phase: AiPhase::Pending, attempts: 1, failure: None, history: Vec::new() })
    }

    fn push(&mut self, change: PhaseChange) {
        if self.history.len() >= MAX_HISTORY {
            self.history.remove(0);
        }
        self.history.push(change);
    }

    /// Moves to `to` (checked). `failure` is only taken for `Failed`.
    pub fn advance(&mut self, to: AiPhase, at: UtcMs, failure: Option<FailureKind>) -> Result<(), JobError> {
        if !self.phase.can_follow(to) {
            return Err(JobError::BadTransition { from: self.phase, to });
        }
        if to == AiPhase::Failed && failure.is_none() {
            return Err(JobError::Invalid("a failed job names its failure kind".into()));
        }
        let failure = if to == AiPhase::Failed { failure } else { None };
        let from = self.phase;
        self.phase = to;
        self.failure = failure;
        self.push(PhaseChange { from, to, at, failure });
        Ok(())
    }

    /// Whether the Job Manager may start this failed job again by its own policy.
    pub fn may_retry(&self) -> bool {
        self.phase == AiPhase::Failed && self.attempts < MAX_ATTEMPTS && self.failure.is_some_and(FailureKind::retryable)
    }

    /// A new attempt after a retryable failure: back to `Pending`, history kept.
    pub fn retry(&mut self, at: UtcMs) -> Result<(), JobError> {
        if !self.may_retry() {
            return Err(JobError::Invalid("this job may not be retried automatically".into()));
        }
        self.attempts += 1;
        let from = self.phase;
        self.phase = AiPhase::Pending;
        self.failure = None;
        self.push(PhaseChange { from, to: AiPhase::Pending, at, failure: None });
        Ok(())
    }
}

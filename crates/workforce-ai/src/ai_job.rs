// SPDX-License-Identifier: GPL-3.0-or-later
//! `AiJobDelegationPort` adapter (N3): turns a validated Director request into a `cfa4-ai-jobs` [`AiJobSpec`].
//!
//! The adapter is a pure join: it owns no database, runner or queue. The spec goes to an [`AiJobSink`], which is
//! the place that persists and runs the job (the live sink is wired separately, after the AI-F2 gate evidence).
//!
//! Rules that hold here:
//! - The task id is derived from the idempotency key, so the same request always names the same job; a repeated
//!   key never reaches the sink a second time ([`DelegationStatus::Accepted`] is returned again).
//! - `decision_digest` and the routing identity go into the existing `route_decision` field (no new job field).
//! - Class, seed, device and language travel beside the spec in [`JobExtras`]; they are never invented.
//! - Only the AI runner retries an AI job: this adapter never resubmits after a failure.

use std::collections::HashSet;

use cfa4_ai_jobs::AiJobSpec;
use cfa4_workforce::{AiJobDelegationPort, DelegatedAiJobRequest, DelegationAck, DelegationStatus, WorkforceError};
use serde_json::json;

/// Task id prefix of jobs created by the workforce.
pub const TASK_PREFIX: &str = "wf";
/// Most idempotency keys remembered by one adapter; further new keys are refused (bounded memory).
pub const MAX_REMEMBERED_KEYS: usize = 4096;

/// What a job carries beside its [`AiJobSpec`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobExtras {
    pub job_class: Option<String>,
    pub seed: Option<u64>,
    pub device: Option<u32>,
    pub language: Option<String>,
    pub idempotency_key: String,
}

/// The sink's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SinkOutcome {
    Accepted,
    Waiting { reason: String },
    Rejected { reason: String },
}

/// Persists and runs the job. Submitting the same spec twice must not run it twice.
pub trait AiJobSink {
    fn submit(&mut self, spec: AiJobSpec, extras: JobExtras) -> SinkOutcome;
}

/// The adapter.
pub struct AiJobDelegation<S: AiJobSink> {
    sink: S,
    seen: HashSet<String>,
}

impl<S: AiJobSink> AiJobDelegation<S> {
    pub fn new(sink: S) -> Self {
        Self { sink, seen: HashSet::new() }
    }

    /// The sink, for inspection.
    pub fn sink(&self) -> &S {
        &self.sink
    }
}

/// The job spec of a request. The task id is `wf-<uuid-shaped digest of the idempotency key>-1`.
pub fn spec_for(request: &DelegatedAiJobRequest) -> Result<AiJobSpec, WorkforceError> {
    request.validate()?;
    let digest = &request.idempotency_key;
    let uuid = format!(
        "{}-{}-{}-{}-{}",
        digest.get(0..8).unwrap_or(""),
        digest.get(8..12).unwrap_or(""),
        digest.get(12..16).unwrap_or(""),
        digest.get(16..20).unwrap_or(""),
        digest.get(20..32).unwrap_or("")
    );
    let task_id = AiJobSpec::make_task_id(TASK_PREFIX, &uuid, 1).map_err(|_| WorkforceError::Field("idempotency_key"))?;
    let route_decision = json!({
        "source": "workforce",
        "decisionDigest": request.decision_digest,
        "candidateId": request.selected_candidate_id,
        "workplanId": request.workplan_id,
        "stepId": request.step_id,
        "graphDigest": request.graph_digest,
    });
    let capability = job_capability(&request.capability)?;
    AiJobSpec::new(&capability, &request.implementation, &task_id, route_decision).map_err(|_| WorkforceError::Field("ai_job"))
}

/// The capability name of a job: a canonical id (`AU-037`) becomes the first alias of the capability map, because
/// `AiJobSpec` names are lower-case; an id the map does not know is refused. Any other name is used as it is.
fn job_capability(name: &str) -> Result<String, WorkforceError> {
    let is_id = matches!(name.as_bytes(), [b'A', b'I' | b'U', b'-', a, b, c] if a.is_ascii_digit() && b.is_ascii_digit() && c.is_ascii_digit());
    if is_id { crate::first_alias(name).ok_or(WorkforceError::Field("capability")) } else { Ok(name.to_owned()) }
}

impl<S: AiJobSink> AiJobDelegationPort for AiJobDelegation<S> {
    fn submit_ai_job(&mut self, request: &DelegatedAiJobRequest) -> Result<DelegationAck, WorkforceError> {
        let spec = spec_for(request)?;
        let ack = |status, reason: Option<String>| DelegationAck {
            subtask_id: request.step_id.clone(),
            idempotency_key: request.idempotency_key.clone(),
            status,
            reason,
        };
        if self.seen.contains(&request.idempotency_key) {
            return Ok(ack(DelegationStatus::Accepted, Some("duplicate idempotency key: not submitted again".to_owned())));
        }
        if self.seen.len() >= MAX_REMEMBERED_KEYS {
            return Ok(ack(DelegationStatus::Rejected, Some("too many delegated jobs remembered".to_owned())));
        }
        let extras = JobExtras {
            job_class: request.job_class.clone(),
            seed: request.seed,
            device: request.device,
            language: request.language.clone(),
            idempotency_key: request.idempotency_key.clone(),
        };
        Ok(match self.sink.submit(spec, extras) {
            SinkOutcome::Accepted => {
                self.seen.insert(request.idempotency_key.clone());
                ack(DelegationStatus::Accepted, None)
            }
            SinkOutcome::Waiting { reason } => {
                self.seen.insert(request.idempotency_key.clone());
                ack(DelegationStatus::WaitingAdmission, Some(reason))
            }
            SinkOutcome::Rejected { reason } => ack(DelegationStatus::Rejected, Some(reason)),
        })
    }
}

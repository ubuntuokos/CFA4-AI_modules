//! Types of the durable WorkPlan run (plan `CFA4-DONOR-UPSTASH-WORKFLOW-001`, phase P1):
//! the frozen run profile, failure classes, the run hold and the versioned run-state document.
//!
//! No database and no scheduling here: admission stays with `cfa4-tasks`, the retry matrix in
//! [`crate::retry`] stays the first gate, and a failure class can only narrow it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::digest::{canonical_json, sha256_hex};
use crate::director::DirectorRunState;
use crate::error::WorkforceError;
use crate::limits::{MAX_ID_CHARS, MAX_LIST, MAX_RUN_STATE_BYTES, MAX_SUBTASKS, MAX_WORKPLAN_BYTES};
use crate::scan::{is_id, is_sha256_hex};
use crate::workplan::WorkPlan;

/// `kind` of the run profile document.
pub const RUN_PROFILE_KIND: &str = "cfa4.workplan-run-profile/v1";
/// Version of the persisted run state written by this crate.
pub const RUN_STATE_SCHEMA: u32 = 1;
/// First delay of an automatic retry.
pub const RETRY_BASE_MS: u64 = 2_000;
/// Longest delay of an automatic retry.
pub const RETRY_MAX_MS: u64 = 60_000;

/// Why a step failed (plan 7.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    TransientInfra,
    InvalidInput,
    Resource,
    Timeout,
    UserCancel,
    Policy,
    Internal,
}

/// What a failure class allows on its own. The retry matrix may still refuse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryAllowance {
    /// Retry if the retry matrix agrees.
    IfMatrixAllows,
    /// Retry only with the fallback profile of the step.
    OnlyWithFallback,
    /// Retry only when the operation has no side effect, otherwise reconcile.
    OnlyWithoutSideEffect,
    /// Never retried automatically.
    Never,
}

impl FailureClass {
    /// The narrowest rule of this class.
    pub fn retry_allowance(self) -> RetryAllowance {
        match self {
            Self::TransientInfra => RetryAllowance::IfMatrixAllows,
            Self::Resource => RetryAllowance::OnlyWithFallback,
            Self::Timeout => RetryAllowance::OnlyWithoutSideEffect,
            Self::InvalidInput | Self::UserCancel | Self::Policy | Self::Internal => RetryAllowance::Never,
        }
    }
}

/// Delay before retry number `retry` (1 = first retry): 2 s, doubling, at most 60 s.
pub fn retry_delay_ms(retry: u32) -> u64 {
    let shift = retry.saturating_sub(1).min(16);
    RETRY_BASE_MS.saturating_mul(1_u64 << shift).min(RETRY_MAX_MS)
}

/// A request to stop dispatching new steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hold {
    /// No new step; resumable steps are paused.
    Pause,
    /// No new step; active steps are cancelled at a step boundary.
    Stop,
}

/// When a step may start.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum StartPolicy {
    #[default]
    Now,
    WhenResources,
    /// RFC 3339 instant.
    At {
        at: String,
    },
}

/// Second choice for a step that did not get, or ran out of, resources.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FallbackProfile {
    #[serde(default)]
    pub vram_min_bytes: u64,
    #[serde(default)]
    pub cpu_only: bool,
    #[serde(default)]
    pub precision: Option<String>,
    /// True when the fallback changes the result (model, precision, backend): a human must approve it.
    #[serde(default)]
    pub changes_result: bool,
}

/// A child WorkPlan that does the work of one step (plan 7.4). The child is pinned by its digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChildRef {
    pub workplan_id: String,
    pub workplan_version: u32,
    pub graph_digest: String,
}

/// Deepest a child run may be below its root run.
pub const MAX_SUBWORKFLOW_DEPTH: u16 = 2;

/// Requested resources of one step. The granted reservation is stored by the scheduler, not here.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepProfile {
    #[serde(default)]
    pub cpu_milli: u64,
    #[serde(default)]
    pub ram_bytes: u64,
    #[serde(default)]
    pub vram_min_bytes: u64,
    #[serde(default)]
    pub vram_recommended_bytes: u64,
    #[serde(default)]
    pub gpu_preference: Option<String>,
    #[serde(default)]
    pub gpu_exclusive: bool,
    #[serde(default)]
    pub io_class: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default)]
    pub start: StartPolicy,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub fallback: Option<FallbackProfile>,
    #[serde(default)]
    pub resource_class: Option<String>,
    /// The step runs this child plan instead of a task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subworkflow: Option<ChildRef>,
}

impl StepProfile {
    fn validate(&self) -> Result<(), WorkforceError> {
        if self.vram_recommended_bytes != 0 && self.vram_recommended_bytes < self.vram_min_bytes {
            return Err(WorkforceError::Field("profile.vram_recommended_bytes"));
        }
        if let Some(child) = &self.subworkflow
            && (child.workplan_id.len() > MAX_ID_CHARS || !is_id(&child.workplan_id) || !is_sha256_hex(&child.graph_digest))
        {
            return Err(WorkforceError::Field("profile.subworkflow"));
        }
        if self.timeout_ms == Some(0) {
            return Err(WorkforceError::Field("profile.timeout_ms"));
        }
        let fallback_precision = self.fallback.as_ref().and_then(|f| f.precision.as_ref());
        for value in [&self.gpu_preference, &self.io_class, &self.priority, &self.resource_class].into_iter().flatten().chain(fallback_precision) {
            if value.len() > MAX_ID_CHARS || !is_id(value) {
                return Err(WorkforceError::Field("profile.id"));
            }
        }
        if let StartPolicy::At { at } = &self.start
            && (at.len() > MAX_ID_CHARS || chrono::DateTime::parse_from_rfc3339(at).is_err())
        {
            return Err(WorkforceError::Field("profile.start.at"));
        }
        Ok(())
    }
}

/// Run profile frozen together with the run; the WorkPlan itself is not changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunProfile {
    pub kind: String,
    #[serde(default)]
    pub steps: BTreeMap<String, StepProfile>,
}

impl Default for RunProfile {
    fn default() -> Self {
        Self { kind: RUN_PROFILE_KIND.to_owned(), steps: BTreeMap::new() }
    }
}

impl RunProfile {
    /// Parses and validates a profile document.
    pub fn from_slice(bytes: &[u8]) -> Result<Self, WorkforceError> {
        if bytes.len() > MAX_WORKPLAN_BYTES {
            return Err(WorkforceError::TooLarge);
        }
        let profile: Self = serde_json::from_slice(bytes).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        profile.validate()?;
        Ok(profile)
    }

    /// Bounds and field checks.
    pub fn validate(&self) -> Result<(), WorkforceError> {
        if self.kind != RUN_PROFILE_KIND {
            return Err(WorkforceError::Version(self.kind.clone()));
        }
        if self.steps.len() > MAX_SUBTASKS {
            return Err(WorkforceError::Limit("profile.steps"));
        }
        self.steps.values().try_for_each(StepProfile::validate)
    }

    /// Every profiled step must exist in `plan`.
    pub fn validate_against(&self, plan: &WorkPlan) -> Result<(), WorkforceError> {
        self.validate()?;
        match self.steps.keys().find(|id| !plan.subtasks.iter().any(|s| &s.id == *id)) {
            Some(id) => Err(WorkforceError::MissingRef(id.clone())),
            None => Ok(()),
        }
    }

    /// SHA-256 of the canonical JSON form (`profile_digest`).
    pub fn digest(&self) -> Result<String, WorkforceError> {
        Ok(sha256_hex(&canonical_json(self)?))
    }
}

/// The persisted form of a run state, with its schema version.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunStateDocument {
    pub state_schema: u32,
    pub run: DirectorRunState,
}

impl RunStateDocument {
    /// Wraps `run` with the current schema version.
    pub fn new(run: DirectorRunState) -> Self {
        Self { state_schema: RUN_STATE_SCHEMA, run }
    }

    /// Canonical bytes, refused when over the bound.
    pub fn to_bytes(&self) -> Result<Vec<u8>, WorkforceError> {
        let bytes = canonical_json(self)?;
        if bytes.len() > MAX_RUN_STATE_BYTES {
            return Err(WorkforceError::TooLarge);
        }
        Ok(bytes)
    }

    /// Reads a persisted run. A schema this build does not know is refused; there is no
    /// automatic migration (plan 5.3).
    pub fn from_slice(bytes: &[u8]) -> Result<Self, WorkforceError> {
        #[derive(Deserialize)]
        struct Header {
            state_schema: u32,
        }
        if bytes.len() > MAX_RUN_STATE_BYTES {
            return Err(WorkforceError::TooLarge);
        }
        let header: Header = serde_json::from_slice(bytes).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        if header.state_schema != RUN_STATE_SCHEMA {
            return Err(WorkforceError::Version(format!("run-state {}", header.state_schema)));
        }
        let document: Self = serde_json::from_slice(bytes).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        let run = &document.run;
        if !is_sha256_hex(&run.graph_digest) {
            return Err(WorkforceError::Field("run.graph_digest"));
        }
        if run.subtasks.len() > MAX_SUBTASKS || run.dispatched_keys.len() > MAX_SUBTASKS || run.approved.len() > MAX_SUBTASKS {
            return Err(WorkforceError::Limit("run.subtasks"));
        }
        if run.evidence_refs.len() > MAX_SUBTASKS.saturating_mul(MAX_LIST) {
            return Err(WorkforceError::Limit("run.evidence_refs"));
        }
        if run.subtasks.keys().any(|id| !is_id(id)) || !is_id(&run.instance.workplan_id) {
            return Err(WorkforceError::Field("run.id"));
        }
        Ok(document)
    }
}

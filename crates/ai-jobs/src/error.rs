//! The crate's error type: every refusal is a typed value with a stable code (AC-01, AC-02).

use thiserror::Error;

/// What `cfa4-ai-jobs` refuses, and why. [`AiJobsError::code`] is the stable code callers, logs and
/// tests match on; the text of the message may change.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AiJobsError {
    /// The manifest is not valid TOML, or a field has the wrong shape.
    #[error("manifest is not valid TOML or has a wrong shape: {0}")]
    ManifestParse(String),
    /// The manifest has a field this version does not know (`deny_unknown_fields`).
    #[error("manifest has an unknown field `{0}`")]
    ManifestUnknownField(String),
    /// The manifest names a tool that is not in the engine's command registry.
    #[error("manifest names an unknown tool `{0}`")]
    ManifestUnknownTool(String),
    /// The manifest names the same tool twice.
    #[error("manifest names the tool `{0}` twice")]
    ManifestDuplicateTool(String),
    /// The manifest names no model (the field is absent or empty).
    #[error("manifest has no model")]
    ManifestModelMissing,
    /// The manifest carries a different format version than [`crate::MANIFEST_VERSION`].
    #[error("manifest version {0} is not supported")]
    ManifestVersion(u32),
    /// A manifest field is missing, empty or too long.
    #[error("manifest field `{0}` is missing, empty or too long")]
    ManifestField(String),
    /// A manifest limit is out of its allowed range.
    #[error("manifest limit `{0}` is out of range")]
    ManifestLimit(&'static str),
    /// The manifest text is over [`crate::MAX_MANIFEST_BYTES`].
    #[error("manifest is too large")]
    ManifestTooLarge,
    /// The job task id is not `<prefix>-<uuid>-<n>`.
    #[error("job task id `{0}` is not `<prefix>-<uuid>-<n>`")]
    JobTaskId(String),
    /// A job field is missing, empty or not a valid id.
    #[error("job field `{0}` is missing or invalid")]
    JobField(&'static str),
    /// The job's `route_decision` is over its size bound.
    #[error("job route_decision is too large")]
    JobRouteTooLarge,
    /// The step JSON is not valid JSON, or has a field this version does not know.
    #[error("step JSON is not valid: {0}")]
    StepParse(String),
    /// The step JSON is over [`crate::MAX_STEP_BYTES`].
    #[error("step JSON is too large")]
    StepTooLarge,
    /// The step text is too large, or a step field is inconsistent.
    #[error("step is not valid: {0}")]
    StepInvalid(&'static str),
    /// The worker manifest text is over [`crate::MAX_PATHS_MANIFEST_BYTES`].
    #[error("worker manifest is too large")]
    PlanManifestTooLarge,
    /// The worker manifest is not valid JSON, or has no usable `paths` list.
    #[error("worker manifest paths are not valid: {0}")]
    PlanManifestParse(String),
}

impl AiJobsError {
    /// The stable code of this error. Codes never change; new refusals get new codes.
    pub fn code(&self) -> &'static str {
        match self {
            Self::ManifestParse(_) => "AIJOB_MANIFEST_PARSE",
            Self::ManifestUnknownField(_) => "AIJOB_MANIFEST_UNKNOWN_FIELD",
            Self::ManifestUnknownTool(_) => "AIJOB_MANIFEST_UNKNOWN_TOOL",
            Self::ManifestDuplicateTool(_) => "AIJOB_MANIFEST_DUPLICATE_TOOL",
            Self::ManifestModelMissing => "AIJOB_MANIFEST_MODEL_MISSING",
            Self::ManifestVersion(_) => "AIJOB_MANIFEST_VERSION",
            Self::ManifestField(_) => "AIJOB_MANIFEST_FIELD",
            Self::ManifestLimit(_) => "AIJOB_MANIFEST_LIMIT",
            Self::ManifestTooLarge => "AIJOB_MANIFEST_TOO_LARGE",
            Self::JobTaskId(_) => "AIJOB_JOB_TASK_ID",
            Self::JobField(_) => "AIJOB_JOB_FIELD",
            Self::JobRouteTooLarge => "AIJOB_JOB_ROUTE_TOO_LARGE",
            Self::StepParse(_) => "AIJOB_STEP_PARSE",
            Self::StepTooLarge => "AIJOB_STEP_TOO_LARGE",
            Self::StepInvalid(_) => "AIJOB_STEP_INVALID",
            Self::PlanManifestTooLarge => "AIJOB_PLAN_MANIFEST_TOO_LARGE",
            Self::PlanManifestParse(_) => "AIJOB_PLAN_MANIFEST_PARSE",
        }
    }
}

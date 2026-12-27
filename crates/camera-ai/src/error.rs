//! Typed refusals with stable codes.

use thiserror::Error;

/// What Camera AI Intelligence refuses.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CameraAiError {
    #[error("camera AI field `{0}` is missing or invalid")]
    Field(&'static str),
    #[error("camera AI input is too large")]
    TooLarge,
    #[error("camera AI input is not valid: {0}")]
    Invalid(String),
    #[error("unknown camera AI capability `{0}`")]
    UnknownCapability(String),
    #[error("language `{0}` is not a CFA4 supported language")]
    UnknownLanguage(String),
    #[error("suggestion `{0}` was not found")]
    NotFound(String),
    #[error("approved camera AI data cannot be overwritten")]
    ApprovedLocked,
    #[error("approval needs a human gesture")]
    HumanOnly,
    #[error("suggestion `{0}` is not pending review")]
    NotPending(String),
    #[error("AI job spec: {0}")]
    Job(String),
    #[error("audit event is not in the canonical form: {0}")]
    Audit(String),
    #[error("camera AI is unavailable: {0}")]
    Unavailable(String),
    #[error("AIJOB_CPU_PROHIBITED: {0}")]
    CpuProhibited(String),
    #[error("NeedsAcceptance: the model licence is unknown or not accepted; a warning and one-time acceptance are required")]
    NeedsAcceptance,
}

impl CameraAiError {
    /// Stable code callers and tests match on.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Field(_) => "CAMAI_FIELD",
            Self::TooLarge => "CAMAI_TOO_LARGE",
            Self::Invalid(_) => "CAMAI_INVALID",
            Self::UnknownCapability(_) => "CAMAI_CAPABILITY",
            Self::UnknownLanguage(_) => "CAMAI_LANGUAGE",
            Self::NotFound(_) => "CAMAI_NOT_FOUND",
            Self::ApprovedLocked => "CAMAI_APPROVED_LOCKED",
            Self::HumanOnly => "CAMAI_HUMAN_ONLY",
            Self::NotPending(_) => "CAMAI_NOT_PENDING",
            Self::Job(_) => "CAMAI_JOB",
            Self::Audit(_) => "CAMAI_AUDIT",
            Self::Unavailable(_) => "CAMAI_UNAVAILABLE",
            Self::CpuProhibited(_) => "AIJOB_CPU_PROHIBITED",
            Self::NeedsAcceptance => "CAMAI_NEEDS_ACCEPTANCE",
        }
    }
}

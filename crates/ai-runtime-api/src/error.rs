//! Runtime errors and the retry classification (plan §4.6).

use serde::{Deserialize, Serialize};

/// Every failure a runtime, registry or validator reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum RuntimeError {
    #[error("runtime not installed or not enabled")]
    RuntimeUnavailable,
    #[error("runtime startup failed: {0}")]
    StartupFailed(String),
    #[error("unsupported model or format: {0}")]
    ModelIncompatible(String),
    #[error("model files missing or integrity check failed: {0}")]
    ModelIntegrity(String),
    #[error("license acceptance required: {0}")]
    LicenseRequired(String),
    #[error("resource admission rejected: {0}")]
    ResourceRejected(String),
    #[error("device unavailable: {0}")]
    DeviceUnavailable(String),
    #[error("request validation failed: {0}")]
    InvalidRequest(String),
    #[error("request timed out")]
    Timeout,
    #[error("request cancelled")]
    Cancelled,
    #[error("engine crashed: {0}")]
    EngineCrashed(String),
    #[error("upstream adapter incompatibility: {0}")]
    AdapterIncompatible(String),
    #[error("security policy rejected request: {0}")]
    SecurityRejected(String),
    #[error("internal runtime error: {0}")]
    Internal(String),
}

/// Whether and how a failed job may run again (plan §4.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RetryClass {
    /// Never retried automatically.
    Never,
    /// May be retried automatically only if the request is idempotent.
    TransientIfIdempotent,
    /// Only the Job Manager's policy and replay-safety check may restart it.
    JobManagerPolicy,
}

impl RuntimeError {
    /// A stable code for reports and logs; the message may change, the code does not.
    pub fn code(&self) -> &'static str {
        match self {
            Self::RuntimeUnavailable => "runtime_unavailable",
            Self::StartupFailed(_) => "startup_failed",
            Self::ModelIncompatible(_) => "model_incompatible",
            Self::ModelIntegrity(_) => "model_integrity",
            Self::LicenseRequired(_) => "license_required",
            Self::ResourceRejected(_) => "resource_rejected",
            Self::DeviceUnavailable(_) => "device_unavailable",
            Self::InvalidRequest(_) => "invalid_request",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::EngineCrashed(_) => "engine_crashed",
            Self::AdapterIncompatible(_) => "adapter_incompatible",
            Self::SecurityRejected(_) => "security_rejected",
            Self::Internal(_) => "internal",
        }
    }

    /// The retry class. Validation, integrity, licence, resource, security and
    /// adapter errors are never retried automatically.
    pub fn retry_class(&self) -> RetryClass {
        match self {
            Self::Timeout | Self::DeviceUnavailable(_) => RetryClass::TransientIfIdempotent,
            Self::EngineCrashed(_) => RetryClass::JobManagerPolicy,
            Self::RuntimeUnavailable
            | Self::StartupFailed(_)
            | Self::ModelIncompatible(_)
            | Self::ModelIntegrity(_)
            | Self::LicenseRequired(_)
            | Self::ResourceRejected(_)
            | Self::InvalidRequest(_)
            | Self::Cancelled
            | Self::AdapterIncompatible(_)
            | Self::SecurityRejected(_)
            | Self::Internal(_) => RetryClass::Never,
        }
    }

    /// True if a caller may retry on its own, given the request is idempotent.
    pub fn auto_retry_allowed(&self, idempotent: bool) -> bool {
        matches!(self.retry_class(), RetryClass::TransientIfIdempotent) && idempotent
    }
}

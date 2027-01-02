//! One error type with stable codes.

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {message}")]
pub struct ApprovalError {
    /// Stable `APPROVAL_*` code for tests and callers.
    pub code: &'static str,
    pub message: String,
}

impl ApprovalError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

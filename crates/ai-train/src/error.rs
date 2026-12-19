//! The one error type of the Training Core. Nothing in this crate panics: every failure is a value.

use std::io;

/// Why a training operation failed.
#[derive(Debug, thiserror::Error)]
pub enum TrainError {
    #[error("i/o: {0}")]
    Io(#[from] io::Error),
    /// The worker sent something the protocol does not allow (hostile or broken worker).
    #[error("worker protocol: {0}")]
    Protocol(String),
    /// A checkpoint file is not what it claims to be.
    #[error("checkpoint: {0}")]
    Checkpoint(String),
    /// The worker process failed or ended unexpectedly.
    #[error("worker: {0}")]
    Worker(String),
    /// The operation is not allowed in the run's current state.
    #[error("state: {0}")]
    State(String),
    /// The worker did not answer in time.
    #[error("timeout: {0}")]
    Timeout(String),
}

impl TrainError {
    pub(crate) fn protocol(detail: impl Into<String>) -> Self {
        Self::Protocol(detail.into())
    }
    pub(crate) fn checkpoint(detail: impl Into<String>) -> Self {
        Self::Checkpoint(detail.into())
    }
}

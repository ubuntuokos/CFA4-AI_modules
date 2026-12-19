//! Errors of the catalogue adapter. Every hostile input is an error value, never a panic
//! (`docs/rules/never-crash.md` §0).

use cfa4_ai_models::ModelError;
use thiserror::Error;

/// Why a snapshot or one of its entries was refused.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CatalogError {
    /// The snapshot is larger than [`crate::MAX_SNAPSHOT_BYTES`].
    #[error("snapshot is larger than {max} bytes")]
    TooLarge { max: u64 },
    /// Not JSON, or not the snapshot structure (unknown field, wrong type, missing field).
    #[error("snapshot is not valid: {0}")]
    Parse(String),
    /// The snapshot is of another format or a version this build does not read.
    #[error("unsupported snapshot format `{format}` version {version}")]
    Unsupported { format: String, version: u32 },
    /// The snapshot names another provider than `nvidia_build`.
    #[error("snapshot is for provider `{0}`, not `nvidia_build`")]
    WrongProvider(String),
    /// A field of the snapshot or of entry `entry` (index) is empty, too long or has a forbidden character.
    #[error("invalid {field}{}: {reason}", entry.map(|i| format!(" (entry {i})")).unwrap_or_default())]
    Invalid { field: &'static str, reason: &'static str, entry: Option<usize> },
    /// Two entries have the same upstream id and version.
    #[error("duplicate entry `{0}`")]
    Duplicate(String),
    /// Reading the snapshot file failed (message only, so the error stays comparable).
    #[error("read error: {0}")]
    Io(String),
    /// A model-manager value check (hash, revision, URL, id) failed.
    #[error(transparent)]
    Model(#[from] ModelError),
}

impl CatalogError {
    pub(crate) fn invalid(field: &'static str, reason: &'static str, entry: Option<usize>) -> Self {
        Self::Invalid { field, reason, entry }
    }
}

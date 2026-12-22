//! Consent and audit-chain refusals. Every hostile input is an error value (R2.1).

/// Why a consent or audit-chain operation was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConsentError {
    /// Grant or revoke was requested from MCP, CLI, API, an agent or automation (R5.12).
    #[error("voice consent grant and revoke are human_only")]
    HumanOnlyRequired,
    /// A required field is empty, too long, or not a SHA-256 hex digest.
    #[error("invalid {field}: {reason}")]
    Invalid { field: &'static str, reason: &'static str },
    /// No consent exists for this speaker and scope.
    #[error("no active voice consent for speaker `{speaker_id}`")]
    NotFound { speaker_id: String },
    /// The stored consent does not cover the requested scope.
    #[error("voice consent scope does not cover `{0}`")]
    ScopeMismatch(&'static str),
    /// The consent was revoked; clone and conversion stay locked (AC-25).
    #[error("voice consent `{0}` is revoked")]
    Revoked(String),
    /// The consent expired at or before `now`.
    #[error("voice consent `{0}` is expired")]
    Expired(String),
    /// The same consent id is already in the ledger.
    #[error("voice consent `{0}` already exists")]
    Duplicate(String),
    /// The hash chain does not match a recomputation (mutation, deletion or reorder).
    #[error("consent audit chain is broken at seq {0}")]
    ChainBroken(u64),
    /// JSONL could not be read, written or parsed.
    #[error("consent JSONL: {0}")]
    Jsonl(String),
    /// Canonical JSON could not be produced.
    #[error("consent JCS: {0}")]
    Canonical(String),
}

pub type Result<T> = std::result::Result<T, ConsentError>;

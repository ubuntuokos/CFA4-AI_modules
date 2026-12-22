//! Typed refusals of `cfa4-workforce`. Every error has a stable [`WorkforceError::code`].

use thiserror::Error;

/// What `cfa4-workforce` refuses, and why. [`WorkforceError::code`] is the stable
/// code callers, logs and tests match on; the message text may change.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WorkforceError {
    /// The document is not valid JSON or TOML, or a field has the wrong shape.
    #[error("document is not valid or has a wrong shape: {0}")]
    Parse(String),
    /// The document has a field this version does not know (`deny_unknown_fields`).
    #[error("document has an unknown field `{0}`")]
    UnknownField(String),
    /// The document is over its size bound.
    #[error("document is too large")]
    TooLarge,
    /// The document is truncated or incomplete.
    #[error("document is truncated")]
    Truncated,
    /// The `kind` or format version is not the one this crate reads.
    #[error("kind or version `{0}` is not supported")]
    Version(String),
    /// A field is missing, empty, too long or not a valid identifier.
    #[error("field `{0}` is missing, empty or invalid")]
    Field(&'static str),
    /// A numeric or collection bound is exceeded.
    #[error("limit `{0}` is out of range")]
    Limit(&'static str),
    /// Two subtasks share the same id.
    #[error("duplicate subtask id `{0}`")]
    DuplicateId(String),
    /// A `depends_on` entry names a subtask that is not in the plan.
    #[error("missing dependency `{0}`")]
    MissingRef(String),
    /// The subtask graph contains a cycle.
    #[error("work plan graph contains a cycle")]
    Cycle,
    /// A SHA-256 digest does not match the canonical bytes (fail-closed).
    #[error("digest `{0}` does not match")]
    DigestMismatch(&'static str),
    /// An adaptive graph is missing its template pin or digest.
    #[error("adaptive graph is not pinned to a registered template")]
    TemplateUnpinned,
    /// A condition uses an operator that is not on the allowlist.
    #[error("condition operator `{0}` is not allowlisted")]
    ConditionOperator(String),
    /// A field carries a shell, script, eval/exec or template-injection payload.
    #[error("code injection rejected in `{0}`")]
    CodeInjection(String),
    /// A secret field or secret-looking value is present.
    #[error("secret field `{0}` is forbidden")]
    Secret(String),
    /// A media blob or raw media payload is present in workflow state.
    #[error("media blob field `{0}` is forbidden")]
    MediaBlob(String),
    /// The requested state transition is not in the guard table.
    #[error("invalid state transition")]
    InvalidTransition,
    /// `WAITING` was entered without a wait reason, or the reason is unknown.
    #[error("WAITING requires an explicit wait reason")]
    WaitReason,
    /// Event correlation ids do not match the running instance.
    #[error("event correlation failed")]
    Correlation,
    /// A completion event was already applied (idempotent replay).
    #[error("duplicate event `{0}`")]
    DuplicateEvent(String),
    /// A `human_gate` / `human_only` decision was attempted by a non-human actor.
    #[error("human_only decision cannot be satisfied by `{0}`")]
    HumanOnly(String),
    /// A later-phase node type is present while F1–F4 base nodes are required.
    #[error("node type `{0}` is not enabled in this phase")]
    NodePhase(String),
    /// The role claims a forbidden authority.
    #[error("forbidden authority `{0}`")]
    ForbiddenAuthority(String),
    /// A capability is also listed as an anti-capability.
    #[error("capability `{0}` overlaps an anti-capability")]
    CapabilityOverlap(String),
    /// Automatic retry is forbidden for this operation type.
    #[error("automatic retry is forbidden for this operation type")]
    RetryForbidden,
    /// A timeout or kill switch requires reconciliation before retry.
    #[error("operation requires reconciliation")]
    ReconciliationRequired,
    /// A side-effecting operation is missing its deterministic idempotency key.
    #[error("idempotency key is missing or does not match")]
    Idempotency,
    /// A `boundary` node was skipped or bypassed.
    #[error("boundary gate cannot be bypassed")]
    BoundaryBypass,
    /// A routing request or candidate snapshot is invalid.
    #[error("routing request is invalid: `{0}`")]
    Routing(&'static str),
    /// `AUTO` routing was requested without an audited opt-in rule.
    #[error("AUTO routing is not authorized")]
    AutoUnauthorized,
    /// A `user_override` named a candidate that fails a hard safety filter.
    #[error("user override rejected: `{0}`")]
    OverrideRejected(String),
    /// Nested or recursive agent handoff exceeds the single-level limit.
    #[error("handoff depth `{0}` exceeds the single-level limit")]
    HandoffDepth(u32),
    /// The Director was asked to take a forbidden authority (§3.2).
    #[error("director forbidden scope `{0}`")]
    ForbiddenScope(String),
    /// Intent domains or capabilities are unknown or ambiguous (AC-01).
    #[error("intent domain or capability is unknown or ambiguous: `{0}`")]
    AmbiguousIntent(String),
    /// A completion event `graph_digest` does not match the frozen plan.
    #[error("completion graph_digest does not match the frozen WorkPlan")]
    GraphDigestMismatch,
    /// A delegation port refused or could not accept the request.
    #[error("delegation refused: `{0}`")]
    Delegation(String),
}

impl WorkforceError {
    /// The stable code of this error. Codes never change; new refusals get new codes.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Parse(_) => "WF_PARSE",
            Self::UnknownField(_) => "WF_UNKNOWN_FIELD",
            Self::TooLarge => "WF_TOO_LARGE",
            Self::Truncated => "WF_TRUNCATED",
            Self::Version(_) => "WF_VERSION",
            Self::Field(_) => "WF_FIELD",
            Self::Limit(_) => "WF_LIMIT",
            Self::DuplicateId(_) => "WF_DUPLICATE_ID",
            Self::MissingRef(_) => "WF_MISSING_REF",
            Self::Cycle => "WF_CYCLE",
            Self::DigestMismatch(_) => "WF_DIGEST_MISMATCH",
            Self::TemplateUnpinned => "WF_TEMPLATE_UNPINNED",
            Self::ConditionOperator(_) => "WF_CONDITION_OPERATOR",
            Self::CodeInjection(_) => "WF_CODE_INJECTION",
            Self::Secret(_) => "WF_SECRET",
            Self::MediaBlob(_) => "WF_MEDIA_BLOB",
            Self::InvalidTransition => "WF_INVALID_TRANSITION",
            Self::WaitReason => "WF_WAIT_REASON",
            Self::Correlation => "WF_CORRELATION",
            Self::DuplicateEvent(_) => "WF_DUPLICATE_EVENT",
            Self::HumanOnly(_) => "WF_HUMAN_ONLY",
            Self::NodePhase(_) => "WF_NODE_PHASE",
            Self::ForbiddenAuthority(_) => "WF_FORBIDDEN_AUTHORITY",
            Self::CapabilityOverlap(_) => "WF_CAPABILITY_OVERLAP",
            Self::RetryForbidden => "WF_RETRY_FORBIDDEN",
            Self::ReconciliationRequired => "WF_RECONCILIATION_REQUIRED",
            Self::Idempotency => "WF_IDEMPOTENCY",
            Self::BoundaryBypass => "WF_BOUNDARY_BYPASS",
            Self::Routing(_) => "WF_ROUTING",
            Self::AutoUnauthorized => "WF_AUTO_UNAUTHORIZED",
            Self::OverrideRejected(_) => "WF_OVERRIDE_REJECTED",
            Self::HandoffDepth(_) => "WF_HANDOFF_DEPTH",
            Self::ForbiddenScope(_) => "WF_FORBIDDEN_SCOPE",
            Self::AmbiguousIntent(_) => "WF_AMBIGUOUS_INTENT",
            Self::GraphDigestMismatch => "WF_GRAPH_DIGEST",
            Self::Delegation(_) => "WF_DELEGATION",
        }
    }
}

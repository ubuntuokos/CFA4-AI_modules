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
    /// The run reached its step limit (`max_steps`).
    #[error("the run reached its step limit")]
    StepLimit,
    /// The run reached its wall-clock limit (`wall_time_ms`).
    #[error("the run reached its wall-clock limit")]
    WallTime,
    /// The run reached its tool-call limit (`max_tool_calls`).
    #[error("the run reached its tool-call limit")]
    ToolBudget,
    /// The run spent more output tokens than its budget (`max_output_tokens`).
    #[error("the run reached its output budget")]
    OutputBudget,
    /// The model asked for a tool that is not in the manifest's allowlist.
    #[error("the tool `{0}` is not allowed by the manifest")]
    ToolDenied(String),
    /// A writing tool call needs a person's approval, and no approval port is given (WP5).
    #[error("the tool `{0}` is a writing command and has no approval")]
    ApprovalRequired(String),
    /// A person rejected the step's writing tool call (WP5).
    #[error("a person rejected the approval request")]
    ApprovalRejected,
    /// The step's approval request expired before a person decided (WP5).
    #[error("the approval request expired")]
    ApprovalExpired,
    /// The approval ledger refused the request or the decision (WP5).
    #[error("approval: {0}")]
    Approval(String),
    /// A handoff field is missing, empty, not a valid name or too long (WP6).
    #[error("handoff field `{0}` is empty, not a valid name or too long")]
    HandoffField(&'static str),
    /// A run_history record field is empty or too long (WP6).
    #[error("run record field `{0}` is empty or too long")]
    RunRecordField(&'static str),
    /// The run history port refused the record (WP6).
    #[error("run history: {0}")]
    History(String),
    /// The inference runtime failed the request (not a cancellation).
    #[error("inference runtime failed: {0}")]
    Runtime(String),
    /// The plan document is not valid JSON, or has a field this version does not know (J9).
    #[error("plan is not valid: {0}")]
    PlanParse(String),
    /// The plan has too many nodes, or its document is over [`crate::MAX_PLAN_BYTES`] (J9).
    #[error("plan is too large")]
    PlanTooLarge,
    /// The plan breaks a rule of the chain (J9).
    #[error("plan is not valid: {0}")]
    PlanInvalid(&'static str),
    /// The plan's dependencies form a cycle (J9).
    #[error("the plan has a dependency cycle")]
    PlanCycle,
    /// A node returned an asset reference that is empty, too long or has control characters (J9).
    #[error("asset reference is empty, too long or not printable")]
    AssetRef,
    /// The engine's Apply made a number of undo steps other than 1 (J9, AC-19).
    #[error("the Apply made {0} undo steps, not one")]
    ApplyUndoSteps(u32),
    /// The cache key could not be made: the job spec or the analysis scope is invalid (J10).
    #[error("cache key refused: {0}")]
    CacheKey(String),
    /// The result cache port could not look up or keep an entry (J10, WP7). The cache is only a
    /// speed-up, so a caller treats this as a miss.
    #[error("result cache: {0}")]
    Cache(String),
    /// The media declaration (colour space, pixel/sample format) is missing or malformed (J10);
    /// the job is refused rather than silently converted.
    #[error("media declaration refused: {0}")]
    MediaDecl(&'static str),
    /// The model port could not answer about a model (J11).
    #[error("model check failed: {0}")]
    ModelCheck(String),
    /// Every step of the out-of-memory ladder was tried and the job still did not fit (J12).
    #[error("out of memory: the ladder is exhausted")]
    OomExhausted,
    /// The resource settings are invalid: a device id, a ladder order or the CPU wait (J12).
    #[error("resource setting refused: {0}")]
    ResourceSetting(&'static str),
    /// A resume record or a result mark is invalid (J13).
    #[error("report refused: {0}")]
    Report(&'static str),
    /// An audit event could not be put into the canonical form.
    #[error("audit event is not canonical: {0}")]
    Audit(String),
    /// A `human_only` action was requested from an agent, MCP, CLI or control channel (R5.12).
    #[error("`{0}` is human_only")]
    HumanOnly(&'static str),
    /// A GPU-bound operation class has no eligible accelerator and CPU inference is prohibited
    /// (CFA4-MODEL-RUNTIME-MANAGER-001 AC-08, D4). The reason names the class.
    #[error("CPU inference is prohibited for this operation class: {0}")]
    CpuProhibited(String),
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
            Self::StepLimit => "AIJOB_STEP_LIMIT",
            Self::WallTime => "AIJOB_WALL_TIME",
            Self::ToolBudget => "AIJOB_TOOL_BUDGET",
            Self::OutputBudget => "AIJOB_OUTPUT_BUDGET",
            Self::ToolDenied(_) => "AIJOB_TOOL_DENIED",
            Self::ApprovalRequired(_) => "AIJOB_APPROVAL_REQUIRED",
            Self::ApprovalRejected => "AIJOB_APPROVAL_REJECTED",
            Self::ApprovalExpired => "AIJOB_APPROVAL_EXPIRED",
            Self::Approval(_) => "AIJOB_APPROVAL",
            Self::HandoffField(_) => "AIJOB_HANDOFF_FIELD",
            Self::RunRecordField(_) => "AIJOB_RUN_RECORD",
            Self::History(_) => "AIJOB_HISTORY",
            Self::Runtime(_) => "AIJOB_RUNTIME",
            Self::PlanParse(_) => "AIJOB_PLAN_PARSE",
            Self::PlanTooLarge => "AIJOB_PLAN_TOO_LARGE",
            Self::PlanInvalid(_) => "AIJOB_PLAN_INVALID",
            Self::PlanCycle => "AIJOB_PLAN_CYCLE",
            Self::AssetRef => "AIJOB_ASSET_REF",
            Self::ApplyUndoSteps(_) => "AIJOB_APPLY_UNDO_STEPS",
            Self::CacheKey(_) => "AIJOB_CACHE_KEY",
            Self::Cache(_) => "AIJOB_CACHE",
            Self::MediaDecl(_) => "AIJOB_MEDIA_DECL",
            Self::ModelCheck(_) => "AIJOB_MODEL_CHECK",
            Self::OomExhausted => "AIJOB_OOM_EXHAUSTED",
            Self::ResourceSetting(_) => "AIJOB_RESOURCE_SETTING",
            Self::Report(_) => "AIJOB_REPORT",
            Self::Audit(_) => "AIJOB_AUDIT",
            Self::HumanOnly(_) => "AIJOB_HUMAN_ONLY",
            Self::CpuProhibited(_) => "AIJOB_CPU_PROHIBITED",
        }
    }
}

//! Hostile-input bounds for WorkPlan, registry and event documents.

/// WorkPlan JSON document (`cfa4.work-plan/v1`).
pub const MAX_WORKPLAN_BYTES: usize = 256 * 1024;
/// Workforce role TOML document (`cfa4.workforce-role/v1`).
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
/// Event / trace envelope JSON.
pub const MAX_EVENT_BYTES: usize = 64 * 1024;
/// Workflow state JSON (no media blobs).
pub const MAX_STATE_BYTES: usize = 64 * 1024;
/// Most subtasks in one WorkPlan.
pub const MAX_SUBTASKS: usize = 256;
/// Longest dependency chain.
pub const MAX_GRAPH_DEPTH: usize = 32;
/// Longest identifier (`workplan_id`, subtask id, provider id, …).
pub const MAX_ID_CHARS: usize = 128;
/// Longest free-text field (goal, evidence note).
pub const MAX_TEXT_CHARS: usize = 4 * 1024;
/// Most domains, capabilities or authorities on one document.
pub const MAX_LIST: usize = 64;
/// Condition AST depth.
pub const MAX_CONDITION_DEPTH: usize = 16;
/// Condition AST node count.
pub const MAX_CONDITION_NODES: usize = 64;
/// JSON walk depth when scanning hostile payloads.
pub const MAX_JSON_DEPTH: usize = 16;
/// Most keys in one JSON object while scanning.
pub const MAX_JSON_KEYS: usize = 256;
/// SHA-256 hex digest length.
pub const DIGEST_HEX_LEN: usize = 64;
/// Persisted run state (all steps and their events; no media).
pub const MAX_RUN_STATE_BYTES: usize = 1024 * 1024;

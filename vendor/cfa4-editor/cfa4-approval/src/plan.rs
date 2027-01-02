//! E1: atomic, revision-bound edit plans (`plan.prepare` / `plan.commit` / `plan.discard`).
//!
//! A prepared plan is bound to the revision the caller saw. A later commit whose project has moved
//! on is refused with [`PLAN_REVISION_CONFLICT`] and applies nothing. Tokens are single-use names;
//! this module does not apply anything to a project (the engine does that, as one undo step).

use serde::{Deserialize, Serialize};

use crate::error::ApprovalError;

/// Stable error code when `base_revision` is not the project's current revision.
pub const PLAN_REVISION_CONFLICT: &str = "PLAN_REVISION_CONFLICT";

/// The most steps one plan may hold.
pub const MAX_STEPS: usize = 64;
/// The most prepared plans a session keeps at once.
pub const MAX_PREPARED: usize = 8;
/// The longest token the gate accepts.
pub const MAX_TOKEN: usize = 64;

/// One command in a plan: a stable command id and its JSON parameters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    pub id: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

/// What `plan.prepare` reports about the dry run: the steps that ran and whether the project
/// document would change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanDiff {
    pub steps: Vec<String>,
    pub project_changed: bool,
}

/// The handle `plan.prepare` returns. `token` is what `plan.commit` and `plan.discard` take.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedPlan {
    pub token: String,
    pub diff: PlanDiff,
    pub base_revision: u64,
}

/// Refuse a plan whose `base_revision` is not `current`. The error code is [`PLAN_REVISION_CONFLICT`].
pub fn check_revision(base_revision: u64, current: u64) -> Result<(), ApprovalError> {
    if base_revision != current {
        return Err(ApprovalError::new(
            PLAN_REVISION_CONFLICT,
            format!("plan expected revision {base_revision}, project is at {current}; nothing was changed"),
        ));
    }
    Ok(())
}

/// A token is 1 to [`MAX_TOKEN`] characters of ASCII letters, digits, `-` or `_`.
pub fn valid_token(token: &str) -> bool {
    let n = token.len();
    n > 0 && n <= MAX_TOKEN && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The deterministic token of the `n`th prepared plan of a session (`e1-1`, `e1-2`, …).
pub fn token_for(n: u64) -> String {
    format!("e1-{n}")
}

/// Checks a plan before the dry run: at least one step, at most [`MAX_STEPS`], every id a plain
/// command name, no nested `plan.*` step.
pub fn check_steps(steps: &[PlanStep]) -> Result<(), ApprovalError> {
    if steps.is_empty() {
        return Err(ApprovalError::new("PLAN_EMPTY", "a plan needs at least one step"));
    }
    if steps.len() > MAX_STEPS {
        return Err(ApprovalError::new("PLAN_TOO_MANY_STEPS", format!("a plan holds at most {MAX_STEPS} steps")));
    }
    for (i, step) in steps.iter().enumerate() {
        if step.id.is_empty() || step.id.len() > 128 || step.id.chars().any(char::is_control) {
            return Err(ApprovalError::new("PLAN_BAD_STEP", format!("step {i} has no usable command id")));
        }
        if step.id.starts_with("plan.") {
            return Err(ApprovalError::new("PLAN_NESTED", format!("step {i} (`{}`) cannot nest a plan command", step.id)));
        }
    }
    Ok(())
}

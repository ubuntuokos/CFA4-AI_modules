//! The `skill.state` projection (CFA4-SKILLS-PLAN-001 P-O1, 11.4): skill id → the router's skill state.
//!
//! The `skillqa` registry is the only source of truth (SK-O1); this is a read-only view of it and writes
//! nothing. It fails closed: whatever cannot be read, parsed or recognised is [`SkillState::Quarantined`],
//! and `problem` says why.

use std::io::Read;
use std::path::Path;

use serde_json::{Value, json};

use crate::envelope::SkillsError;
use crate::registry::{MAX_FILE, latest_report};

/// The schema name of [`StateView::to_json`] (`docs/development/skillevaluator/schemas/cfa4.skillqa.state.v1.schema.json`).
pub const STATE_SCHEMA: &str = "cfa4.skillqa.state/1";

/// Every state `skillqa` writes into `state.jsonl`. `validated` and `reviewed` are informational entries.
pub const SKILLQA_STATES: [&str; 10] = ["imported", "validated", "reviewed", "approved", "review", "blocked", "quarantined", "active", "disabled", "released"];

/// The entries that move the exposure state (`LIFECYCLE` in `skillqa/lifecycle.py`).
const LIFECYCLE: [&str; 7] = ["approved", "review", "blocked", "quarantined", "active", "disabled", "released"];

/// The router's skill state (`cfa4-workforce` uses the same names).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillState {
    Accepted,
    Quarantined,
    Rejected,
}

impl SkillState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "ACCEPTED",
            Self::Quarantined => "QUARANTINED",
            Self::Rejected => "REJECTED",
        }
    }
}

/// The projection of one skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateView {
    pub input_sha256: String,
    pub state: SkillState,
    /// The registry's own state; `None` when it is unknown.
    pub skillqa_state: Option<&'static str>,
    /// The newest stored report, when it is valid and belongs to this skill.
    pub report_id: Option<String>,
    /// A stable code saying why the projection failed closed; `None` when the registry was read cleanly.
    pub problem: Option<&'static str>,
}

impl StateView {
    pub fn to_json(&self) -> Value {
        json!({
            "schema": STATE_SCHEMA,
            "input_sha256": self.input_sha256,
            "state": self.state.as_str(),
            "skillqa_state": self.skillqa_state,
            "report_id": self.report_id,
            "problem": self.problem,
        })
    }
}

/// A JSON-lines file as a list of objects. A missing file is empty; an oversized or broken one is an error
/// (skipping a damaged line could hide a quarantine).
fn read_lines(path: &Path) -> Result<Vec<Value>, ()> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(()),
    };
    let mut text = String::new();
    file.take(MAX_FILE + 1).read_to_string(&mut text).map_err(|_| ())?;
    if text.len() as u64 > MAX_FILE {
        return Err(());
    }
    text.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str::<Value>(l).ok().filter(Value::is_object).ok_or(())).collect()
}

fn text<'a>(entry: &'a Value, key: &str) -> Option<&'a str> {
    entry.get(key).and_then(Value::as_str)
}

fn passes(gate: Option<&str>) -> bool {
    matches!(gate, Some("PASS" | "WARN"))
}

/// What the state log says: the current registry state, and whether it is an activation that counts.
fn evaluate_log(entries: &[Value]) -> (Option<&'static str>, bool) {
    let known = |s: &str| SKILLQA_STATES.iter().copied().find(|k| *k == s);
    let moving = entries.iter().rposition(|e| text(e, "state").is_some_and(|s| LIFECYCLE.contains(&s)));
    let Some(at) = moving.or_else(|| entries.len().checked_sub(1)) else { return (None, false) };
    // An entry after the current one that this code does not know may be a newer, stricter state.
    if entries.iter().skip(at).any(|e| text(e, "state").and_then(known).is_none()) {
        return (None, false);
    }
    let Some(entry) = entries.get(at) else { return (None, false) };
    let state = text(entry, "state").and_then(known);
    // A person activated it, without an override, after a PASS or WARN gate.
    let accepted = state == Some("active")
        && text(entry, "actor_kind") == Some("os_user")
        && entry.get("override_reason").is_none_or(Value::is_null)
        && passes(entries.iter().take(at).rev().find(|e| e.get("gate").is_some()).and_then(|e| text(e, "gate")));
    (state, accepted)
}

/// Projects one skill. `skill_id` is the full `input_sha256`; a consumer pins the content, never a prefix.
///
/// The only error is a malformed id. Everything else is a view: see the module description.
pub fn skill_state(root: &Path, skill_id: &str) -> Result<StateView, SkillsError> {
    if skill_id.len() != 64 || !skill_id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(SkillsError::BadId("a full skill id is 64 lower-case hex characters".into()));
    }
    let mut view = StateView { input_sha256: skill_id.into(), state: SkillState::Quarantined, skillqa_state: None, report_id: None, problem: None };
    let dir = root.join(skill_id);
    if !dir.join("manifest.json").is_file() {
        view.problem = Some("SKILL_NOT_FOUND");
        return Ok(view);
    }
    let (Ok(states), Ok(reviews)) = (read_lines(&dir.join("state.jsonl")), read_lines(&dir.join("reviews.jsonl"))) else {
        view.problem = Some("SKILL_REGISTRY_INVALID");
        return Ok(view);
    };
    let (state, mut accepted) = evaluate_log(&states);
    view.skillqa_state = state;
    if state.is_none() {
        view.problem = Some("SKILL_STATE_UNKNOWN");
    }
    match latest_report(&dir) {
        // No report, no acceptance: a consumer records the report id of what it relied on (SK-O4).
        None => {
            if accepted {
                view.problem = Some("SKILL_REPORT_MISSING");
                accepted = false;
            }
        }
        Some(Ok(report)) if text(&report, "input_sha256") == Some(skill_id) => {
            view.report_id = text(&report, "report_id").map(str::to_string);
            accepted &= passes(text(&report, "gate"));
        }
        Some(_) => {
            view.problem = Some("SKILL_REPORT_INVALID");
            accepted = false;
        }
    }
    let rejected = reviews.iter().rev().find(|r| text(r, "input_sha256") == Some(skill_id)).is_some_and(|r| text(r, "verdict") == Some("REJECT"));
    view.state = match (rejected, accepted) {
        (true, _) => SkillState::Rejected,
        (false, true) => SkillState::Accepted,
        (false, false) => SkillState::Quarantined,
    };
    Ok(view)
}

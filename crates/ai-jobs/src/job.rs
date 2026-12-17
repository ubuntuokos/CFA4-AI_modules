//! The AI job spec: the `ai.job` row this crate will write (plan 4. pont, `job` modul).
//!
//! It follows the `IndexJob` pattern of `cfa4-tasks`: the task id is
//! `<prefix>-<uuid>-<n>`, so the id alone says which job a task or checkpoint belongs to, and
//! submitting the same job twice is the same id. Nothing here touches a database.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::AiJobsError;

/// Prefix of every AI job task id.
pub const ID_PREFIX: &str = "ai-job-";
/// Longest capability name (for example `media.summary`).
pub const MAX_CAPABILITY: usize = 64;
/// Longest implementation name.
pub const MAX_IMPLEMENTATION: usize = 128;
/// Largest serialised `route_decision` accepted (hostile input bound).
pub const MAX_ROUTE_DECISION_BYTES: usize = 64 * 1024;

/// What one AI job is: one capability, one implementation, one task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiJobSpec {
    /// The capability asked for, for example `media.summary`.
    pub capability: String,
    /// The implementation that serves it.
    pub implementation: String,
    /// The `cfa4-tasks` task id: `<prefix>-<uuid>-<n>`.
    pub task_id: String,
    /// The route decision that chose the implementation (stored as JSON).
    pub route_decision: Value,
}

pub(crate) fn valid_name(text: &str, max: usize) -> bool {
    !text.is_empty() && text.len() <= max && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
}

fn valid_prefix(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 32
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) })
}

impl AiJobSpec {
    /// A job spec; capability and implementation are lower-case names, the task id has the
    /// `<prefix>-<uuid>-<n>` shape and `route_decision` is under its size bound.
    pub fn new(capability: &str, implementation: &str, task_id: &str, route_decision: Value) -> Result<Self, AiJobsError> {
        let spec = Self { capability: capability.to_owned(), implementation: implementation.to_owned(), task_id: task_id.to_owned(), route_decision };
        spec.validate()?;
        Ok(spec)
    }

    /// Every problem with this spec; `Ok(())` when it is usable.
    pub fn validate(&self) -> Result<(), AiJobsError> {
        if !valid_name(&self.capability, MAX_CAPABILITY) {
            return Err(AiJobsError::JobField("capability"));
        }
        if !valid_name(&self.implementation, MAX_IMPLEMENTATION) {
            return Err(AiJobsError::JobField("implementation"));
        }
        if Self::parse_task_id(&self.task_id).is_none() {
            return Err(AiJobsError::JobTaskId(self.task_id.clone()));
        }
        let bytes = serde_json::to_vec(&self.route_decision).map_err(|_| AiJobsError::JobRouteTooLarge)?;
        if bytes.len() > MAX_ROUTE_DECISION_BYTES {
            return Err(AiJobsError::JobRouteTooLarge);
        }
        Ok(())
    }

    /// The task id for a job: `<prefix>-<uuid>-<n>`, with a lower-case UUID and `n` at least 1.
    pub fn make_task_id(prefix: &str, uuid: &str, generation: u64) -> Result<String, AiJobsError> {
        if !valid_prefix(prefix) || !is_uuid(uuid) || generation == 0 {
            return Err(AiJobsError::JobTaskId(format!("{prefix}-{uuid}-{generation}")));
        }
        Ok(format!("{prefix}-{uuid}-{generation}"))
    }

    /// The prefix, asset UUID and generation of a task id; `None` for any other text.
    pub fn parse_task_id(id: &str) -> Option<(String, String, u64)> {
        let (rest, digits) = id.rsplit_once('-')?;
        let generation: u64 = digits.parse().ok()?;
        if generation == 0 || generation.to_string() != digits {
            return None;
        }
        let cut = rest.len().checked_sub(36)?;
        let (head, uuid) = rest.split_at_checked(cut)?;
        let prefix = head.strip_suffix('-')?;
        (valid_prefix(prefix) && is_uuid(uuid)).then(|| (prefix.to_owned(), uuid.to_owned(), generation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ASSET: &str = "0190a000-0000-7000-8000-000000000001";

    #[test]
    fn the_task_id_names_prefix_uuid_and_generation() {
        let id = AiJobSpec::make_task_id("ai-job", ASSET, 7).unwrap();
        assert_eq!(id, format!("ai-job-{ASSET}-7"));
        assert_eq!(AiJobSpec::parse_task_id(&id), Some(("ai-job".to_owned(), ASSET.to_owned(), 7)));
        for bad in [
            String::new(),
            "ai-job".into(),
            format!("ai-job-{ASSET}"),
            format!("ai-job-{ASSET}-"),
            format!("ai-job-{ASSET}-0"),
            format!("ai-job-{ASSET}-07"),
            format!("ai-job-{ASSET}-+7"),
            format!("ai-job-{ASSET}-7x"),
            format!("ai-job-{ASSET}-99999999999999999999999"),
            format!("ai-job-{}-1", ASSET.to_uppercase()),
            format!("AI-job-{ASSET}-1"),
            format!("-ai-job-{ASSET}-1"),
            "ai-job-é0190a000-0000-7000-8000-00000000000-1".into(),
        ] {
            assert_eq!(AiJobSpec::parse_task_id(&bad), None, "{bad:?}");
        }
        assert!(AiJobSpec::make_task_id("ai-job", ASSET, 0).is_err());
        assert!(AiJobSpec::make_task_id("Ai-job", ASSET, 1).is_err());
        assert!(AiJobSpec::make_task_id("ai-job", "nope", 1).is_err());
    }

    #[test]
    fn a_good_spec_passes_and_bad_fields_get_stable_codes() {
        let id = AiJobSpec::make_task_id("ai-job", ASSET, 1).unwrap();
        let spec = AiJobSpec::new("media.summary", "local-llm", &id, json!({"route": "local"})).unwrap();
        assert_eq!(spec.validate(), Ok(()));

        let bad = AiJobSpec::new("Media.Summary", "local-llm", &id, json!({})).unwrap_err();
        assert_eq!(bad.code(), "AIJOB_JOB_FIELD");
        let bad = AiJobSpec::new("", "local-llm", &id, json!({})).unwrap_err();
        assert_eq!(bad.code(), "AIJOB_JOB_FIELD");
        let bad = AiJobSpec::new("media.summary", "", &id, json!({})).unwrap_err();
        assert_eq!(bad.code(), "AIJOB_JOB_FIELD");
        let bad = AiJobSpec::new("media.summary", "local-llm", "nope", json!({})).unwrap_err();
        assert_eq!(bad.code(), "AIJOB_JOB_TASK_ID");
        let bad = AiJobSpec::new("media.summary", "local-llm", &id, json!("x".repeat(MAX_ROUTE_DECISION_BYTES + 1))).unwrap_err();
        assert_eq!(bad.code(), "AIJOB_JOB_ROUTE_TOO_LARGE");
    }

    #[test]
    fn a_spec_refuses_unknown_json_fields() {
        let id = AiJobSpec::make_task_id("ai-job", ASSET, 1).unwrap();
        let text = format!(r#"{{"capability":"media.summary","implementation":"local-llm","taskId":"{id}","routeDecision":{{}},"extra":1}}"#);
        assert!(serde_json::from_str::<AiJobSpec>(&text).is_err());
    }
}

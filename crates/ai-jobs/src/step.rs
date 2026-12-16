//! One step of the decision loop (plan 4. pont, `step` modul): the observation, the model
//! response, the tool call request and its result.
//!
//! A step is stored as JSON (checkpoint detail, logs, audit payload), so [`Step::parse_json`]
//! treats its input as hostile: size bound, unknown fields refused, and no panic on any text
//! (AC-10). The model response is the `cfa4-ai-runtime-api` type, so no new response shape is
//! invented (D-A).

use cfa4_ai_runtime_api::InferenceResponse;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::AiJobsError;

/// Largest step JSON accepted (hostile input bound).
pub const MAX_STEP_BYTES: usize = 1024 * 1024;
/// Longest observation text.
pub const MAX_OBSERVATION_CHARS: usize = 64 * 1024;
/// Longest tool id in a tool call.
pub const MAX_TOOL_CHARS: usize = 64;
/// Longest error text in a tool result.
pub const MAX_ERROR_CHARS: usize = 4 * 1024;

/// A tool call the model asked for: the tool id and its JSON input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolCall {
    /// The tool id (an engine command id).
    pub tool: String,
    /// The arguments, as the model gave them.
    pub input: Value,
}

/// What the tool call returned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolResult {
    /// Whether the call succeeded.
    pub ok: bool,
    /// The tool's output (empty when it failed).
    pub output: Value,
    /// Why the call failed, if it did.
    pub error: Option<String>,
}

/// One step: what was observed, what the model answered, what was called and what came back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Step {
    /// Step number, starting at 1.
    pub number: u64,
    /// The observation the model saw.
    pub observation: String,
    /// The model response, when the model was called in this step.
    pub response: Option<InferenceResponse>,
    /// The tool call the model asked for, when it asked for one.
    pub tool_call: Option<ToolCall>,
    /// The tool result, when the call finished.
    pub tool_result: Option<ToolResult>,
}

impl Step {
    /// Parses one step from JSON and validates it.
    pub fn parse_json(text: &str) -> Result<Self, AiJobsError> {
        if text.len() > MAX_STEP_BYTES {
            return Err(AiJobsError::StepTooLarge);
        }
        let step: Self = serde_json::from_str(text).map_err(|e| AiJobsError::StepParse(e.to_string()))?;
        step.validate()?;
        Ok(step)
    }

    /// Every problem with this step; `Ok(())` when it is usable.
    pub fn validate(&self) -> Result<(), AiJobsError> {
        if self.number == 0 {
            return Err(AiJobsError::StepInvalid("number starts at 1"));
        }
        if self.observation.chars().count() > MAX_OBSERVATION_CHARS {
            return Err(AiJobsError::StepInvalid("observation is too long"));
        }
        if let Some(call) = &self.tool_call
            && (call.tool.trim().is_empty() || call.tool.chars().count() > MAX_TOOL_CHARS)
        {
            return Err(AiJobsError::StepInvalid("tool id is missing or too long"));
        }
        if let Some(result) = &self.tool_result {
            if self.tool_call.is_none() {
                return Err(AiJobsError::StepInvalid("a tool result needs a tool call"));
            }
            if result.error.as_ref().is_some_and(|e| e.chars().count() > MAX_ERROR_CHARS) {
                return Err(AiJobsError::StepInvalid("tool error is too long"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_step_round_trips_through_json() {
        let step = Step {
            number: 1,
            observation: "the timeline has 3 clips".into(),
            response: None,
            tool_call: Some(ToolCall { tool: "tasks.list".into(), input: json!({"limit": 10}) }),
            tool_result: Some(ToolResult { ok: true, output: json!({"tasks": []}), error: None }),
        };
        step.validate().unwrap();
        let text = serde_json::to_string(&step).unwrap();
        assert_eq!(Step::parse_json(&text).unwrap(), step);
    }

    #[test]
    fn unknown_fields_and_inconsistent_steps_get_stable_codes() {
        let unknown = r#"{"number":1,"observation":"x","extra":1}"#;
        assert_eq!(Step::parse_json(unknown).unwrap_err().code(), "AIJOB_STEP_PARSE");
        let result_only = serde_json::to_string(&json!({
            "number": 1, "observation": "x",
            "toolResult": {"ok": true, "output": {}, "error": null}
        }))
        .unwrap();
        assert_eq!(Step::parse_json(&result_only).unwrap_err().code(), "AIJOB_STEP_INVALID");
        let zero = serde_json::to_string(&json!({"number": 0, "observation": "x"})).unwrap();
        assert_eq!(Step::parse_json(&zero).unwrap_err().code(), "AIJOB_STEP_INVALID");
        let empty_tool = serde_json::to_string(&json!({
            "number": 1, "observation": "x", "toolCall": {"tool": " ", "input": {}}
        }))
        .unwrap();
        assert_eq!(Step::parse_json(&empty_tool).unwrap_err().code(), "AIJOB_STEP_INVALID");
    }

    #[test]
    fn hostile_step_json_is_refused_without_a_panic() {
        let big = format!(r#"{{"number":1,"observation":"{}"}}"#, "x".repeat(MAX_STEP_BYTES + 1));
        assert_eq!(Step::parse_json(&big).unwrap_err().code(), "AIJOB_STEP_TOO_LARGE");
        for bad in ["", "{", "null", "[]", "{\"number\":-1}", "{\"number\":1e999}", "{\"number\":\"1\"}", "{\"number\":1,\"observation\":\"\\ud800\"}"] {
            assert!(Step::parse_json(bad).is_err(), "{bad:?}");
        }
        let long_obs = serde_json::to_string(&json!({"number": 1, "observation": "x".repeat(MAX_OBSERVATION_CHARS + 1)})).unwrap();
        assert_eq!(Step::parse_json(&long_obs).unwrap_err().code(), "AIJOB_STEP_INVALID");
    }
}

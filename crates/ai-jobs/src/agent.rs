//! The agent manifest (plan 4. pont, `agent` modul; D-E): a versioned, file-based TOML document.
//!
//! The manifest gives the role, the instruction, the allowed tool ids, the model and the limits.
//! [`AgentManifest::from_toml`] refuses every bad input with a stable error code (AC-01): an
//! unknown field, an unknown tool id, a missing model, a limit outside its range or a document
//! over its size bound. [`AgentStage`] numbers the stages in running order; the number is the
//! queue checkpoint, exactly as `IndexStage` in `cfa4-tasks`.

use serde::{Deserialize, Serialize};

use crate::error::AiJobsError;

/// The manifest format version this crate reads.
pub const MANIFEST_VERSION: u32 = 1;
/// Largest manifest document accepted (hostile input bound).
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
/// Most tools one manifest may name.
pub const MAX_TOOLS: usize = 256;
/// Longest role name.
pub const MAX_ROLE_CHARS: usize = 64;
/// Longest instruction text.
pub const MAX_INSTRUCTION_CHARS: usize = 16 * 1024;
/// Longest model id.
pub const MAX_MODEL_CHARS: usize = 128;

/// Bounds of each limit. A manifest outside them is refused with `AIJOB_MANIFEST_LIMIT`.
pub const MAX_STEPS_BOUND: u64 = 1_000_000;
/// One week of wall time.
pub const MAX_WALL_TIME_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// Most tool calls one run may make.
pub const MAX_TOOL_CALLS_BOUND: u64 = 1_000_000;
/// Most output tokens one run may spend.
pub const MAX_OUTPUT_TOKENS_BOUND: u64 = 16_777_216;

/// The limits of one run (plan 5. pont).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// Most steps the loop may take.
    pub max_steps: u64,
    /// Wall-clock limit in milliseconds (UTC ms, given by the caller).
    pub wall_time_ms: u64,
    /// Most tool calls the run may make.
    pub max_tool_calls: u64,
    /// Output budget in tokens.
    pub max_output_tokens: u64,
}

impl Limits {
    /// Checks each limit against its range. `tools` says whether the manifest names any tool: a
    /// manifest with tools needs room for at least one call.
    pub fn validate(&self, tools: bool) -> Result<(), AiJobsError> {
        if !(1..=MAX_STEPS_BOUND).contains(&self.max_steps) {
            return Err(AiJobsError::ManifestLimit("max_steps"));
        }
        if !(1..=MAX_WALL_TIME_MS).contains(&self.wall_time_ms) {
            return Err(AiJobsError::ManifestLimit("wall_time_ms"));
        }
        let low = u64::from(tools);
        if !(low..=MAX_TOOL_CALLS_BOUND).contains(&self.max_tool_calls) {
            return Err(AiJobsError::ManifestLimit("max_tool_calls"));
        }
        if !(1..=MAX_OUTPUT_TOKENS_BOUND).contains(&self.max_output_tokens) {
            return Err(AiJobsError::ManifestLimit("max_output_tokens"));
        }
        Ok(())
    }
}

/// An agent role: what it is, what it may do, with which model and how much at most.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentManifest {
    /// Format version; must be [`MANIFEST_VERSION`].
    pub version: u32,
    /// The role name, for example `assistant`.
    pub role: String,
    /// The instruction given to the model.
    pub instruction: String,
    /// The model id the role runs on.
    pub model: String,
    /// The tool ids the role may call (engine command ids).
    pub tools: Vec<String>,
    /// The limits of one run.
    pub limits: Limits,
}

/// The field name in a TOML error message (`unknown field \`x\`, expected …`).
fn quoted_field(message: &str, marker: &str) -> Option<String> {
    let rest = message.split_once(marker)?.1.trim_start();
    let rest = rest.strip_prefix('`')?;
    let (name, _) = rest.split_once('`')?;
    Some(name.to_owned())
}

impl AgentManifest {
    /// Parses a TOML manifest and validates it against the engine's tool catalog.
    pub fn from_toml(text: &str, known_tools: &[&str]) -> Result<Self, AiJobsError> {
        if text.len() > MAX_MANIFEST_BYTES {
            return Err(AiJobsError::ManifestTooLarge);
        }
        let manifest: Self = match toml::from_str(text) {
            Ok(m) => m,
            Err(e) => {
                let msg = e.message().to_owned();
                if let Some(field) = quoted_field(&msg, "unknown field") {
                    return Err(AiJobsError::ManifestUnknownField(field));
                }
                if let Some(field) = quoted_field(&msg, "missing field") {
                    if field == "model" {
                        return Err(AiJobsError::ManifestModelMissing);
                    }
                    return Err(AiJobsError::ManifestField(field));
                }
                return Err(AiJobsError::ManifestParse(msg));
            }
        };
        manifest.validate(known_tools)?;
        Ok(manifest)
    }

    /// Every problem with this manifest; `Ok(())` when it is usable.
    pub fn validate(&self, known_tools: &[&str]) -> Result<(), AiJobsError> {
        if self.version != MANIFEST_VERSION {
            return Err(AiJobsError::ManifestVersion(self.version));
        }
        if self.role.trim().is_empty() || self.role.chars().count() > MAX_ROLE_CHARS {
            return Err(AiJobsError::ManifestField("role".into()));
        }
        if self.instruction.trim().is_empty() || self.instruction.chars().count() > MAX_INSTRUCTION_CHARS {
            return Err(AiJobsError::ManifestField("instruction".into()));
        }
        if self.model.trim().is_empty() {
            return Err(AiJobsError::ManifestModelMissing);
        }
        if self.model.chars().count() > MAX_MODEL_CHARS {
            return Err(AiJobsError::ManifestField("model".into()));
        }
        if self.tools.len() > MAX_TOOLS {
            return Err(AiJobsError::ManifestField("tools".into()));
        }
        for (i, tool) in self.tools.iter().enumerate() {
            if tool.trim().is_empty() || tool.chars().count() > MAX_ROLE_CHARS {
                return Err(AiJobsError::ManifestField("tools".into()));
            }
            if self.tools[..i].contains(tool) {
                return Err(AiJobsError::ManifestDuplicateTool(tool.clone()));
            }
            if !known_tools.contains(&tool.as_str()) {
                return Err(AiJobsError::ManifestUnknownTool(tool.clone()));
            }
        }
        self.limits.validate(!self.tools.is_empty())
    }
}

/// The stages of one AI job run, in the order they run (plan 5. pont). The number is what the
/// queue stores as the task's checkpoint, so existing numbers never change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStage {
    /// Bringing the model into memory (`preparing_model`).
    PreparingModel,
    /// Loading the runtime and the model (`loading`).
    Loading,
    /// Planning the job against the queue (`planning`).
    Planning,
    /// The decision loop: one step is one model call (with or without a tool call).
    Step,
    /// Building the final result (`finalizing`).
    Finalizing,
}

impl AgentStage {
    /// Every stage, in running order.
    pub const ALL: [AgentStage; 5] = [AgentStage::PreparingModel, AgentStage::Loading, AgentStage::Planning, AgentStage::Step, AgentStage::Finalizing];

    /// The queue checkpoint number of this stage.
    pub fn number(self) -> u64 {
        match self {
            Self::PreparingModel => 0,
            Self::Loading => 1,
            Self::Planning => 2,
            Self::Step => 3,
            Self::Finalizing => 4,
        }
    }

    /// The stage with this checkpoint number; `None` for any other number.
    pub fn from_number(number: u64) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.number() == number)
    }

    /// The stage to run after the queue's last checkpoint: the first stage when there is none,
    /// `None` when the last stage is done (or the checkpoint is not one of ours).
    pub fn after_checkpoint(checkpoint: Option<u64>) -> Option<Self> {
        match checkpoint {
            None => Self::ALL.first().copied(),
            Some(n) => Self::from_number(n.checked_add(1)?),
        }
    }

    /// The name stored with the stage (logs, checkpoint detail).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PreparingModel => "preparing_model",
            Self::Loading => "loading",
            Self::Planning => "planning",
            Self::Step => "step",
            Self::Finalizing => "finalizing",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOOLS: &[&str] = &["tasks.list", "tasks.check", "ai.job.submit"];

    const GOOD: &str = r#"
version = 1
role = "assistant"
instruction = "Summarise the selected clips."
model = "local-llm-7b"
tools = ["tasks.list", "tasks.check"]

[limits]
max_steps = 20
wall_time_ms = 60000
max_tool_calls = 10
max_output_tokens = 4096
"#;

    fn code(text: &str) -> &'static str {
        AgentManifest::from_toml(text, TOOLS).unwrap_err().code()
    }

    #[test]
    fn a_good_manifest_loads() {
        let m = AgentManifest::from_toml(GOOD, TOOLS).unwrap();
        assert_eq!(m.version, MANIFEST_VERSION);
        assert_eq!((m.role.as_str(), m.model.as_str()), ("assistant", "local-llm-7b"));
        assert_eq!(m.tools, ["tasks.list", "tasks.check"]);
        assert_eq!(m.limits.max_steps, 20);
    }

    #[test]
    fn an_unknown_field_is_refused_at_the_top_and_in_limits() {
        let top = GOOD.replace("role = \"assistant\"", "role = \"assistant\"\ncolour = \"red\"");
        assert_eq!(code(&top), "AIJOB_MANIFEST_UNKNOWN_FIELD");
        let limits = GOOD.replace("max_steps = 20", "max_steps = 20\nretries = 3");
        assert_eq!(code(&limits), "AIJOB_MANIFEST_UNKNOWN_FIELD");
    }

    #[test]
    fn an_unknown_or_duplicate_tool_is_refused() {
        let unknown = GOOD.replace("tasks.check", "shell.exec");
        assert_eq!(code(&unknown), "AIJOB_MANIFEST_UNKNOWN_TOOL");
        let dup = GOOD.replace("tasks.check", "tasks.list");
        assert_eq!(code(&dup), "AIJOB_MANIFEST_DUPLICATE_TOOL");
    }

    #[test]
    fn a_missing_or_empty_model_is_refused() {
        let absent = GOOD.replace("model = \"local-llm-7b\"\n", "");
        assert_eq!(code(&absent), "AIJOB_MANIFEST_MODEL_MISSING");
        let empty = GOOD.replace("local-llm-7b", "   ");
        assert_eq!(code(&empty), "AIJOB_MANIFEST_MODEL_MISSING");
    }

    #[test]
    fn a_bad_limit_is_refused() {
        for (from, to) in [
            ("max_steps = 20", "max_steps = 0"),
            ("max_steps = 20", "max_steps = 1000001"),
            ("wall_time_ms = 60000", "wall_time_ms = 0"),
            ("max_tool_calls = 10", "max_tool_calls = 0"),
            ("max_output_tokens = 4096", "max_output_tokens = 0"),
            ("max_output_tokens = 4096", "max_output_tokens = 16777217"),
        ] {
            let bad = GOOD.replace(from, to);
            assert_eq!(code(&bad), "AIJOB_MANIFEST_LIMIT", "{to}");
        }
        // A negative number is not a TOML unsigned integer: a parse refusal, not a range check.
        assert_eq!(code(&GOOD.replace("max_output_tokens = 4096", "max_output_tokens = -1")), "AIJOB_MANIFEST_PARSE");
    }

    #[test]
    fn a_bad_version_or_field_is_refused() {
        assert_eq!(code(&GOOD.replace("version = 1", "version = 2")), "AIJOB_MANIFEST_VERSION");
        assert_eq!(code(&GOOD.replace("role = \"assistant\"", "role = \"\"")), "AIJOB_MANIFEST_FIELD");
        assert_eq!(code(&GOOD.replace("Summarise the selected clips.", "")), "AIJOB_MANIFEST_FIELD");
    }

    #[test]
    fn hostile_manifests_are_refused_without_a_panic() {
        let big = format!("{}\n{}", GOOD, "#".repeat(MAX_MANIFEST_BYTES + 1));
        assert_eq!(code(&big), "AIJOB_MANIFEST_TOO_LARGE");
        for bad in ["", "not toml [", "version = ", "version = \"one\"", GOOD.get(..GOOD.len() / 2).unwrap_or("")] {
            assert!(AgentManifest::from_toml(bad, TOOLS).is_err(), "{bad:?}");
        }
        assert_eq!(code("role = \"assistant\""), "AIJOB_MANIFEST_FIELD");
        // A huge tool list is refused by the bound, not by memory.
        let tools = (0..=MAX_TOOLS).map(|i| format!("\"t{i}\"")).collect::<Vec<_>>().join(",");
        let many = GOOD.replace("[\"tasks.list\", \"tasks.check\"]", &format!("[{tools}]"));
        assert_eq!(code(&many), "AIJOB_MANIFEST_FIELD");
    }

    #[test]
    fn an_empty_tool_list_allows_zero_tool_calls() {
        let no_tools = GOOD.replace("tools = [\"tasks.list\", \"tasks.check\"]", "tools = []").replace("max_tool_calls = 10", "max_tool_calls = 0");
        let m = AgentManifest::from_toml(&no_tools, TOOLS).unwrap();
        assert!(m.tools.is_empty());
        assert_eq!(m.limits.max_tool_calls, 0);
    }

    #[test]
    fn stage_numbers_are_frozen_and_checkpoints_continue_in_order() {
        assert_eq!(AgentStage::ALL.map(AgentStage::number), [0, 1, 2, 3, 4]);
        for s in AgentStage::ALL {
            assert_eq!(AgentStage::from_number(s.number()), Some(s));
            assert_eq!(serde_json::to_string(&s).unwrap(), format!("\"{}\"", s.as_str()));
        }
        assert_eq!(AgentStage::after_checkpoint(None), Some(AgentStage::PreparingModel));
        assert_eq!(AgentStage::after_checkpoint(Some(0)), Some(AgentStage::Loading));
        assert_eq!(AgentStage::after_checkpoint(Some(2)), Some(AgentStage::Step));
        assert_eq!(AgentStage::after_checkpoint(Some(3)), Some(AgentStage::Finalizing));
        assert_eq!(AgentStage::after_checkpoint(Some(4)), None, "all stages done");
        assert_eq!(AgentStage::after_checkpoint(Some(u64::MAX)), None, "a hostile checkpoint is not a stage");
        assert_eq!(AgentStage::from_number(99), None);
    }
}

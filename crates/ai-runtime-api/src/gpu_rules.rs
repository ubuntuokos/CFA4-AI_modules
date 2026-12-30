//! Human-approved GPU rules as a versioned planner input (`CFA4-DONOR-UPSTASH-WORKFLOW-001`
//! 8.3, `CFA4-MODEL-RUNTIME-MANAGER-001` 24A). The same requirements and rule-set version give
//! the same decision. A rule can only narrow or order validated paths, never admit one.

use serde::{Deserialize, Serialize};

use crate::DeviceProfile;

/// Longest text of one rule field.
const MAX_FIELD: usize = 256;

/// The hardware kind a rule or an experience row is about, independent of the device's index.
#[must_use]
pub fn device_fingerprint(device: &DeviceProfile) -> String {
    format!("{:?}:{}", device.vendor, device.model).to_ascii_lowercase().chars().take(MAX_FIELD).collect()
}

/// The three kinds of rule. A technology is written as `id@version`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GpuRuleContent {
    /// Never use this technology on this hardware (for one model, or for all).
    Exclude { technology: String, device_fingerprint: String, model_id: Option<String> },
    /// Ask for this much VRAM on top of a task's declared need on this hardware.
    VramMargin { device_fingerprint: String, margin_bytes: u64 },
    /// Among equally suitable validated paths, take this one for this model.
    Prefer { model_id: String, device_fingerprint: String, technology: String },
}

impl GpuRuleContent {
    /// Every text field is present and short, and a margin is not zero.
    #[must_use]
    pub fn is_well_formed(&self) -> bool {
        let text = |value: &str| !value.is_empty() && value.chars().count() <= MAX_FIELD;
        match self {
            Self::Exclude { technology, device_fingerprint, model_id } => text(technology) && text(device_fingerprint) && model_id.as_deref().is_none_or(text),
            Self::VramMargin { device_fingerprint, margin_bytes } => text(device_fingerprint) && *margin_bytes > 0,
            Self::Prefer { model_id, device_fingerprint, technology } => text(model_id) && text(device_fingerprint) && text(technology),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpuRule {
    pub id: String,
    pub content: GpuRuleContent,
}

/// The rules in force. Version 0 means that no rule was ever approved.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpuRuleSet {
    pub version: u64,
    pub rules: Vec<GpuRule>,
}

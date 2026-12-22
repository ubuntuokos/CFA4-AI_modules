//! Who asked. Grant and revoke are `human_only` (R5.12).

use serde::{Deserialize, Serialize};

/// Execution origin of a consent write. Only [`Self::HumanGui`] may grant or revoke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionOrigin {
    /// Qt6 GUI user gesture.
    HumanGui,
    Mcp,
    Cli,
    Api,
    Agent,
    Automation,
}

impl ExecutionOrigin {
    /// Whether this origin may run a `human_only` consent write.
    pub fn may_human_only(self) -> bool {
        matches!(self, Self::HumanGui)
    }
}

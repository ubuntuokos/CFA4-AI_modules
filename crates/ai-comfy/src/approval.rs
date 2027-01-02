//! The user's one-time approval of the managed ComfyUI install (R5.12: a human decision).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::ComfyError;
use crate::install::Layout;
use crate::pin::Pin;

/// Proof that the call comes from the GUI's own user-gesture path. Only that path creates one;
/// the control channel, MCP, CLI and automation never do (R5.12).
#[derive(Debug)]
pub struct HumanGesture {
    _private: (),
}

impl HumanGesture {
    /// For the GUI's user-gesture handler only.
    pub fn from_gui_gesture() -> Self {
        Self { _private: () }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub approved_at: u64,
    pub tag: String,
    /// What the user saw (source, version, size, licence), kept for the record.
    pub shown: String,
}

/// All approvals, keyed by pin digest.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approvals {
    entries: BTreeMap<String, Approval>,
}

impl Approvals {
    pub fn new() -> Self {
        Self::default()
    }

    /// The text of the approval window: source, version, size and licence.
    pub fn summary(pin: &Pin) -> String {
        format!("{} · {} · {} MiB · {}", pin.source_url, pin.tag, pin.size_bytes.div_ceil(1024 * 1024), pin.licence)
    }

    /// Records the approval of exactly this pin. The time comes from the caller (Unix seconds).
    pub fn approve(&mut self, pin: &Pin, approved_at: u64, _gesture: &HumanGesture) -> Result<(), ComfyError> {
        pin.validate()?;
        self.entries.insert(pin.digest(), Approval { approved_at, tag: pin.tag.clone(), shown: Self::summary(pin) });
        Ok(())
    }

    /// Withdraws the approval of this pin (also a human decision).
    pub fn revoke(&mut self, pin: &Pin, _gesture: &HumanGesture) -> bool {
        self.entries.remove(&pin.digest()).is_some()
    }

    pub fn is_approved(&self, pin: &Pin) -> bool {
        self.entries.contains_key(&pin.digest())
    }

    pub fn to_json(&self) -> Result<String, ComfyError> {
        serde_json::to_string_pretty(self).map_err(|e| ComfyError::BadRecord(e.to_string()))
    }

    /// Writes the approvals into the managed directory.
    pub fn save(&self, layout: &Layout) -> Result<(), ComfyError> {
        crate::config::write_managed(&layout.approvals(), self.to_json()?.as_bytes())
    }

    pub fn from_json(text: &str) -> Result<Self, ComfyError> {
        if text.len() > 1024 * 1024 {
            return Err(ComfyError::BadRecord("approvals file too large".into()));
        }
        serde_json::from_str(text).map_err(|e| ComfyError::BadRecord(e.to_string()))
    }
}

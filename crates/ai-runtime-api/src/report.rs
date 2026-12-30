//! The execution report every answer and error carries, and the model compile result
//! (CFA4-MODEL-RUNTIME-MANAGER-001 MR-15, plan §8).
//!
//! `None` is unknown, never zero: a value that cannot be measured is absent. The compatibility
//! verdict is the AHTO one ([`CompatibilityResult`]); this module does not judge or choose.

use serde::{Deserialize, Serialize};

use crate::{CompatibilityResult, DeviceId, DevicePreference, ModelId, RuntimeError};

/// A change from what was asked to what ran. A fallback is always written down.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fallback {
    pub from: String,
    pub to: String,
    pub reason: String,
}

/// What ran, on what, and at what cost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionReport {
    /// The provider id of the backend.
    pub backend: String,
    pub backend_version: Option<String>,
    pub model_id: ModelId,
    pub model_sha256: Option<String>,
    pub device_requested: Option<DevicePreference>,
    pub device_used: Option<DeviceId>,
    pub inference_ms: Option<u64>,
    pub compile_ms: Option<u64>,
    pub peak_ram_bytes: Option<u64>,
    pub peak_vram_bytes: Option<u64>,
    pub peak_npu_bytes: Option<u64>,
    pub precision: Option<String>,
    pub compatibility: Option<CompatibilityResult>,
    pub fallback: Option<Fallback>,
    /// [`RuntimeError::code`] of a failed run.
    pub error_code: Option<String>,
    /// Vendor detail for people; never parsed to make a decision.
    pub diagnostics: Vec<String>,
}

impl ExecutionReport {
    /// A report that only knows which backend and model it is about.
    #[must_use]
    pub fn new(backend: impl Into<String>, model_id: impl Into<ModelId>) -> Self {
        Self {
            backend: backend.into(),
            backend_version: None,
            model_id: model_id.into(),
            model_sha256: None,
            device_requested: None,
            device_used: None,
            inference_ms: None,
            compile_ms: None,
            peak_ram_bytes: None,
            peak_vram_bytes: None,
            peak_npu_bytes: None,
            precision: None,
            compatibility: None,
            fallback: None,
            error_code: None,
            diagnostics: Vec::new(),
        }
    }

    /// Refuses a report that hides a device change: a specific device was asked, another one ran
    /// and no [`Fallback`] with a reason says so. Requests for `Auto`, a backend kind or the CPU
    /// cannot be checked from the device id alone.
    pub fn validate(&self) -> Result<(), RuntimeError> {
        if let Some(f) = &self.fallback
            && f.reason.trim().is_empty()
        {
            return Err(RuntimeError::InvalidRequest("a fallback needs a reason".into()));
        }
        match (&self.device_requested, &self.device_used) {
            (Some(DevicePreference::Specific(asked)), Some(used)) if asked != used && self.fallback.is_none() => {
                Err(RuntimeError::InvalidRequest("another device ran and no fallback is reported".into()))
            }
            _ => Ok(()),
        }
    }
}

/// The result of compiling a model for a device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompileOutcome {
    pub compile_ms: Option<u64>,
    /// SHA-256 of the compiled file, if the runtime writes one.
    pub artifact_sha256: Option<String>,
}

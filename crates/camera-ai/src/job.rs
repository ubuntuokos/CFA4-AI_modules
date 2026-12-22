//! Map a Camera AI capability onto the existing `ai-jobs` spec. No download, no runtime start.

use cfa4_ai_jobs::AiJobSpec;
use serde_json::json;

use crate::error::CameraAiError;
use crate::suggest::{AnalyzeOptions, Capability};

/// Implementation names recorded on the job row.
pub const IMPL_CPU: &str = "cpu-classical";
pub const IMPL_FALLBACK: &str = "cpu-fallback";
pub const IMPL_MODEL: &str = "local-model";

/// Build a validated [`AiJobSpec`] for one capability.
pub fn job_spec(cap: Capability, task_id: &str, opts: &AnalyzeOptions) -> Result<AiJobSpec, CameraAiError> {
    let implementation = if !opts.ai_enabled {
        IMPL_CPU
    } else if opts.model_ready {
        IMPL_MODEL
    } else {
        IMPL_FALLBACK
    };
    let route = json!({
        "capability": cap.id(),
        "implementation": implementation,
        "aiEnabled": opts.ai_enabled,
        "modelReady": opts.model_ready,
        "download": false,
        "device": if opts.ai_enabled && opts.model_ready { "auto" } else { "cpu" }
    });
    AiJobSpec::new(cap.id(), implementation, task_id, route).map_err(|e| CameraAiError::Job(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::suggest::Capability;

    const TASK: &str = "ai-job-0190a000-0000-7000-8000-000000000001-1";

    #[test]
    fn job_spec_uses_ai_jobs_capability_ids_and_never_downloads() {
        let spec = job_spec(Capability::Motion, TASK, &AnalyzeOptions::default()).unwrap();
        assert_eq!(spec.capability, "camera.motion");
        assert_eq!(spec.implementation, IMPL_CPU);
        assert_eq!(spec.route_decision["download"], false);
        spec.validate().unwrap();
        let fallback = AnalyzeOptions { ai_enabled: true, ..AnalyzeOptions::default() };
        let spec = job_spec(Capability::Lens, TASK, &fallback).unwrap();
        assert_eq!(spec.implementation, IMPL_FALLBACK);
        assert_eq!(spec.route_decision["device"], "cpu");
    }
}

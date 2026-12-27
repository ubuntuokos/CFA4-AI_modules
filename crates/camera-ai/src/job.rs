//! Map a Camera AI capability onto the existing `ai-jobs` spec. No download, no runtime start.

use cfa4_ai_jobs::AiJobSpec;
use serde_json::json;

use crate::error::CameraAiError;
use crate::suggest::{AnalysisPath, AnalyzeOptions, Capability, admit_route};

/// Implementation names recorded on the job row.
pub const IMPL_CPU: &str = "cpu-classical";
pub const IMPL_MODEL: &str = "local-model";

/// Build a validated [`AiJobSpec`] for one capability.
pub fn job_spec(cap: Capability, task_id: &str, opts: &AnalyzeOptions) -> Result<AiJobSpec, CameraAiError> {
    let path = admit_route(cap, opts)?;
    let implementation = match path {
        AnalysisPath::Cpu => IMPL_CPU,
        AnalysisPath::Model => IMPL_MODEL,
    };
    let route = json!({
        "capability": cap.id(),
        "implementation": implementation,
        "aiEnabled": opts.ai_enabled,
        "modelReady": opts.model_ready,
        "gpuAvailable": opts.gpu_available,
        "download": false,
        "device": if path == AnalysisPath::Model { "auto" } else { "cpu" }
    });
    AiJobSpec::new(cap.id(), implementation, task_id, route).map_err(|e| CameraAiError::Job(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::suggest::Capability;
    use serde_json::json;

    const TASK: &str = "ai-job-0190a000-0000-7000-8000-000000000001-1";

    #[test]
    fn job_spec_uses_ai_jobs_capability_ids_and_never_downloads() {
        let spec = job_spec(Capability::Motion, TASK, &AnalyzeOptions::default()).unwrap();
        assert_eq!(spec.capability, "camera.motion");
        assert_eq!(spec.implementation, IMPL_CPU);
        assert_eq!(spec.route_decision["download"], false);
        spec.validate().unwrap();
        let blocked = AnalyzeOptions { ai_enabled: true, ..AnalyzeOptions::default() };
        let err = job_spec(Capability::Lens, TASK, &blocked).unwrap_err();
        assert_eq!(err.code(), "CAMAI_UNAVAILABLE");
        let ready = AnalyzeOptions {
            ai_enabled: true,
            model_ready: true,
            gpu_available: true,
            license_accepted: true,
            model_output: Some(json!({"kind": "normal"})),
            ..AnalyzeOptions::default()
        };
        let spec = job_spec(Capability::Lens, TASK, &ready).unwrap();
        assert_eq!(spec.implementation, IMPL_MODEL);
        assert_eq!(spec.route_decision["device"], "auto");
    }
}

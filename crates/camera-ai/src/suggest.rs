//! Suggestions: preview + rationale + pending human approval. Analysis never writes approved data.

use cfa4_ai_jobs::ApprovalStatus;
use cfa4_ai_jobs::cpu_policy::{CpuDecision, TaskClassPolicy};
use cfa4_ai_runtime_api::{BackendKind, DeviceDescriptor, DevicePreference, InferenceTask};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::analyze::{classify_lens, classify_motion, classify_production, classify_scene, match_virtual};
use crate::error::CameraAiError;
use crate::input::Observation;
use crate::language;

/// The five F8 capabilities.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Motion,
    Lens,
    VirtualMatch,
    Scene,
    Production,
}

impl Capability {
    /// Job / command capability id (`camera.motion`, …).
    pub fn id(self) -> &'static str {
        match self {
            Self::Motion => "camera.motion",
            Self::Lens => "camera.lens",
            Self::VirtualMatch => "camera.virtual_match",
            Self::Scene => "camera.scene",
            Self::Production => "camera.production",
        }
    }

    /// Parse a capability id.
    pub fn parse(id: &str) -> Result<Self, CameraAiError> {
        match id {
            "camera.motion" => Ok(Self::Motion),
            "camera.lens" => Ok(Self::Lens),
            "camera.virtual_match" => Ok(Self::VirtualMatch),
            "camera.scene" => Ok(Self::Scene),
            "camera.production" => Ok(Self::Production),
            other => Err(CameraAiError::UnknownCapability(other.to_owned())),
        }
    }

    /// All five capabilities, in plan order.
    pub fn all() -> [Self; 5] {
        [Self::Motion, Self::Lens, Self::VirtualMatch, Self::Scene, Self::Production]
    }
}

/// How the suggestion was produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisPath {
    Cpu,
    Model,
}

/// Options for one analysis. The crate never downloads a model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnalyzeOptions {
    /// When false, the classical CPU path runs. When true, a missing model or GPU blocks.
    #[serde(default)]
    pub ai_enabled: bool,
    /// True only when a user-installed local model is already `Ready`. Never triggers a download.
    #[serde(default)]
    pub model_ready: bool,
    /// True when an eligible accelerator is available. Missing GPU with AI enabled is `AIJOB_CPU_PROHIBITED`.
    #[serde(default)]
    pub gpu_available: bool,
    /// True when the person has already accepted this model's terms.
    #[serde(default)]
    pub license_accepted: bool,
    /// True when the user-installed model's licence is missing or unknown. Never a prohibition.
    #[serde(default)]
    pub license_unknown: bool,
    /// Optional already-computed model JSON. Required on the model path; never fetched here.
    #[serde(default)]
    pub model_output: Option<Value>,
    /// Requested language (UI / rationale locale). Unknown codes are refused.
    #[serde(default)]
    pub language: Option<String>,
}

/// One suggestion awaiting a person.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Suggestion {
    pub id: String,
    pub capability: String,
    pub camera_id: String,
    pub preview: Value,
    pub rationale: String,
    pub path: AnalysisPath,
    pub language: String,
    pub status: ApprovalStatus,
    pub warnings: Vec<String>,
}

fn rationale_for(cap: Capability, preview: &Value, path: AnalysisPath) -> String {
    let path_note = match path {
        AnalysisPath::Cpu => "CPU classical analysis",
        AnalysisPath::Model => "local model output refined on the CPU preview",
    };
    match cap {
        Capability::Motion => format!("{path_note}: motion class `{}`.", preview.get("class").and_then(Value::as_str).unwrap_or("unknown")),
        Capability::Lens => format!("{path_note}: lens kind `{}`.", preview.get("kind").and_then(Value::as_str).unwrap_or("unknown")),
        Capability::VirtualMatch => format!("{path_note}: virtual camera matched = {}.", preview.get("matched").and_then(Value::as_bool).unwrap_or(false)),
        Capability::Scene => format!(
            "{path_note}: horizon `{}`, framing `{}`.",
            preview.get("horizon").and_then(Value::as_str).unwrap_or("unknown"),
            preview.get("framing").and_then(Value::as_str).unwrap_or("unknown")
        ),
        Capability::Production => format!("{path_note}: shot size `{}`.", preview.get("shotSize").and_then(Value::as_str).unwrap_or("unknown")),
    }
}

fn cpu_preview(cap: Capability, obs: &Observation) -> Result<Value, CameraAiError> {
    match cap {
        Capability::Motion => classify_motion(obs),
        Capability::Lens => classify_lens(obs),
        Capability::VirtualMatch => match_virtual(obs),
        Capability::Scene => classify_scene(obs),
        Capability::Production => classify_production(obs),
    }
}

fn cpu_device() -> DeviceDescriptor {
    DeviceDescriptor {
        id: "cpu0".into(),
        backend: BackendKind::Cpu,
        name: "cpu".into(),
        vendor: None,
        total_memory_bytes: None,
        available_memory_bytes: None,
        is_available: true,
        capability_tags: Vec::new(),
    }
}

fn gpu_device() -> DeviceDescriptor {
    DeviceDescriptor {
        id: "gpu0".into(),
        backend: BackendKind::Cuda,
        name: "gpu".into(),
        vendor: None,
        total_memory_bytes: None,
        available_memory_bytes: None,
        is_available: true,
        capability_tags: Vec::new(),
    }
}

fn devices_of(opts: &AnalyzeOptions) -> Vec<DeviceDescriptor> {
    let mut devices = vec![cpu_device()];
    if opts.gpu_available {
        devices.push(gpu_device());
    }
    devices
}

/// Admit one analysis route. AI off → classical CPU. AI on → model + GPU, otherwise block.
pub fn admit_route(cap: Capability, opts: &AnalyzeOptions) -> Result<AnalysisPath, CameraAiError> {
    if !opts.ai_enabled {
        return Ok(AnalysisPath::Cpu);
    }
    if !opts.model_ready {
        return Err(CameraAiError::Unavailable("local model is missing or not ready".into()));
    }
    let task = InferenceTask::Custom { capability: cap.id().to_owned() };
    match TaskClassPolicy::default_policy().decide(&task, &devices_of(opts), false) {
        CpuDecision::Accelerator => {}
        CpuDecision::Reject { reason } | CpuDecision::Queue { reason } => return Err(CameraAiError::CpuProhibited(reason)),
        CpuDecision::Cpu { .. } => {
            return Err(CameraAiError::CpuProhibited("camera AI is GPU-bound: CPU inference is prohibited".into()));
        }
    }
    // Known, acceptable licences need no extra acceptance (model manager: only warnings ask).
    // An unknown or otherwise warning licence asks once; it never prohibits.
    if opts.license_unknown && !opts.license_accepted {
        return Err(CameraAiError::NeedsAcceptance);
    }
    if opts.model_output.is_none() {
        return Err(CameraAiError::Unavailable("model is ready but no output was supplied".into()));
    }
    Ok(AnalysisPath::Model)
}

/// Device preference recorded on the route: CPU only when AI is disabled.
pub fn device_preference(opts: &AnalyzeOptions) -> DevicePreference {
    if opts.ai_enabled { DevicePreference::Auto } else { DevicePreference::CpuOnly }
}

/// Allowed backends: classical CPU only with AI disabled; otherwise accelerators.
pub fn allowed_backends(opts: &AnalyzeOptions) -> Vec<BackendKind> {
    if opts.ai_enabled { vec![BackendKind::Cuda, BackendKind::Vulkan, BackendKind::Rocm] } else { vec![BackendKind::Cpu] }
}

/// Build one suggestion. Does not write any store.
pub fn suggest(cap: Capability, obs: &Observation, opts: &AnalyzeOptions, suggestion_id: &str) -> Result<Suggestion, CameraAiError> {
    obs.validate()?;
    let language = language::resolve(opts.language.as_deref().or(obs.language.as_deref()))?.to_owned();
    if suggestion_id.is_empty() || suggestion_id.len() > 64 {
        return Err(CameraAiError::Field("suggestionId"));
    }
    let path = admit_route(cap, opts)?;
    let mut preview = cpu_preview(cap, obs)?;
    let mut warnings = Vec::new();
    if path == AnalysisPath::Model {
        if let Some(model) = &opts.model_output {
            preview = json!({ "cpu": preview, "model": model });
        }
        if opts.license_unknown {
            warnings.push("NeedsAcceptance: the model licence is unknown; a warning was shown and the terms were accepted once".into());
        }
    }
    let rationale = rationale_for(cap, preview.get("cpu").unwrap_or(&preview), path);
    Ok(Suggestion {
        id: suggestion_id.to_owned(),
        capability: cap.id().to_owned(),
        camera_id: obs.camera_id.clone(),
        preview,
        rationale,
        path,
        language,
        status: ApprovalStatus::PendingReview,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Observation;

    fn obs() -> Observation {
        Observation::parse_json(r#"{"cameraId":"cam-a","samples":[{"tick":0},{"tick":1}]}"#).unwrap()
    }

    fn model_opts() -> AnalyzeOptions {
        AnalyzeOptions {
            ai_enabled: true,
            model_ready: true,
            gpu_available: true,
            license_accepted: true,
            license_unknown: false,
            model_output: Some(json!({"class": "pan"})),
            language: None,
        }
    }

    #[test]
    fn every_capability_emits_preview_rationale_and_pending_review() {
        let observation = Observation::parse_json(
            r#"{"cameraId":"cam-a","lens":{"focalMm":35,"sensorWidthMm":36},"samples":[{"tick":0,"yawDeg":0},{"tick":10,"yawDeg":8}]}"#,
        )
        .unwrap();
        for cap in Capability::all() {
            let s = suggest(cap, &observation, &AnalyzeOptions::default(), "s1").unwrap();
            assert!(!s.preview.is_null());
            assert!(!s.rationale.is_empty());
            assert_eq!(s.status, ApprovalStatus::PendingReview);
            assert_eq!(s.path, AnalysisPath::Cpu);
        }
    }

    #[test]
    fn ai_disabled_uses_classical_cpu() {
        let s = suggest(Capability::Motion, &obs(), &AnalyzeOptions::default(), "s1").unwrap();
        assert_eq!(s.path, AnalysisPath::Cpu);
        assert_eq!(device_preference(&AnalyzeOptions::default()), DevicePreference::CpuOnly);
        assert_eq!(allowed_backends(&AnalyzeOptions::default()), vec![BackendKind::Cpu]);
    }

    #[test]
    fn ai_enabled_without_model_blocks() {
        let opts = AnalyzeOptions { ai_enabled: true, gpu_available: true, ..AnalyzeOptions::default() };
        let err = suggest(Capability::Motion, &obs(), &opts, "s2").unwrap_err();
        assert_eq!(err.code(), "CAMAI_UNAVAILABLE");
    }

    #[test]
    fn ai_enabled_without_gpu_is_cpu_prohibited() {
        let opts = AnalyzeOptions {
            ai_enabled: true,
            model_ready: true,
            gpu_available: false,
            license_accepted: true,
            model_output: Some(json!({})),
            ..AnalyzeOptions::default()
        };
        let err = suggest(Capability::Motion, &obs(), &opts, "s3").unwrap_err();
        assert_eq!(err.code(), "AIJOB_CPU_PROHIBITED");
    }

    #[test]
    fn unknown_license_asks_for_acceptance_and_does_not_prohibit() {
        let opts = AnalyzeOptions { license_unknown: true, license_accepted: false, ..model_opts() };
        let err = suggest(Capability::Lens, &obs(), &opts, "s4").unwrap_err();
        assert_eq!(err.code(), "CAMAI_NEEDS_ACCEPTANCE");
        let accepted = AnalyzeOptions { license_unknown: true, license_accepted: true, ..model_opts() };
        let s = suggest(Capability::Lens, &obs(), &accepted, "s5").unwrap();
        assert_eq!(s.path, AnalysisPath::Model);
        assert!(s.warnings.iter().any(|w| w.contains("NeedsAcceptance")));
    }

    #[test]
    fn ready_model_and_gpu_use_the_model_path() {
        let s = suggest(Capability::Motion, &obs(), &model_opts(), "s6").unwrap();
        assert_eq!(s.path, AnalysisPath::Model);
        assert_eq!(device_preference(&model_opts()), DevicePreference::Auto);
    }

    #[test]
    fn known_license_does_not_need_extra_acceptance() {
        let opts = AnalyzeOptions { license_unknown: false, license_accepted: false, ..model_opts() };
        let s = suggest(Capability::Motion, &obs(), &opts, "s7").unwrap();
        assert_eq!(s.path, AnalysisPath::Model);
        assert!(s.warnings.is_empty());
    }
}

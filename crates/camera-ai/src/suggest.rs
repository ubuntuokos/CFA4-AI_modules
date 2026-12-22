//! Suggestions: preview + rationale + pending human approval. Analysis never writes approved data.

use cfa4_ai_jobs::ApprovalStatus;
use cfa4_ai_runtime_api::{BackendKind, DevicePreference};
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
    CpuFallback,
    Model,
}

/// Options for one analysis. The crate never downloads a model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnalyzeOptions {
    /// When false, the CPU path always runs.
    #[serde(default)]
    pub ai_enabled: bool,
    /// True only when a user-installed local model is already `Ready`. Never triggers a download.
    #[serde(default)]
    pub model_ready: bool,
    /// Optional already-computed model JSON. Ignored unless AI is enabled and the model is ready.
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
        AnalysisPath::CpuFallback => "CPU fallback (AI disabled or model not ready; no download)",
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

/// Device preference recorded on the route: CPU unless a ready model is used. Never a silent GPU-only path.
pub fn device_preference(opts: &AnalyzeOptions) -> DevicePreference {
    if opts.ai_enabled && opts.model_ready { DevicePreference::Auto } else { DevicePreference::CpuOnly }
}

/// Allowed backends for the CPU fallback contract: CPU is always present.
pub fn allowed_backends() -> Vec<BackendKind> {
    vec![BackendKind::Cpu]
}

/// Build one suggestion. Does not write any store.
pub fn suggest(cap: Capability, obs: &Observation, opts: &AnalyzeOptions, suggestion_id: &str) -> Result<Suggestion, CameraAiError> {
    obs.validate()?;
    let language = language::resolve(opts.language.as_deref().or(obs.language.as_deref()))?.to_owned();
    if suggestion_id.is_empty() || suggestion_id.len() > 64 {
        return Err(CameraAiError::Field("suggestionId"));
    }
    let mut preview = cpu_preview(cap, obs)?;
    let mut warnings = Vec::new();
    let path = if !opts.ai_enabled {
        AnalysisPath::Cpu
    } else if opts.model_ready {
        if let Some(model) = &opts.model_output {
            preview = json!({ "cpu": preview, "model": model });
            AnalysisPath::Model
        } else {
            warnings.push("model ready but no output supplied; CPU preview kept".into());
            AnalysisPath::CpuFallback
        }
    } else {
        warnings.push("AI enabled but no ready local model; CPU fallback, no download".into());
        AnalysisPath::CpuFallback
    };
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

    #[test]
    fn every_capability_emits_preview_rationale_and_pending_review() {
        let obs = Observation::parse_json(
            r#"{"cameraId":"cam-a","lens":{"focalMm":35,"sensorWidthMm":36},"samples":[{"tick":0,"yawDeg":0},{"tick":10,"yawDeg":8}]}"#,
        )
        .unwrap();
        for cap in Capability::all() {
            let s = suggest(cap, &obs, &AnalyzeOptions::default(), "s1").unwrap();
            assert!(!s.preview.is_null());
            assert!(!s.rationale.is_empty());
            assert_eq!(s.status, ApprovalStatus::PendingReview);
            assert_eq!(s.path, AnalysisPath::Cpu);
        }
    }

    #[test]
    fn ai_disabled_and_missing_model_use_cpu() {
        let obs = Observation::parse_json(r#"{"cameraId":"cam-a","samples":[{"tick":0},{"tick":1}]}"#).unwrap();
        let off = suggest(Capability::Motion, &obs, &AnalyzeOptions::default(), "s1").unwrap();
        assert_eq!(off.path, AnalysisPath::Cpu);
        let fallback = AnalyzeOptions { ai_enabled: true, model_ready: false, model_output: None, language: None };
        let s = suggest(Capability::Motion, &obs, &fallback, "s2").unwrap();
        assert_eq!(s.path, AnalysisPath::CpuFallback);
        assert!(s.warnings.iter().any(|w| w.contains("no download")));
        assert_eq!(device_preference(&fallback), DevicePreference::CpuOnly);
        assert_eq!(allowed_backends(), vec![BackendKind::Cpu]);
    }
}

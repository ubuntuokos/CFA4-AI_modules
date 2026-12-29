//! Engine-agnostic data types (plan §4.1–§4.4). No upstream engine type appears here.

use std::{path::PathBuf, time::Duration};

use serde::{Deserialize, Serialize};

pub type RuntimeId = String;
pub type ModelId = String;
pub type JobId = String;
pub type DeviceId = String;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeVersion {
    pub cfa4_adapter_version: String,
    pub upstream_magnitude_revision: String,
    pub engine_abi: Option<String>,
    pub build_profile: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeState {
    NotInstalled,
    Disabled,
    Starting,
    Ready,
    Degraded { reason: String },
    Stopping,
    Stopped,
    Failed { code: String, message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackendKind {
    Cpu,
    Cuda,
    Vulkan,
    /// AMD HIP/ROCm. Distinct from [`BackendKind::Other`] so a ROCm device is never silent.
    Rocm,
    /// Recognisable in upstream metadata only; never enabled in the Linux build.
    Metal,
    Other {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceDescriptor {
    pub id: DeviceId,
    pub backend: BackendKind,
    pub name: String,
    pub vendor: Option<String>,
    pub total_memory_bytes: Option<u64>,
    pub available_memory_bytes: Option<u64>,
    pub is_available: bool,
    pub capability_tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceEstimate {
    pub model_bytes: u64,
    pub estimated_ram_bytes: Option<u64>,
    pub estimated_vram_bytes: Option<u64>,
    pub required_disk_bytes: u64,
    pub confidence: EstimateConfidence,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EstimateConfidence {
    ExactMetadata,
    RuntimeAssessment,
    Heuristic,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelManifest {
    pub id: ModelId,
    pub display_name: String,
    pub local_path: PathBuf,
    pub format: String,
    pub file_size_bytes: u64,
    pub sha256: Option<String>,
    /// Informational only. The API never downloads from it.
    pub source_uri: Option<String>,
    pub model_license: Option<String>,
    pub accepted_license: bool,
    pub user_installed: bool,
    pub runtime_compatibility: Vec<String>,
    pub task_capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelState {
    Unknown,
    Registered,
    MissingFiles,
    HashMismatch,
    LicensePending,
    Assessing,
    Incompatible { reason: String },
    ResourceInsufficient { reason: String },
    Ready,
    Loading,
    Resident,
    Evicting,
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelStatus {
    pub manifest: ModelManifest,
    pub state: ModelState,
    pub estimate: Option<ResourceEstimate>,
    pub resident_devices: Vec<DeviceId>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeConfig {
    pub enabled: bool,
    pub allowed_backends: Vec<BackendKind>,
    pub default_device: Option<DeviceId>,
    pub max_parallel_jobs: usize,
    pub max_resident_models: usize,
    pub memory_reserve_percent: u8,
    pub allow_cpu_fallback: bool,
    /// Must be true: remote inference needs separate consent and provider policy (S3).
    pub local_only: bool,
    pub startup_timeout: Duration,
    pub shutdown_timeout: Duration,
}

impl RuntimeConfig {
    /// Checks the invariants every runtime start relies on.
    pub fn validate(&self) -> Result<(), crate::RuntimeError> {
        use crate::RuntimeError::InvalidRequest;
        if !self.local_only {
            return Err(crate::RuntimeError::SecurityRejected("local_only must be true".into()));
        }
        if self.max_parallel_jobs == 0 {
            return Err(InvalidRequest("max_parallel_jobs must be at least 1".into()));
        }
        if self.max_resident_models == 0 {
            return Err(InvalidRequest("max_resident_models must be at least 1".into()));
        }
        if self.memory_reserve_percent >= 100 {
            return Err(InvalidRequest("memory_reserve_percent must be below 100".into()));
        }
        if self.startup_timeout.is_zero() || self.shutdown_timeout.is_zero() {
            return Err(InvalidRequest("timeouts must be non-zero".into()));
        }
        if self.allowed_backends.contains(&BackendKind::Metal) {
            return Err(InvalidRequest("the Metal backend is not allowed on Linux".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeHealth {
    pub state: RuntimeState,
    pub version: RuntimeVersion,
    pub active_jobs: usize,
    pub resident_models: usize,
    pub available_devices: Vec<DeviceDescriptor>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderProbe {
    pub available: bool,
    pub version: Option<RuntimeVersion>,
    pub backends: Vec<BackendKind>,
    pub devices: Vec<DeviceDescriptor>,
    pub incompatibilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InferenceTask {
    TextGeneration,
    ChatCompletion,
    Embedding,
    ImageUnderstanding,
    AudioTranscription,
    AudioGeneration,
    VideoUnderstanding,
    StructuredExtraction,
    /// Speech synthesis. Added for CFA4-AUDIO-LAYER-MASTER-PLAN-001 F1; older JSON stays valid.
    AudioTts,
    AudioVad,
    AudioAlign,
    VoiceDesign,
    AudioSfxGen,
    Custom {
        capability: String,
    },
}

impl InferenceTask {
    /// Stable capability token used by [`CapabilityDescriptor`] and the audio worker.
    pub fn capability_id(&self) -> &str {
        match self {
            Self::TextGeneration => "text_generation",
            Self::ChatCompletion => "chat_completion",
            Self::Embedding => "embedding",
            Self::ImageUnderstanding => "image_understanding",
            Self::AudioTranscription => "asr",
            Self::AudioGeneration => "audio_generation",
            Self::VideoUnderstanding => "video_understanding",
            Self::StructuredExtraction => "structured_extraction",
            Self::AudioTts => "tts",
            Self::AudioVad => "vad",
            Self::AudioAlign => "align",
            Self::VoiceDesign => "voice_design",
            Self::AudioSfxGen => "sfx_gen",
            Self::Custom { capability } => capability.as_str(),
        }
    }

    /// True for the audio tasks added by the audio-layer plan, plus the two original audio tasks.
    pub fn is_audio(&self) -> bool {
        matches!(
            self,
            Self::AudioTranscription | Self::AudioGeneration | Self::AudioTts | Self::AudioVad | Self::AudioAlign | Self::VoiceDesign | Self::AudioSfxGen
        )
    }
}

/// Engine-agnostic capability row (audio-layer plan §6.1). Optional on older adapters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityDescriptor {
    pub task: InferenceTask,
    pub languages: Vec<String>,
    pub backends: Vec<BackendKind>,
    pub estimated_vram_bytes: Option<u64>,
    pub estimated_ram_bytes: Option<u64>,
    pub streaming: bool,
    pub license_class: String,
}

/// Counters and gauges of a running inference runtime (CFA4-MODEL-RUNTIME-MANAGER-001 MR-03).
///
/// `None` is unknown, never zero: an adapter that cannot measure a value returns nothing and does
/// not guess. `restarts` is a count, so `0` is a real value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RuntimeMetrics {
    /// Time to load the last model into memory.
    pub model_load_ms: Option<u64>,
    /// Time to compile the last model for its device.
    pub compile_ms: Option<u64>,
    /// Video memory in use by the runtime.
    pub vram_bytes: Option<u64>,
    /// System memory in use by the runtime.
    pub ram_bytes: Option<u64>,
    /// NPU memory in use by the runtime.
    pub npu_bytes: Option<u64>,
    /// CPU use of the runtime process, in percent.
    pub cpu_percent: Option<f32>,
    /// GPU use of the runtime process, in percent.
    pub gpu_percent: Option<f32>,
    /// Output speed of text generation, in tokens per second.
    pub tokens_per_s: Option<f64>,
    /// Output speed of image or video work, in frames per second.
    pub frames_per_s: Option<f64>,
    /// Time from the end of a speech request to its first output.
    pub audio_latency_ms: Option<u64>,
    /// Time a request waited in the runtime queue.
    pub queue_wait_ms: Option<u64>,
    /// Share of requests that ended in an error, 0.0 to 1.0.
    pub error_rate: Option<f32>,
    /// How many times the runtime process was started again.
    pub restarts: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InferenceInput {
    Text { prompt: String },
    Chat { messages: Vec<ChatMessage> },
    LocalFiles { paths: Vec<PathBuf>, instruction: String },
    Structured { payload: serde_json::Value },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InferenceOptions {
    pub max_output_tokens: Option<u32>,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub seed: Option<u64>,
    pub stop_sequences: Vec<String>,
    pub stream: bool,
    pub structured_output_schema: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DevicePreference {
    Auto,
    Specific(DeviceId),
    Backend(BackendKind),
    CpuOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourcePolicy {
    Interactive,
    Balanced,
    Background,
    Scheduled,
    Strict { max_ram_bytes: u64, max_vram_bytes: u64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InferenceRequest {
    pub job_id: JobId,
    pub model_id: ModelId,
    pub task: InferenceTask,
    pub input: InferenceInput,
    pub options: InferenceOptions,
    pub device_preference: DevicePreference,
    pub resource_policy: ResourcePolicy,
    pub deadline_ms: Option<u64>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FinishReason {
    Completed,
    Cancelled,
    LengthLimit,
    ToolOrWorkflowBoundary,
    RuntimeError,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InferenceUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub elapsed_ms: u64,
    pub peak_ram_bytes: Option<u64>,
    pub peak_vram_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InferenceOutput {
    Text { content: String },
    Json { value: serde_json::Value },
    Embeddings { vectors: Vec<Vec<f32>> },
    Files { paths: Vec<PathBuf>, metadata: serde_json::Value },
    Mixed { text: Option<String>, files: Vec<PathBuf>, metadata: serde_json::Value },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InferenceResponse {
    pub job_id: JobId,
    pub output: InferenceOutput,
    pub finish_reason: FinishReason,
    pub usage: Option<InferenceUsage>,
    pub device_used: Option<DeviceId>,
    /// The backend/device the caller asked for, kept next to `device_used` so a
    /// fallback is never silent (plan §10.2 rule 6).
    pub device_requested: Option<DevicePreference>,
    pub warnings: Vec<String>,
}

/// One event of a streamed inference. A stream is complete only if it ends with
/// exactly one `Final` event; anything else is a failure (plan §4.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InferenceChunk {
    Text { delta: String },
    Json { delta: serde_json::Value },
    Final { finish_reason: FinishReason, usage: Option<InferenceUsage>, device_used: Option<DeviceId>, warnings: Vec<String> },
}

/// The receiving end of a streamed inference.
pub type InferenceStream = tokio::sync::mpsc::Receiver<Result<InferenceChunk, crate::RuntimeError>>;

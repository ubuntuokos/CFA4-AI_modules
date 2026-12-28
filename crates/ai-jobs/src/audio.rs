//! Audio inference jobs (AUDIO-LAYER F3): canonical [`JobPhase`] transitions,
//! `human_only` licence/download gates, and [`AudioJobProvenance`] (AC-17).
//!
//! Persistence of provenance is a trait. The in-memory store is the F3
//! implementation; PostgreSQL `ai.audio_job_provenance` waits for #334 (ADR 0025).
//! No parallel phase enum: the plan wording `planning`/`finalizing` maps onto the
//! existing `running`/`finishing` phases of this crate.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use cfa4_ai_runtime_api::{
    BackendKind, DevicePreference, InferenceInput, InferenceOptions, InferenceRequest, InferenceRuntime, InferenceTask, ResourcePolicy, RuntimeConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::class::{JobClass, JobPhase, JobProfile, PhaseLog};
use crate::cpu_policy::{Admission, CpuDecision, TaskClassPolicy};
use crate::error::AiJobsError;

/// Who is asking. Licence acceptance and model download are `human_only`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// GUI user gesture.
    GuiGesture,
    Agent,
    Mcp,
    Cli,
    ControlChannel,
}

impl Caller {
    /// Whether this caller may run a `human_only` action.
    pub fn may_human_only(self) -> bool {
        matches!(self, Self::GuiGesture)
    }
}

/// Audio capabilities bound to the runtime API tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioCapability {
    AudioTts,
    AudioVad,
    AudioAlign,
    AudioAsr,
    VoiceDesign,
    AudioSfxGen,
}

impl AudioCapability {
    /// Runtime task for this capability.
    pub fn task(self) -> InferenceTask {
        match self {
            Self::AudioTts => InferenceTask::AudioTts,
            Self::AudioVad => InferenceTask::AudioVad,
            Self::AudioAlign => InferenceTask::AudioAlign,
            Self::AudioAsr => InferenceTask::AudioTranscription,
            Self::VoiceDesign => InferenceTask::VoiceDesign,
            Self::AudioSfxGen => InferenceTask::AudioSfxGen,
        }
    }

    /// Capability token stored on the job spec.
    pub fn token(self) -> &'static str {
        match self {
            Self::AudioTts => "tts",
            Self::AudioVad => "vad",
            Self::AudioAlign => "align",
            Self::AudioAsr => "asr",
            Self::VoiceDesign => "voice_design",
            Self::AudioSfxGen => "sfx_gen",
        }
    }
}

/// Provenance of one generated or processed audio job (AC-17, ADR 0025).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioJobProvenance {
    pub job_id: String,
    pub source_sha256: String,
    pub output_sha256: String,
    pub model_id: String,
    pub model_version: String,
    pub runtime_version: String,
    pub backend: String,
    pub params_json: Value,
    pub sample_rate: u32,
    pub channels: u16,
    pub created_at_unix: u64,
    /// Voice-clone / conversion consent id (M6). Absent on P0 TTS/ASR jobs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent_id: Option<String>,
    /// Audit-chain tip after the consent check (M6). Absent on P0 jobs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_hash: Option<String>,
}

impl AudioJobProvenance {
    /// Checks hashes and required text fields.
    pub fn validate(&self) -> Result<(), AiJobsError> {
        let sha = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if self.job_id.is_empty() || self.model_id.is_empty() || self.model_version.is_empty() || self.runtime_version.is_empty() || self.backend.is_empty() {
            return Err(AiJobsError::JobField("provenance"));
        }
        if !sha(&self.source_sha256) || !sha(&self.output_sha256) {
            return Err(AiJobsError::JobField("sha256"));
        }
        if self.sample_rate == 0 || self.channels == 0 {
            return Err(AiJobsError::JobField("audio format"));
        }
        if !self.params_json.is_object() {
            return Err(AiJobsError::JobField("params"));
        }
        if let Some(id) = &self.consent_id
            && id.is_empty()
        {
            return Err(AiJobsError::JobField("consent_id"));
        }
        if let Some(hash) = &self.audit_hash
            && !sha(hash)
        {
            return Err(AiJobsError::JobField("audit_hash"));
        }
        Ok(())
    }
}

/// Store port for provenance. PostgreSQL binds later; F3 ships memory.
pub trait ProvenanceStore: Send + Sync {
    fn put(&self, rec: AudioJobProvenance) -> Result<(), AiJobsError>;
    fn get(&self, job_id: &str) -> Result<Option<AudioJobProvenance>, AiJobsError>;
}

/// In-memory provenance table, keyed by job id.
#[derive(Debug, Default)]
pub struct InMemoryProvenanceStore {
    inner: Mutex<BTreeMap<String, AudioJobProvenance>>,
}

impl InMemoryProvenanceStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ProvenanceStore for InMemoryProvenanceStore {
    fn put(&self, rec: AudioJobProvenance) -> Result<(), AiJobsError> {
        rec.validate()?;
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        g.insert(rec.job_id.clone(), rec);
        Ok(())
    }

    fn get(&self, job_id: &str) -> Result<Option<AudioJobProvenance>, AiJobsError> {
        let g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(g.get(job_id).cloned())
    }
}

/// Refuses licence acceptance unless the caller is a GUI gesture (R5.12).
pub fn accept_license(caller: Caller) -> Result<(), AiJobsError> {
    if caller.may_human_only() { Ok(()) } else { Err(AiJobsError::HumanOnly("license_accepted")) }
}

/// Refuses starting a model download unless the caller is a GUI gesture (R5.12, R4.7).
pub fn start_model_download(caller: Caller) -> Result<(), AiJobsError> {
    if caller.may_human_only() { Ok(()) } else { Err(AiJobsError::HumanOnly("model_download")) }
}

fn profile(cap: AudioCapability, model_sha256: &str, input_sha256: &str, params: Value) -> JobProfile {
    JobProfile {
        capability: cap.token().into(),
        implementation: "audiocpp".into(),
        class: JobClass::Background,
        seed: 1,
        params,
        model_sha256: model_sha256.into(),
        input_sha256: input_sha256.into(),
        ram_bytes: 1 << 30,
        cpu_milli: 1000,
        vram_bytes: Some(1 << 30),
        vendor: None,
    }
}

/// Inputs of one audio job run.
pub struct AudioJobRun<'a> {
    pub cap: AudioCapability,
    pub job_id: &'a str,
    pub model_id: &'a str,
    pub model_version: &'a str,
    pub model_sha256: &'a str,
    pub source_sha256: &'a str,
    pub output_sha256: &'a str,
    pub prompt: &'a str,
    pub runtime_version: &'a str,
    pub backend: &'a str,
    pub created_at_unix: u64,
}

/// The runtime configuration of the audio path (CFA4-MODEL-RUNTIME-MANAGER-001 MR-04, AC-08; D4).
///
/// The audio class keeps the documented CPU exception: the audio worker has a supported CPU path,
/// so `allow_cpu_fallback: true` stays (the class flag is `allowed` in [`crate::TaskClassPolicy`]).
/// GPU-bound classes do not use this configuration.
#[must_use]
pub fn audio_runtime_config() -> RuntimeConfig {
    RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cpu, BackendKind::Cuda],
        default_device: None,
        max_parallel_jobs: 1,
        max_resident_models: 1,
        memory_reserve_percent: 10,
        allow_cpu_fallback: true,
        local_only: true,
        startup_timeout: std::time::Duration::from_secs(30),
        shutdown_timeout: std::time::Duration::from_secs(5),
    }
}

/// Runs one audio job through `preparing_model → loading → running → finishing` with the default
/// class policy (the audio class is allowed on the CPU: the D4 exception; a background job waits).
pub async fn run_audio_job(
    runtime: &dyn InferenceRuntime,
    store: &dyn ProvenanceStore,
    job: AudioJobRun<'_>,
    cancel: CancellationToken,
) -> Result<PhaseLog, AiJobsError> {
    run_audio_job_with_policy(runtime, &TaskClassPolicy::default_policy(), store, job, true, cancel).await
}

/// Runs one audio job under `policy` (AC-08). The CPU-policy gate runs first:
/// - [`crate::Admission::Queued`]: the job stays in `pending` in the queue and nothing is
///   submitted to the runtime,
/// - refusal: [`AiJobsError::CpuProhibited`] (`AIJOB_CPU_PROHIBITED`), nothing is submitted,
/// - CPU decision: the request goes with `DevicePreference::CpuOnly`; accelerator: as given.
pub async fn run_audio_job_with_policy(
    runtime: &dyn InferenceRuntime,
    policy: &TaskClassPolicy,
    store: &dyn ProvenanceStore,
    job: AudioJobRun<'_>,
    queue_allowed: bool,
    cancel: CancellationToken,
) -> Result<PhaseLog, AiJobsError> {
    let params = json!({"capability": job.cap.token()});
    let spec = profile(job.cap, job.model_sha256, job.source_sha256, params.clone());
    let mut log = PhaseLog::new(job.job_id, spec).map_err(|e| AiJobsError::Runtime(e.to_string()))?;
    let at = job.created_at_unix.saturating_mul(1000);
    let decision = match policy.admit(runtime, &job.cap.task(), queue_allowed).await? {
        Admission::Run { decision } => decision,
        Admission::Queued { .. } => return Ok(log),
    };
    let device_preference = match decision {
        CpuDecision::Cpu { .. } => DevicePreference::CpuOnly,
        _ => DevicePreference::Auto,
    };
    log.advance(JobPhase::PreparingModel, at, None).map_err(|e| AiJobsError::Runtime(e.to_string()))?;
    log.advance(JobPhase::Loading, at, None).map_err(|e| AiJobsError::Runtime(e.to_string()))?;
    log.advance(JobPhase::Running, at, None).map_err(|e| AiJobsError::Runtime(e.to_string()))?;
    let request = InferenceRequest {
        job_id: job.job_id.into(),
        model_id: job.model_id.into(),
        task: job.cap.task(),
        input: InferenceInput::Text { prompt: job.prompt.into() },
        options: InferenceOptions {
            max_output_tokens: None,
            temperature: None,
            top_p: None,
            seed: Some(1),
            stop_sequences: Vec::new(),
            stream: false,
            structured_output_schema: None,
        },
        device_preference,
        resource_policy: ResourcePolicy::Balanced,
        deadline_ms: None,
        trace_id: job.job_id.into(),
    };
    match runtime.submit(request, cancel).await {
        Ok(_) => {
            log.advance(JobPhase::Finishing, at, None).map_err(|e| AiJobsError::Runtime(e.to_string()))?;
            let rec = AudioJobProvenance {
                job_id: job.job_id.into(),
                source_sha256: job.source_sha256.into(),
                output_sha256: job.output_sha256.into(),
                model_id: job.model_id.into(),
                model_version: job.model_version.into(),
                runtime_version: job.runtime_version.into(),
                backend: job.backend.into(),
                params_json: params,
                sample_rate: 48_000,
                channels: 1,
                created_at_unix: job.created_at_unix,
                consent_id: None,
                audit_hash: None,
            };
            store.put(rec)?;
            log.advance(JobPhase::Succeeded, at, None).map_err(|e| AiJobsError::Runtime(e.to_string()))?;
            Ok(log)
        }
        Err(cfa4_ai_runtime_api::RuntimeError::Cancelled) => {
            log.advance(JobPhase::Cancelled, at, None).map_err(|e| AiJobsError::Runtime(e.to_string()))?;
            Ok(log)
        }
        Err(e) => {
            log.advance(JobPhase::Failed, at, Some(crate::class::FailureKind::WorkerCrash)).map_err(|err| AiJobsError::Runtime(err.to_string()))?;
            Err(AiJobsError::Runtime(e.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cfa4_ai_runtime_api::mock::{MockRuntime, StreamScript};

    const H1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const H2: &str = "2222222222222222222222222222222222222222222222222222222222222222";
    const H3: &str = "3333333333333333333333333333333333333333333333333333333333333333";

    #[test]
    fn human_only_gates_refuse_agents() {
        assert!(accept_license(Caller::GuiGesture).is_ok());
        assert!(start_model_download(Caller::GuiGesture).is_ok());
        for c in [Caller::Agent, Caller::Mcp, Caller::Cli, Caller::ControlChannel] {
            assert!(matches!(accept_license(c), Err(AiJobsError::HumanOnly(_))));
            assert!(matches!(start_model_download(c), Err(AiJobsError::HumanOnly(_))));
        }
    }

    #[test]
    fn provenance_round_trip_and_rejects_bad_hash() {
        let store = InMemoryProvenanceStore::new();
        let rec = AudioJobProvenance {
            job_id: "job-1".into(),
            source_sha256: H1.into(),
            output_sha256: H2.into(),
            model_id: "piper/hu_hu-imre-medium".into(),
            model_version: "a60bfb1".into(),
            runtime_version: "0.10.0".into(),
            backend: "mock".into(),
            params_json: json!({"capability":"tts"}),
            sample_rate: 48_000,
            channels: 1,
            created_at_unix: 1,
            consent_id: None,
            audit_hash: None,
        };
        store.put(rec.clone()).unwrap();
        assert_eq!(store.get("job-1").unwrap().unwrap(), rec);
        let mut bad = rec;
        bad.output_sha256 = "nope".into();
        assert!(store.put(bad).is_err());
    }

    #[tokio::test]
    async fn audio_job_walks_canonical_phases_and_writes_provenance() {
        let rt = MockRuntime::new(StreamScript::Complete);
        // Production path: the audio runtime configuration keeps allow_cpu_fallback: true (D4 exception).
        let config = audio_runtime_config();
        assert!(config.allow_cpu_fallback);
        config.validate().unwrap();
        rt.start(config).await.unwrap();
        // The audio class is allowed on the CPU: with only a CPU device the job still runs.
        let policy = crate::TaskClassPolicy::default_policy();
        assert_eq!(
            policy.decide(&AudioCapability::AudioTts.task(), &rt.enumerate_devices().await.unwrap(), false),
            crate::CpuDecision::Cpu { exception: true }
        );
        let store = InMemoryProvenanceStore::new();
        let log = run_audio_job(
            &rt,
            &store,
            AudioJobRun {
                cap: AudioCapability::AudioTts,
                job_id: "ai-job-0190a000-0000-7000-8000-000000000001-1",
                model_id: "piper/hu_hu-imre-medium",
                model_version: "v1",
                model_sha256: H1,
                source_sha256: H2,
                output_sha256: H3,
                prompt: "szia",
                runtime_version: "audio-worker",
                backend: "mock",
                created_at_unix: 10,
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(log.phase, JobPhase::Succeeded);
        let phases: Vec<_> = log.history.iter().map(|c| c.to).collect();
        assert_eq!(phases, vec![JobPhase::PreparingModel, JobPhase::Loading, JobPhase::Running, JobPhase::Finishing, JobPhase::Succeeded]);
        let prov = store.get("ai-job-0190a000-0000-7000-8000-000000000001-1").unwrap().unwrap();
        assert_eq!(prov.model_id, "piper/hu_hu-imre-medium");
        assert_eq!(prov.source_sha256, H2);
        assert_eq!(prov.output_sha256, H3);
    }

    /// AC-08 on the real execution path: a class prohibited from CPU use, with a CPU-only runtime,
    /// is queued (background) or refused, and the runtime never receives the request.
    #[tokio::test]
    async fn a_prohibited_class_is_queued_or_refused_without_submitting() {
        let rt = MockRuntime::new(StreamScript::Complete);
        rt.start(audio_runtime_config()).await.unwrap();
        // The same gate the default policy uses, with the audio class set to prohibited.
        let mut policy = TaskClassPolicy::default_policy();
        policy.set(crate::OperationClass::Audio, crate::CpuInference::Prohibited);
        let job = |id: &'static str| AudioJobRun {
            cap: AudioCapability::AudioTts,
            job_id: id,
            model_id: "piper/hu_hu-imre-medium",
            model_version: "v1",
            model_sha256: H1,
            source_sha256: H2,
            output_sha256: H3,
            prompt: "szia",
            runtime_version: "audio-worker",
            backend: "mock",
            created_at_unix: 10,
        };
        // Background job: it waits in the queue (phase stays pending, no phase change).
        let store = InMemoryProvenanceStore::new();
        let queued = run_audio_job_with_policy(&rt, &policy, &store, job("ai-job-0190a000-0000-7000-8000-000000000002-1"), true, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(queued.phase, JobPhase::Pending);
        assert!(queued.history.is_empty(), "nothing ran");
        assert!(store.get("ai-job-0190a000-0000-7000-8000-000000000002-1").unwrap().is_none());
        // Not allowed to wait: refused with the stable code.
        let err = run_audio_job_with_policy(&rt, &policy, &store, job("ai-job-0190a000-0000-7000-8000-000000000003-1"), false, CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(err.code(), "AIJOB_CPU_PROHIBITED", "{err}");
        assert!(err.to_string().contains("audio"), "{err}");
        assert!(store.get("ai-job-0190a000-0000-7000-8000-000000000003-1").unwrap().is_none());
        // With the default policy the audio class still runs on the CPU-only runtime (D4 exception).
        let ran = run_audio_job(&rt, &store, job("ai-job-0190a000-0000-7000-8000-000000000004-1"), CancellationToken::new()).await.unwrap();
        assert_eq!(ran.phase, JobPhase::Succeeded);
    }
}

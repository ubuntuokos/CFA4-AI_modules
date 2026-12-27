//! P0 ASR / VAD / TTS / align orchestration over [`InferenceRuntime`].

use std::path::{Path, PathBuf};

use cfa4_ai_jobs::prepare::RoutePort;
use cfa4_ai_jobs::{AudioCapability, AudioJobProvenance, ProvenanceStore};
use cfa4_ai_models::{P0_KOKORO_ID, P0_PIPER_HU_ID, P0_SILERO_ID, P0_WHISPER_ID, refuse_auto_download};
use cfa4_ai_runtime_api::{
    DevicePreference, InferenceInput, InferenceOptions, InferenceOutput, InferenceRequest, InferenceRuntime, InferenceTask, ResourcePolicy,
};
use cfa4_audiocpp_adapter::{HardwareSnapshot, admit_ai, write_pcm};
use cfa4_mi::Provenance;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::align::{align_ctc, segments_from_proposal, segments_from_worker_words};
use crate::error::{PipelineError, Result};
use crate::export::{to_mi_json, to_srt, to_webvtt};
use crate::hash::{sha256_hex, sha256_pcm};
use crate::lang::NY4_ASR_HOST;
use crate::piper::PiperSynth;
use crate::route::{self, CAP_ASR, CAP_VAD};
use crate::segment::{MiPayload, SegmentKind, SpeechSegment, pcm_duration_ticks, samples_to_tick};
use crate::tts::{prepare_hungarian, refuse_kokoro_hungarian, select_engine};
use crate::vad::SileroVadEngine;

/// Shared run context. The runtime is already started; this crate never downloads.
pub struct PipelineCtx<'a> {
    pub runtime: &'a dyn InferenceRuntime,
    pub store: &'a dyn ProvenanceStore,
    pub hardware: HardwareSnapshot,
    pub shm_dir: &'a Path,
    pub runtime_version: &'a str,
    pub backend: &'a str,
    /// Model choice (`ai.route.explain` / `ai.route.prefer`). No separate audio selector.
    pub route: &'a dyn RoutePort,
    /// Existing ort Piper worker (K3). Hungarian TTS does not use `runtime`.
    pub piper: &'a dyn PiperSynth,
    /// Existing tract Silero path (K3). VAD does not use `runtime`.
    pub silero: &'a dyn SileroVadEngine,
}

/// User-installed local model. The path must already exist (R4.7).
#[derive(Debug, Clone)]
pub struct ModelRef {
    pub model_id: String,
    pub model_version: String,
    pub path: PathBuf,
}

/// Result of one pipeline job: segments, exports, provenance.
#[derive(Debug, Clone)]
pub struct PipelineOutput {
    pub segments: Vec<SpeechSegment>,
    pub language: String,
    pub language_forced: bool,
    pub provenance: AudioJobProvenance,
    pub mi: MiPayload,
    pub srt: Vec<u8>,
    pub webvtt: Vec<u8>,
    pub mi_json: Value,
    /// Set for Hungarian ASR: quality is owned by NY-4, not measured here.
    pub asr_quality_host: Option<&'static str>,
}

fn require_model(model: &ModelRef) -> Result<()> {
    if model.path.as_os_str().is_empty() || !model.path.is_file() {
        return Err(PipelineError::ModelMissing(model.path.display().to_string()));
    }
    Ok(())
}

fn admit(ctx: &PipelineCtx<'_>) -> Result<()> {
    admit_ai(ctx.hardware).map_err(|e| PipelineError::HardwareFloor(e.to_string()))
}

fn now_unix() -> u64 {
    let ts = chrono::Utc::now().timestamp();
    u64::try_from(ts.max(0)).unwrap_or(0)
}

fn options() -> InferenceOptions {
    InferenceOptions {
        max_output_tokens: None,
        temperature: None,
        top_p: None,
        seed: Some(1),
        stop_sequences: Vec::new(),
        stream: false,
        structured_output_schema: None,
    }
}

fn mixed(output: &InferenceOutput) -> (Option<String>, Value) {
    match output {
        InferenceOutput::Mixed { text, metadata, .. } => (text.clone(), metadata.clone()),
        InferenceOutput::Text { content } => (Some(content.clone()), Value::Null),
        InferenceOutput::Json { value } => (None, value.clone()),
        _ => (None, Value::Null),
    }
}

fn result_json(meta: &Value) -> &Value {
    meta.get("result").unwrap_or(meta)
}

fn write_provenance(
    ctx: &PipelineCtx<'_>,
    job_id: &str,
    cap: AudioCapability,
    model: &ModelRef,
    source_sha256: &str,
    output_sha256: &str,
    sample_rate: u32,
    channels: u16,
    language: &str,
) -> Result<AudioJobProvenance> {
    let rec = AudioJobProvenance {
        job_id: job_id.to_owned(),
        source_sha256: source_sha256.to_owned(),
        output_sha256: output_sha256.to_owned(),
        model_id: model.model_id.clone(),
        model_version: model.model_version.clone(),
        runtime_version: ctx.runtime_version.to_owned(),
        backend: ctx.backend.to_owned(),
        params_json: json!({"capability": cap.token(), "language": language}),
        sample_rate,
        channels,
        created_at_unix: now_unix(),
        consent_id: None,
        audit_hash: None,
    };
    rec.validate().map_err(|e| PipelineError::Provenance(e.to_string()))?;
    ctx.store.put(rec.clone()).map_err(|e| PipelineError::Provenance(e.to_string()))?;
    Ok(rec)
}

fn finish(
    segments: Vec<SpeechSegment>,
    language: String,
    language_forced: bool,
    provenance: AudioJobProvenance,
    provenance_kind: Provenance,
    asr_quality_host: Option<&'static str>,
) -> Result<PipelineOutput> {
    let mi = MiPayload::new(provenance.source_sha256.clone(), provenance.job_id.clone(), language.clone(), provenance_kind, segments.clone());
    let srt = to_srt(&segments);
    let webvtt = to_webvtt(&segments);
    let mi_json = to_mi_json(&mi)?;
    Ok(PipelineOutput { segments, language, language_forced, provenance, mi, srt, webvtt, mi_json, asr_quality_host })
}

fn shm_name(job_id: &str, suffix: &str) -> String {
    let clean: String = job_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(40).collect();
    format!("cfa4-ai-{suffix}-{clean}")
}

/// Always refuses: CFA4 never fetches a model or runtime (R4.7).
pub fn refuse_download() -> Result<()> {
    refuse_auto_download().map_err(|_| PipelineError::AutoDownloadRefused)
}

/// Whisper ASR through the audio worker. `language = None` asks the worker to detect.
pub async fn transcribe(
    ctx: &PipelineCtx<'_>,
    job_id: &str,
    model: &ModelRef,
    pcm: &[f32],
    sample_rate: u32,
    channels: u16,
    language: Option<&str>,
    cancel: CancellationToken,
) -> Result<PipelineOutput> {
    admit(ctx)?;
    require_model(model)?;
    if model.model_id != P0_WHISPER_ID && !model.model_id.starts_with("whisper/") {
        return Err(PipelineError::Invalid("ASR model is not a Whisper P0 id"));
    }
    route::require_model(ctx.route, CAP_ASR, &model.model_id).await?;
    if pcm.is_empty() {
        return Err(PipelineError::Invalid("asr pcm is empty"));
    }
    let source = sha256_pcm(pcm);
    let shm = shm_name(job_id, "asr");
    write_pcm(ctx.shm_dir, &shm, pcm, sample_rate, channels).map_err(|e| PipelineError::Runtime(e.to_string()))?;
    let mut payload = json!({"shm": shm, "text": ""});
    if let Some(lang) = language.filter(|s| !s.is_empty()) {
        payload["language"] = json!(lang);
    }
    let request = InferenceRequest {
        job_id: job_id.to_owned(),
        model_id: model.model_id.clone(),
        task: InferenceTask::AudioTranscription,
        input: InferenceInput::Structured { payload },
        options: options(),
        device_preference: DevicePreference::Auto,
        resource_policy: ResourcePolicy::Balanced,
        deadline_ms: None,
        trace_id: job_id.to_owned(),
    };
    let response = ctx.runtime.submit(request, cancel).await.map_err(|e| PipelineError::Runtime(e.to_string()))?;
    let (text, meta) = mixed(&response.output);
    let result = result_json(&meta);
    let detected = result.get("language").and_then(|v| v.as_str()).or(language).unwrap_or("und").to_string();
    let forced = language.filter(|s| !s.is_empty()).is_some();
    let duration = pcm_duration_ticks(pcm.len(), channels, sample_rate)?;
    let mut segments = Vec::new();
    if let Some(arr) = result.get("segments").and_then(|v| v.as_array()) {
        for (i, seg) in arr.iter().enumerate() {
            let start = seg.get("start_sample").and_then(|v| v.as_i64()).unwrap_or(0);
            let end = seg.get("end_sample").and_then(|v| v.as_i64()).unwrap_or(0);
            if end <= start {
                continue;
            }
            let piece = seg.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string();
            segments.push(SpeechSegment {
                id: format!("asr-{i}"),
                kind: SegmentKind::Asr,
                start_tick: samples_to_tick(start, sample_rate)?.0,
                end_tick: samples_to_tick(end, sample_rate)?.0,
                language: detected.clone(),
                text: piece,
                source_sha256: source.clone(),
                provenance_id: job_id.to_owned(),
            });
        }
    }
    if segments.is_empty() {
        let transcript = text.unwrap_or_default();
        if duration.0 > 0 {
            segments.push(SpeechSegment {
                id: "asr-0".into(),
                kind: SegmentKind::Asr,
                start_tick: 0,
                end_tick: duration.0,
                language: detected.clone(),
                text: transcript,
                source_sha256: source.clone(),
                provenance_id: job_id.to_owned(),
            });
        }
    }
    let output_sha = sha256_hex(segments.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join("\n").as_bytes());
    let provenance = write_provenance(ctx, job_id, AudioCapability::AudioAsr, model, &source, &output_sha, sample_rate, channels, &detected)?;
    let host = if detected == "hu" || language == Some("hu") { Some(NY4_ASR_HOST) } else { None };
    finish(segments, detected, forced, provenance, Provenance::AiTransformed, host)
}

/// Silero VAD. Speech intervals are `Tick`. The weight file must already be on disk.
pub async fn detect_voice(
    ctx: &PipelineCtx<'_>,
    job_id: &str,
    model: &ModelRef,
    pcm: &[f32],
    sample_rate: u32,
    channels: u16,
    cancel: CancellationToken,
) -> Result<PipelineOutput> {
    admit(ctx)?;
    require_model(model)?;
    if pcm.is_empty() {
        return Err(PipelineError::Invalid("vad pcm is empty"));
    }
    if cancel.is_cancelled() {
        return Err(PipelineError::Runtime("vad cancelled".into()));
    }
    route::require_model(ctx.route, CAP_VAD, &model.model_id).await?;
    if !route::is_silero(&model.model_id) {
        return Err(PipelineError::Invalid("VAD model is not Silero"));
    }
    let source = sha256_pcm(pcm);
    let spans = ctx.silero.detect(&model.path, pcm, sample_rate, channels).await?;
    let mut segments = Vec::new();
    for (i, span) in spans.iter().enumerate() {
        if span.end_sample <= span.start_sample {
            continue;
        }
        segments.push(SpeechSegment {
            id: format!("vad-{i}"),
            kind: SegmentKind::Vad,
            start_tick: samples_to_tick(span.start_sample, sample_rate)?.0,
            end_tick: samples_to_tick(span.end_sample, sample_rate)?.0,
            language: String::new(),
            text: String::new(),
            source_sha256: source.clone(),
            provenance_id: job_id.to_owned(),
        });
    }
    let output_sha = sha256_hex(format!("vad:{}", segments.len()).as_bytes());
    let provenance = write_provenance(ctx, job_id, AudioCapability::AudioVad, model, &source, &output_sha, sample_rate, channels, "")?;
    finish(segments, String::new(), false, provenance, Provenance::MachineExtracted, None)
}

/// P0 TTS. Hungarian uses Piper and the Hungarian normaliser. Kokoro-82M refuses `hu`.
pub async fn synthesize(
    ctx: &PipelineCtx<'_>,
    job_id: &str,
    language: &str,
    text: &str,
    model: &ModelRef,
    cancel: CancellationToken,
) -> Result<PipelineOutput> {
    admit(ctx)?;
    require_model(model)?;
    refuse_kokoro_hungarian(&model.model_id, language)?;
    let choice = select_engine(ctx.route, language).await?;
    if model.model_id != choice.model_id && !route::family_match_tts(&model.model_id, choice.model_id) {
        return Err(PipelineError::Invalid("tts model does not match the language engine"));
    }
    let spoken = if choice.language == "hu" { prepare_hungarian(text)? } else { text.trim().to_string() };
    if spoken.is_empty() {
        return Err(PipelineError::Invalid("tts text is empty"));
    }
    let source = sha256_hex(text.as_bytes());
    let (sample_rate, channels, frames_i, output_sha) = if route::is_piper(&model.model_id) || choice.language == "hu" {
        let audio = ctx.piper.speak(job_id, model, &spoken, cancel).await?;
        let frames_i = i64::try_from(audio.pcm.len()).unwrap_or(0);
        (audio.sample_rate, 1u16, frames_i, sha256_pcm(&audio.pcm))
    } else {
        let request = InferenceRequest {
            job_id: job_id.to_owned(),
            model_id: model.model_id.clone(),
            task: InferenceTask::AudioTts,
            input: InferenceInput::Structured { payload: json!({"text": spoken, "language": choice.language}) },
            options: options(),
            device_preference: DevicePreference::Auto,
            resource_policy: ResourcePolicy::Balanced,
            deadline_ms: None,
            trace_id: job_id.to_owned(),
        };
        let response = ctx.runtime.submit(request, cancel).await.map_err(|e| PipelineError::Runtime(e.to_string()))?;
        let (_out_text, meta) = mixed(&response.output);
        let sample_rate = meta.get("sample_rate").and_then(|v| v.as_u64()).and_then(|n| u32::try_from(n).ok()).unwrap_or(48_000);
        let channels = meta.get("channels").and_then(|v| v.as_u64()).and_then(|n| u16::try_from(n).ok()).unwrap_or(1);
        let frames = meta.get("frames").and_then(|v| v.as_u64()).unwrap_or(0);
        let frames_i = i64::try_from(frames).unwrap_or(0);
        let output_sha = if let Some(name) = meta.get("shm").and_then(|v| v.as_str()) {
            match cfa4_audiocpp_adapter::read_pcm(ctx.shm_dir, name) {
                Ok((pcm, _)) => sha256_pcm(&pcm),
                Err(_) => sha256_hex(spoken.as_bytes()),
            }
        } else {
            sha256_hex(spoken.as_bytes())
        };
        (sample_rate, channels, frames_i, output_sha)
    };
    let end = if frames_i > 0 { samples_to_tick(frames_i, sample_rate)? } else { samples_to_tick(1, sample_rate)? };
    let provenance = write_provenance(ctx, job_id, AudioCapability::AudioTts, model, &source, &output_sha, sample_rate, channels.max(1), choice.language)?;
    let segments = vec![SpeechSegment {
        id: "tts-0".into(),
        kind: SegmentKind::Tts,
        start_tick: 0,
        end_tick: end.0.max(1),
        language: choice.language.to_owned(),
        text: spoken,
        source_sha256: source,
        provenance_id: job_id.to_owned(),
    }];
    finish(segments, choice.language.to_owned(), true, provenance, Provenance::AiGenerated, None)
}

/// Forced alignment of `text` onto `pcm`. CTC emissions win when present; otherwise worker words.
pub async fn align(
    ctx: &PipelineCtx<'_>,
    job_id: &str,
    model: &ModelRef,
    pcm: &[f32],
    sample_rate: u32,
    channels: u16,
    text: &str,
    language: &str,
    emission: Option<&[f32]>,
    cancel: CancellationToken,
) -> Result<PipelineOutput> {
    admit(ctx)?;
    require_model(model)?;
    if text.trim().is_empty() {
        return Err(PipelineError::Invalid("align text is empty"));
    }
    let source = sha256_pcm(pcm);
    let segments = if let Some(em) = emission {
        let proposal = align_ctc(text, em, cfa4_time::Tick::ZERO)?;
        segments_from_proposal(&proposal, language, &source, job_id)
    } else {
        if pcm.is_empty() {
            return Err(PipelineError::Invalid("align pcm is empty"));
        }
        let shm = shm_name(job_id, "align");
        write_pcm(ctx.shm_dir, &shm, pcm, sample_rate, channels).map_err(|e| PipelineError::Runtime(e.to_string()))?;
        let request = InferenceRequest {
            job_id: job_id.to_owned(),
            model_id: model.model_id.clone(),
            task: InferenceTask::AudioAlign,
            input: InferenceInput::Structured { payload: json!({"shm": shm, "text": text, "language": language}) },
            options: options(),
            device_preference: DevicePreference::Auto,
            resource_policy: ResourcePolicy::Balanced,
            deadline_ms: None,
            trace_id: job_id.to_owned(),
        };
        let response = ctx.runtime.submit(request, cancel).await.map_err(|e| PipelineError::Runtime(e.to_string()))?;
        let (_t, meta) = mixed(&response.output);
        segments_from_worker_words(result_json(&meta), sample_rate, language, &source, job_id)?
    };
    let output_sha = sha256_hex(text.as_bytes());
    let provenance = write_provenance(ctx, job_id, AudioCapability::AudioAlign, model, &source, &output_sha, sample_rate, channels, language)?;
    finish(segments, language.to_owned(), true, provenance, Provenance::AiTransformed, None)
}

/// Default P0 model ids.
pub fn p0_ids() -> (&'static str, &'static str, &'static str, &'static str) {
    (P0_WHISPER_ID, P0_SILERO_ID, P0_PIPER_HU_ID, P0_KOKORO_ID)
}

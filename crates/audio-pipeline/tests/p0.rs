//! P0 pipeline contract tests: mock/offline runtime, Tick segments, provenance, R4.7, U5, NY-4.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use cfa4_ai_jobs::{InMemoryProvenanceStore, ProvenanceStore};
use cfa4_ai_models::{P0_PIPER_HU_ID, P0_SILERO_ID, P0_WHISPER_ID};
use cfa4_ai_runtime_api::*;
use cfa4_audio_pipeline::{ModelRef, NY4_ASR_HOST, PipelineCtx, align, detect_voice, refuse_download, synthesize, transcribe};

mod common;
use cfa4_audiocpp_adapter::{AI_RAM_FLOOR_BYTES, AI_VRAM_FLOOR_BYTES, HardwareSnapshot};
use cfa4_time::Tick;
use common::{MockPiper, MockSilero, P0Route};
use tokio_util::sync::CancellationToken;

struct Scripted {
    last: Mutex<Option<InferenceRequest>>,
}

impl Scripted {
    fn new() -> Self {
        Self { last: Mutex::new(None) }
    }
}

fn health() -> RuntimeHealth {
    RuntimeHealth {
        state: RuntimeState::Ready,
        version: RuntimeVersion {
            cfa4_adapter_version: "test".into(),
            upstream_magnitude_revision: "test".into(),
            engine_abi: None,
            build_profile: "mock".into(),
        },
        active_jobs: 0,
        resident_models: 1,
        available_devices: Vec::new(),
        warnings: Vec::new(),
    }
}

#[async_trait]
impl InferenceRuntime for Scripted {
    async fn start(&self, _config: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError> {
        Ok(health())
    }
    async fn health(&self) -> Result<RuntimeHealth, RuntimeError> {
        Ok(health())
    }
    async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError> {
        Ok(Vec::new())
    }
    async fn load_model(&self, model_id: &ModelId, _device: Option<DeviceId>, _cancel: CancellationToken) -> Result<ModelStatus, RuntimeError> {
        Ok(ModelStatus {
            manifest: ModelManifest {
                id: model_id.clone(),
                display_name: model_id.clone(),
                local_path: PathBuf::from("/tmp/placeholder"),
                format: "mock".into(),
                file_size_bytes: 1,
                sha256: None,
                source_uri: None,
                model_license: Some("user-supplied".into()),
                accepted_license: true,
                user_installed: true,
                runtime_compatibility: vec!["mock".into()],
                task_capabilities: vec!["asr".into(), "vad".into(), "tts".into(), "align".into()],
            },
            state: ModelState::Resident,
            estimate: None,
            resident_devices: Vec::new(),
            last_error: None,
        })
    }
    async fn unload_model(&self, _model_id: &ModelId) -> Result<(), RuntimeError> {
        Ok(())
    }
    async fn submit(&self, request: InferenceRequest, _cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
        *self.last.lock().unwrap() = Some(request.clone());
        let (text, result, frames) = match request.task {
            InferenceTask::AudioTranscription => {
                let lang = match &request.input {
                    InferenceInput::Structured { payload } => payload.get("language").and_then(|v| v.as_str()).unwrap_or("en").to_string(),
                    _ => "en".into(),
                };
                (
                    Some("mock transcript".into()),
                    serde_json::json!({"language": lang, "language_forced": lang != "en" || matches!(&request.input, InferenceInput::Structured { payload } if payload.get("language").is_some()), "segments":[{"text":"mock transcript","start_sample":0,"end_sample":16000}]}),
                    0u64,
                )
            }
            InferenceTask::AudioVad => return Err(RuntimeError::InvalidRequest("VAD must use the tract Silero path, not audio.cpp".into())),
            InferenceTask::AudioTts => (Some("spoken".into()), serde_json::json!({}), 12_000),
            InferenceTask::AudioAlign => (None, serde_json::json!({"words":[{"word":"hello","start_sample":0,"end_sample":1600}]}), 0),
            _ => return Err(RuntimeError::InvalidRequest("unexpected task".into())),
        };
        Ok(InferenceResponse {
            job_id: request.job_id,
            output: InferenceOutput::Mixed {
                text,
                files: Vec::new(),
                metadata: serde_json::json!({"sample_rate": 48000, "channels": 1, "frames": frames, "result": result}),
            },
            finish_reason: FinishReason::Completed,
            usage: None,
            device_used: Some("cpu0".into()),
            device_requested: Some(DevicePreference::Auto),
            warnings: Vec::new(),
        })
    }
    async fn submit_stream(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceStream, RuntimeError> {
        let _ = self.submit(request, cancel).await?;
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        Ok(rx)
    }
    async fn cancel_job(&self, _job_id: &JobId) -> Result<(), RuntimeError> {
        Ok(())
    }
    async fn shutdown(&self) -> Result<(), RuntimeError> {
        Ok(())
    }
}

fn above() -> HardwareSnapshot {
    HardwareSnapshot { ram_bytes: AI_RAM_FLOOR_BYTES, vram_bytes: Some(AI_VRAM_FLOOR_BYTES) }
}

fn below() -> HardwareSnapshot {
    HardwareSnapshot { ram_bytes: 8 * 1024 * 1024 * 1024, vram_bytes: Some(4 * 1024 * 1024 * 1024) }
}

fn placeholder(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, b"user-supplied-not-a-weight").unwrap();
    p
}

fn model(id: &str, path: PathBuf) -> ModelRef {
    ModelRef { model_id: id.into(), model_version: "test".into(), path }
}

fn tone(frames: usize) -> Vec<f32> {
    (0..frames).map(|i| ((i as f32) * 0.01).sin() * 0.2).collect()
}

#[tokio::test]
async fn asr_emits_tick_segments_srt_mi_and_provenance() {
    let shm = tempfile::tempdir().unwrap();
    let model_path = placeholder(shm.path(), "whisper.bin");
    let rt = Scripted::new();
    let store = InMemoryProvenanceStore::new();
    let route = P0Route;
    let piper = MockPiper::new();
    let silero = MockSilero;
    let ctx = PipelineCtx {
        runtime: &rt,
        store: &store,
        hardware: above(),
        shm_dir: shm.path(),
        runtime_version: "audio-worker",
        backend: "mock",
        route: &route,
        piper: &piper,
        silero: &silero,
    };
    let out = transcribe(&ctx, "job-asr-1", &model(P0_WHISPER_ID, model_path), &tone(16_000), 16_000, 1, Some("hu"), CancellationToken::new()).await.unwrap();
    assert_eq!(out.language, "hu");
    assert!(out.language_forced);
    assert_eq!(out.asr_quality_host, Some(NY4_ASR_HOST));
    assert_eq!(out.segments.len(), 1);
    assert_eq!(out.segments[0].start(), Tick::ZERO);
    assert!(out.segments[0].end().0 > 0);
    assert_eq!(out.provenance.model_id, P0_WHISPER_ID);
    assert_eq!(out.provenance.source_sha256.len(), 64);
    store.get("job-asr-1").unwrap().unwrap();
    let srt = String::from_utf8(out.srt).unwrap();
    assert!(srt.contains("-->"), "{srt}");
    let vtt = String::from_utf8(out.webvtt).unwrap();
    assert!(vtt.contains("WEBVTT"), "{vtt}");
    assert_eq!(out.mi_json["schema"], "cfa4.mi.audio.segments.v1");
    assert!(out.mi_json["segments"][0]["start_tick"].is_i64());
}

#[tokio::test]
async fn hungarian_asr_does_not_compute_wer_and_points_at_ny4() {
    let src = include_str!("../src/pipeline.rs");
    assert!(!src.contains("wer(") && !src.to_lowercase().contains("word error"));
    assert!(src.contains("NY4_ASR_HOST"));
    assert_eq!(NY4_ASR_HOST, "CFA4-AI-NYELVI-LEFEDETTSEG/NY-4");
}

#[tokio::test]
async fn vad_requires_local_silero_file_and_emits_tick_intervals() {
    let shm = tempfile::tempdir().unwrap();
    let rt = Scripted::new();
    let store = InMemoryProvenanceStore::new();
    let route = P0Route;
    let piper = MockPiper::new();
    let silero_eng = MockSilero;
    let ctx = PipelineCtx {
        runtime: &rt,
        store: &store,
        hardware: above(),
        shm_dir: shm.path(),
        runtime_version: "audio-worker",
        backend: "mock",
        route: &route,
        piper: &piper,
        silero: &silero_eng,
    };
    let missing = ModelRef { model_id: P0_SILERO_ID.into(), model_version: "v6".into(), path: shm.path().join("no-such-silero.onnx") };
    let err = detect_voice(&ctx, "job-vad-miss", &missing, &tone(1600), 16_000, 1, CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, cfa4_audio_pipeline::PipelineError::ModelMissing(_)));
    let path = placeholder(shm.path(), "silero.onnx");
    let out = detect_voice(&ctx, "job-vad-1", &model(P0_SILERO_ID, path), &tone(1600), 16_000, 1, CancellationToken::new()).await.unwrap();
    assert_eq!(out.segments.len(), 1);
    assert!(out.segments[0].end_tick > out.segments[0].start_tick);
    assert_eq!(out.provenance.params_json["capability"], "vad");
}

#[tokio::test]
async fn tts_hungarian_uses_piper_writes_provenance_and_refuses_kokoro() {
    let shm = tempfile::tempdir().unwrap();
    let piper = placeholder(shm.path(), "imre.onnx");
    let kokoro = placeholder(shm.path(), "kokoro.onnx");
    let rt = Scripted::new();
    let store = InMemoryProvenanceStore::new();
    let route = P0Route;
    let piper_eng = MockPiper::new();
    let silero = MockSilero;
    let ctx = PipelineCtx {
        runtime: &rt,
        store: &store,
        hardware: above(),
        shm_dir: shm.path(),
        runtime_version: "audio-worker",
        backend: "mock",
        route: &route,
        piper: &piper_eng,
        silero: &silero,
    };
    let out = synthesize(&ctx, "job-tts-hu", "hu", "Az ősz 5. napján.", &model(P0_PIPER_HU_ID, piper), CancellationToken::new()).await.unwrap();
    assert_eq!(out.language, "hu");
    assert_eq!(out.provenance.model_id, P0_PIPER_HU_ID);
    store.get("job-tts-hu").unwrap().unwrap();
    assert_eq!(*piper_eng.calls.lock().unwrap(), 1);
    assert!(rt.last.lock().unwrap().as_ref().is_none_or(|r| r.task != InferenceTask::AudioTts));
    let err = synthesize(&ctx, "job-tts-ko", "hu", "szia", &model(cfa4_ai_models::P0_KOKORO_ID, kokoro), CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, cfa4_audio_pipeline::PipelineError::KokoroHungarianRefused | cfa4_audio_pipeline::PipelineError::Invalid(_)));
}

#[tokio::test]
async fn floor_and_download_are_refused() {
    assert!(refuse_download().is_err());
    let shm = tempfile::tempdir().unwrap();
    let path = placeholder(shm.path(), "whisper.bin");
    let rt = Scripted::new();
    let store = InMemoryProvenanceStore::new();
    let route = P0Route;
    let piper = MockPiper::new();
    let silero = MockSilero;
    let ctx = PipelineCtx {
        runtime: &rt,
        store: &store,
        hardware: below(),
        shm_dir: shm.path(),
        runtime_version: "audio-worker",
        backend: "mock",
        route: &route,
        piper: &piper,
        silero: &silero,
    };
    let err = transcribe(&ctx, "job-floor", &model(P0_WHISPER_ID, path), &tone(160), 16_000, 1, None, CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, cfa4_audio_pipeline::PipelineError::HardwareFloor(_)));
}

#[tokio::test]
async fn align_worker_words_become_ticks() {
    let shm = tempfile::tempdir().unwrap();
    let path = placeholder(shm.path(), "align.bin");
    let rt = Scripted::new();
    let store = InMemoryProvenanceStore::new();
    let route = P0Route;
    let piper = MockPiper::new();
    let silero = MockSilero;
    let ctx = PipelineCtx {
        runtime: &rt,
        store: &store,
        hardware: above(),
        shm_dir: shm.path(),
        runtime_version: "audio-worker",
        backend: "mock",
        route: &route,
        piper: &piper,
        silero: &silero,
    };
    let out = align(&ctx, "job-align-1", &model("align/mock", path), &tone(1600), 16_000, 1, "hello", "en", None, CancellationToken::new()).await.unwrap();
    assert_eq!(out.segments[0].start_tick, 0);
    assert!(out.segments[0].end_tick > 0);
}

#[test]
fn crate_ships_no_weight_files() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    fn walk(dir: &Path, hits: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, hits);
            } else if let Some(ext) = p.extension().and_then(|s| s.to_str())
                && matches!(ext, "onnx" | "bin" | "gguf" | "pt" | "safetensors")
            {
                hits.push(p);
            }
        }
    }
    let mut hits = Vec::new();
    walk(&root, &mut hits);
    assert!(hits.is_empty(), "bundled weights: {hits:?}");
}

#[test]
fn ctc_align_binds_ai_align_ticks() {
    use cfa4_ai_align::normalize::normalize;
    use cfa4_ai_align::vocab::Vocab;
    let v = Vocab::wav2vec2_960h();
    let n = normalize("HI", &v).unwrap();
    let mut seq = Vec::new();
    for (i, u) in n.units.iter().enumerate() {
        if i > 0 {
            seq.push(v.delimiter);
        }
        seq.extend(u.tokens.iter().copied());
        seq.push(v.blank);
    }
    let p = 0.9f32;
    let rest = ((1.0 - p) / (v.size as f32 - 1.0)).ln();
    let emission: Vec<f32> = seq.iter().flat_map(|&f| (0..v.size as u32).map(move |i| if i == f { p.ln() } else { rest })).collect();
    let proposal = cfa4_audio_pipeline::align::align_ctc("HI", &emission, Tick::ZERO).unwrap();
    assert!(!proposal.words.is_empty());
    assert!(proposal.words[0].end.0 >= proposal.words[0].start.0);
}

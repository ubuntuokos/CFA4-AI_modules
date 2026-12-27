//! Mock `cfa4-audio-runtime-worker` integration: ASR/VAD/TTS through AudioRuntime.

use std::path::{Path, PathBuf};
use std::time::Duration;

use cfa4_ai_jobs::{InMemoryProvenanceStore, ProvenanceStore};
use cfa4_ai_models::{P0_PIPER_HU_ID, P0_SILERO_ID, P0_WHISPER_ID};
use cfa4_ai_runtime_api::{BackendKind, InferenceRuntime, RuntimeConfig};
use cfa4_audio_pipeline::{ModelRef, PipelineCtx, detect_voice, synthesize, transcribe};

mod common;
use cfa4_audiocpp_adapter::{AI_RAM_FLOOR_BYTES, AI_VRAM_FLOOR_BYTES, AudioRuntime, AudioRuntimeConfig, HardwareSnapshot, WorkerBackend};
use common::{MockPiper, MockSilero, P0Route};
use tokio_util::sync::CancellationToken;

fn worker_bin() -> PathBuf {
    if let Ok(p) = std::env::var("CARGO_BIN_EXE_cfa4-audio-runtime-worker") {
        return PathBuf::from(p);
    }
    let exe = std::env::current_exe().expect("current exe");
    let debug = exe.parent().and_then(|p| p.parent()).expect("target dir");
    debug.join("cfa4-audio-runtime-worker")
}

fn runtime_config() -> RuntimeConfig {
    RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cpu],
        default_device: None,
        max_parallel_jobs: 1,
        max_resident_models: 4,
        memory_reserve_percent: 10,
        allow_cpu_fallback: true,
        local_only: true,
        startup_timeout: Duration::from_secs(5),
        shutdown_timeout: Duration::from_secs(5),
    }
}

fn placeholder(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, b"user-supplied-not-a-weight").unwrap();
    p
}

#[tokio::test]
async fn mock_worker_asr_vad_tts_round_trip() {
    let bin = worker_bin();
    assert!(bin.is_file(), "worker binary missing at {}", bin.display());
    let shm = tempfile::tempdir().unwrap();
    let whisper = placeholder(shm.path(), "whisper.bin");
    let silero = placeholder(shm.path(), "silero.onnx");
    let piper_path = placeholder(shm.path(), "imre.onnx");
    let rt = AudioRuntime::new(AudioRuntimeConfig {
        worker_bin: bin,
        backend: WorkerBackend::Mock,
        library: None,
        shm_dir: shm.path().to_path_buf(),
        hardware: HardwareSnapshot { ram_bytes: AI_RAM_FLOOR_BYTES, vram_bytes: Some(AI_VRAM_FLOOR_BYTES) },
        startup_timeout: Duration::from_secs(5),
    })
    .unwrap();
    rt.start(runtime_config()).await.unwrap();
    rt.register_local_path(P0_WHISPER_ID.into(), whisper.clone()).await.unwrap();
    rt.register_local_path(P0_SILERO_ID.into(), silero.clone()).await.unwrap();
    rt.register_local_path(P0_PIPER_HU_ID.into(), piper_path.clone()).await.unwrap();
    rt.load_model(&P0_WHISPER_ID.into(), None, CancellationToken::new()).await.unwrap();
    rt.load_model(&P0_SILERO_ID.into(), None, CancellationToken::new()).await.unwrap();
    rt.load_model(&P0_PIPER_HU_ID.into(), None, CancellationToken::new()).await.unwrap();

    let store = InMemoryProvenanceStore::new();
    let route = P0Route;
    let piper = MockPiper::new();
    let silero_eng = MockSilero;
    let ctx = PipelineCtx {
        runtime: &rt,
        store: &store,
        hardware: HardwareSnapshot { ram_bytes: AI_RAM_FLOOR_BYTES, vram_bytes: Some(AI_VRAM_FLOOR_BYTES) },
        shm_dir: shm.path(),
        runtime_version: "audio-worker",
        backend: "mock",
        route: &route,
        piper: &piper,
        silero: &silero_eng,
    };
    let pcm: Vec<f32> = (0..16_000).map(|i| ((i as f32) * 0.02).sin() * 0.3).collect();
    let asr = transcribe(
        &ctx,
        "job-w-asr",
        &ModelRef { model_id: P0_WHISPER_ID.into(), model_version: "ggml-base".into(), path: whisper },
        &pcm,
        16_000,
        1,
        Some("hu"),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(asr.language, "hu");
    assert!(asr.language_forced);
    assert!(!asr.segments.is_empty());
    store.get("job-w-asr").unwrap().unwrap();

    let vad = detect_voice(
        &ctx,
        "job-w-vad",
        &ModelRef { model_id: P0_SILERO_ID.into(), model_version: "v6.2.1".into(), path: silero },
        &pcm,
        16_000,
        1,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(!vad.segments.is_empty());

    let tts = synthesize(
        &ctx,
        "job-w-tts",
        "hu",
        "Az ősz 2026. december 5.",
        &ModelRef { model_id: P0_PIPER_HU_ID.into(), model_version: "a60bfb1".into(), path: piper_path },
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(tts.provenance.model_id, P0_PIPER_HU_ID);
    store.get("job-w-tts").unwrap().unwrap();
    rt.shutdown().await.unwrap();
}

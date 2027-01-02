//! The native path of the worker against a stand-in `libaudiocpp` (no engine, no weights), and
//! an opt-in check against a real build of the pinned library.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use cfa4_ai_runtime_api::*;
use cfa4_audiocpp_adapter::{AI_RAM_FLOOR_BYTES, AI_VRAM_FLOOR_BYTES, AudioRuntime, AudioRuntimeConfig, HardwareSnapshot, WorkerBackend, write_pcm};
use tokio_util::sync::CancellationToken;

struct Fixture {
    dir: tempfile::TempDir,
    rt: AudioRuntime,
}

fn build_fake(dir: &Path) -> PathBuf {
    let so = dir.join("libfake_full.so");
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fake_audiocpp_full.c");
    let status = Command::new("gcc").args(["-shared", "-fPIC", "-o"]).arg(&so).arg(&src).status().unwrap();
    assert!(status.success());
    so
}

async fn start(library: impl FnOnce(&Path) -> PathBuf) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let rt = AudioRuntime::new(AudioRuntimeConfig {
        worker_bin: PathBuf::from(env!("CARGO_BIN_EXE_cfa4-audio-runtime-worker")),
        backend: WorkerBackend::Native,
        library: Some(library(dir.path())),
        shm_dir: dir.path().to_path_buf(),
        hardware: HardwareSnapshot { ram_bytes: AI_RAM_FLOOR_BYTES, vram_bytes: Some(AI_VRAM_FLOOR_BYTES) },
        startup_timeout: Duration::from_secs(10),
    })
    .unwrap();
    rt.start(RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cpu],
        default_device: None,
        max_parallel_jobs: 1,
        max_resident_models: 4,
        memory_reserve_percent: 10,
        allow_cpu_fallback: true,
        local_only: true,
        startup_timeout: Duration::from_secs(10),
        shutdown_timeout: Duration::from_secs(5),
    })
    .await
    .unwrap();
    Fixture { dir, rt }
}

impl Fixture {
    async fn model(&self, id: &str) {
        let path = self.dir.path().join(id);
        std::fs::write(&path, b"placeholder").unwrap();
        self.rt.register_local_path(id.into(), path).await.unwrap();
        self.rt.load_model(&id.into(), None, CancellationToken::new()).await.unwrap();
    }

    async fn run(&self, job: &str, model: &str, task: InferenceTask, payload: serde_json::Value) -> Result<(String, serde_json::Value), RuntimeError> {
        let response = self.rt.submit(request(job, model, task, payload), CancellationToken::new()).await?;
        let InferenceOutput::Mixed { text, metadata, .. } = response.output else { panic!("audio output") };
        Ok((text.unwrap_or_default(), metadata))
    }
}

fn request(job: &str, model: &str, task: InferenceTask, payload: serde_json::Value) -> InferenceRequest {
    InferenceRequest {
        job_id: job.into(),
        model_id: model.into(),
        task,
        input: InferenceInput::Structured { payload },
        options: InferenceOptions {
            max_output_tokens: None,
            temperature: None,
            top_p: None,
            seed: None,
            stop_sequences: vec![],
            stream: false,
            structured_output_schema: None,
        },
        device_preference: DevicePreference::CpuOnly,
        resource_policy: ResourcePolicy::Interactive,
        deadline_ms: None,
        trace_id: "t".into(),
    }
}

/// Each task gets its own session, each model its own handle, and the input keeps its own rate.
#[tokio::test]
async fn native_vad_asr_align_and_tts_reach_the_library() {
    let f = start(build_fake).await;
    f.model("silero").await;
    f.model("whisper").await;
    write_pcm(f.dir.path(), "cfa4-ai-in", &[0.1; 320], 16_000, 2).unwrap();

    let (text, meta) = f.run("j1", "silero", InferenceTask::AudioVad, serde_json::json!({ "shm": "cfa4-ai-in" })).await.unwrap();
    assert!(text.starts_with("model=silero task=vad rate=16000 ch=2"), "{text}");
    assert_eq!(meta["result"]["segments"][0]["end_sample"], 160);

    let payload = serde_json::json!({ "shm": "cfa4-ai-in", "language": "hu", "text": "ignored" });
    let (text, meta) = f.run("j2", "whisper", InferenceTask::AudioTranscription, payload).await.unwrap();
    assert!(text.starts_with("model=whisper task=asr"), "{text}");
    assert!(text.ends_with("text= option_lang="), "{text}");
    assert_eq!(meta["result"]["language"], "hu");
    assert_eq!(meta["result"]["segments"][0]["text"], "span");

    let payload = serde_json::json!({ "shm": "cfa4-ai-in", "language": "hu", "text": "szia" });
    let (text, meta) = f.run("j3", "whisper", InferenceTask::AudioAlign, payload).await.unwrap();
    assert!(text.ends_with("text=szia option_lang="), "{text}");
    assert_eq!(meta["result"]["words"][0]["word"], "word");
    assert_eq!(meta["result"]["words"][0]["end_sample"], 160);

    let (text, meta) = f.run("j4", "silero", InferenceTask::AudioTts, serde_json::json!({ "text": "szia", "language": "hu" })).await.unwrap();
    assert!(text.starts_with("model=silero task=tts"), "{text}");
    assert_eq!(meta["sample_rate"], 24_000);
    assert_eq!(meta["frames"], 8);

    f.rt.unload_model(&"whisper".into()).await.unwrap();
    assert!(f.run("j5", "whisper", InferenceTask::AudioVad, serde_json::json!({ "shm": "cfa4-ai-in" })).await.is_err());
    f.rt.shutdown().await.unwrap();
}

/// The engine has no cancel call: cancel, deadline and crash end the worker, and the next job
/// runs in a new one with the model loaded again.
#[tokio::test]
async fn a_cancelled_timed_out_or_crashed_run_does_not_poison_the_next() {
    let f = start(build_fake).await;
    f.model("m").await;
    let tts = |text: &str| serde_json::json!({ "text": text });

    let cancel = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        f.rt.cancel_job(&"slow".into()).await.unwrap();
    };
    let (slow, ()) = tokio::join!(f.run("slow", "m", InferenceTask::AudioTts, tts("hang")), cancel);
    assert!(matches!(slow, Err(RuntimeError::Cancelled)), "{slow:?}");
    let (text, _) = f.run("next", "m", InferenceTask::AudioTts, tts("after cancel")).await.unwrap();
    assert!(text.contains("after cancel"), "{text}");

    let mut late = request("late", "m", InferenceTask::AudioTts, tts("hang"));
    late.deadline_ms = Some(300);
    let late = f.rt.submit(late, CancellationToken::new()).await;
    assert!(matches!(late, Err(RuntimeError::Timeout)), "{late:?}");
    let (text, _) = f.run("next2", "m", InferenceTask::AudioTts, tts("after timeout")).await.unwrap();
    assert!(text.contains("after timeout"), "{text}");

    let crash = f.run("crash", "m", InferenceTask::AudioTts, tts("abort")).await;
    assert!(matches!(crash, Err(RuntimeError::EngineCrashed(_))), "{crash:?}");
    let (text, _) = f.run("next3", "m", InferenceTask::AudioTts, tts("after crash")).await.unwrap();
    assert!(text.contains("after crash"), "{text}");
    f.rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_refused_model_is_an_error_and_a_directory_model_loads() {
    let f = start(build_fake).await;
    let broken = f.dir.path().join("broken");
    std::fs::write(&broken, b"x").unwrap();
    f.rt.register_local_path("b".into(), broken).await.unwrap();
    assert!(f.rt.load_model(&"b".into(), None, CancellationToken::new()).await.is_err());
    let package = f.dir.path().join("package");
    std::fs::create_dir(&package).unwrap();
    f.rt.register_directory_path("d".into(), package).await.unwrap();
    f.rt.load_model(&"d".into(), None, CancellationToken::new()).await.unwrap();
    f.rt.shutdown().await.unwrap();
}

/// Opt in with `CFA4_AUDIOCPP_LIB=/abs/libaudiocpp.so` (a local build of the pinned commit):
/// ABI and every symbol the worker calls resolve, and a bad model is an error, not a crash.
#[tokio::test]
async fn real_library_when_provided() {
    let Some(lib) = std::env::var_os("CFA4_AUDIOCPP_LIB").map(PathBuf::from) else {
        eprintln!("CFA4_AUDIOCPP_LIB is not set: skipped");
        return;
    };
    assert_eq!(cfa4_audio_runtime_worker::probe_library(&lib).unwrap() >> 16, 0);
    let f = start(|_| lib).await;
    let bad = f.dir.path().join("not-a-model.bin");
    std::fs::write(&bad, b"not a model").unwrap();
    f.rt.register_local_path("m".into(), bad).await.unwrap();
    for _ in 0..50 {
        let err = f.rt.load_model(&"m".into(), None, CancellationToken::new()).await.unwrap_err();
        assert!(matches!(err, RuntimeError::ModelIntegrity(_)), "{err:?}");
    }
    f.rt.shutdown().await.unwrap();
}

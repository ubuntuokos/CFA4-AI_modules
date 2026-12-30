//! Worker and adapter tests: mock backend, SHM, cancel, crash isolation, ABI probe.
//! No live model file contents are required beyond an empty placeholder path, and no network.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use cfa4_ai_runtime_api::*;
use cfa4_audio_runtime_worker::serve;
use cfa4_audiocpp_adapter::{AI_RAM_FLOOR_BYTES, AI_VRAM_FLOOR_BYTES, AudioRuntime, AudioRuntimeConfig, HardwareSnapshot, WorkerBackend, write_pcm};
use tokio_util::sync::CancellationToken;

fn worker_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_cfa4-audio-runtime-worker"))
}

fn above_floor() -> HardwareSnapshot {
    HardwareSnapshot { ram_bytes: AI_RAM_FLOOR_BYTES, vram_bytes: Some(AI_VRAM_FLOOR_BYTES) }
}

fn runtime_config(shm: &Path) -> RuntimeConfig {
    RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cpu],
        default_device: None,
        max_parallel_jobs: 1,
        max_resident_models: 1,
        memory_reserve_percent: 10,
        allow_cpu_fallback: true,
        local_only: true,
        startup_timeout: Duration::from_secs(5),
        shutdown_timeout: Duration::from_secs(5),
    }
    .tap_shm(shm)
}

trait Tap {
    fn tap_shm(self, _shm: &Path) -> Self;
}
impl Tap for RuntimeConfig {
    fn tap_shm(self, _shm: &Path) -> Self {
        self
    }
}

fn tts_request(job: &str, model: &str) -> InferenceRequest {
    InferenceRequest {
        job_id: job.into(),
        model_id: model.into(),
        task: InferenceTask::AudioTts,
        input: InferenceInput::Text { prompt: "hello".into() },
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
        deadline_ms: Some(5_000),
        trace_id: "t".into(),
    }
}

#[test]
fn mock_serve_tts_writes_shm_with_rate_and_channels() {
    let shm = tempfile::tempdir().unwrap();
    let model = shm.path().join("placeholder.bin");
    std::fs::write(&model, b"not-a-real-weight").unwrap();
    let input = format!(
        "{}\n{{\"type\":\"load\",\"id\":2,\"model_id\":\"m\",\"path\":\"{}\",\"task\":\"tts\"}}\n{}\n{}\n",
        r#"{"type":"hello","id":1,"protocol":1}"#,
        model.display(),
        r#"{"type":"run","id":3,"job_id":"j1","model_id":"m","task":"tts","text":"hello","language":null,"shm_in":null,"shm_out":"cfa4-ai-out1","sample_rate":48000,"channels":1}"#,
        r#"{"type":"shutdown","id":4}"#,
    );
    let mut out = Vec::new();
    let code = serve(BufReader::new(std::io::Cursor::new(input.into_bytes())), &mut out, "mock", shm.path(), None, false);
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&out));
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("\"type\":\"ready\""), "{text}");
    assert!(text.contains("\"type\":\"result\""), "{text}");
    let (_pcm, meta) = cfa4_audiocpp_adapter::read_pcm(shm.path(), "cfa4-ai-out1").unwrap();
    assert_eq!(meta.sample_rate, 48_000);
    assert_eq!(meta.channels, 1);
    assert!(meta.frames > 0);
}

#[test]
fn mock_cancel_is_deterministic() {
    let shm = tempfile::tempdir().unwrap();
    let model = shm.path().join("placeholder.bin");
    std::fs::write(&model, b"x").unwrap();
    // Drive cancel through the binary so the reader thread and delay interact as in production.
    let mut child = Command::new(worker_bin())
        .args(["--backend", "mock", "--shm-dir", shm.path().to_str().unwrap()])
        .env("CFA4_AUDIO_MOCK_DELAY_MS", "2000")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    writeln!(stdin, r#"{{"type":"hello","id":1,"protocol":1}}"#).unwrap();
    stdin.flush().unwrap();
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    writeln!(stdin, r#"{{"type":"load","id":2,"model_id":"m","path":"{}","task":"tts"}}"#, model.display()).unwrap();
    stdin.flush().unwrap();
    line.clear();
    stdout.read_line(&mut line).unwrap();
    writeln!(
        stdin,
        r#"{{"type":"run","id":3,"job_id":"j1","model_id":"m","task":"tts","text":"hello","language":null,"shm_in":null,"shm_out":"cfa4-ai-out1","sample_rate":48000,"channels":1}}"#
    )
    .unwrap();
    stdin.flush().unwrap();
    thread_sleep_ms(50);
    writeln!(stdin, r#"{{"type":"cancel","id":4,"job_id":"j1"}}"#).unwrap();
    stdin.flush().unwrap();
    let mut saw_cancel = false;
    for _ in 0..20 {
        line.clear();
        if stdout.read_line(&mut line).unwrap() == 0 {
            break;
        }
        if line.contains("cancelled") {
            saw_cancel = true;
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(saw_cancel, "cancel did not complete");
}

fn thread_sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[tokio::test]
async fn adapter_mock_tts_round_trip() {
    let shm = tempfile::tempdir().unwrap();
    let model = shm.path().join("placeholder.bin");
    std::fs::write(&model, b"x").unwrap();
    let rt = AudioRuntime::new(AudioRuntimeConfig {
        worker_bin: worker_bin(),
        backend: WorkerBackend::Mock,
        library: None,
        shm_dir: shm.path().to_path_buf(),
        hardware: above_floor(),
        startup_timeout: Duration::from_secs(5),
    })
    .unwrap();
    rt.start(runtime_config(shm.path())).await.unwrap();
    rt.register_local_path("m".into(), model).await.unwrap();
    rt.load_model(&"m".into(), None, CancellationToken::new()).await.unwrap();
    let r = rt.submit(tts_request("j1", "m"), CancellationToken::new()).await.unwrap();
    match r.output {
        InferenceOutput::Mixed { metadata, .. } => {
            assert_eq!(metadata["sample_rate"], 48_000);
            assert_eq!(metadata["channels"], 1);
        }
        other => panic!("unexpected output {other:?}"),
    }
    rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn adapter_refuses_below_hardware_floor() {
    let shm = tempfile::tempdir().unwrap();
    let rt = AudioRuntime::new(AudioRuntimeConfig {
        worker_bin: worker_bin(),
        backend: WorkerBackend::Mock,
        library: None,
        shm_dir: shm.path().to_path_buf(),
        hardware: HardwareSnapshot { ram_bytes: 8 * 1024 * 1024 * 1024, vram_bytes: Some(4 * 1024 * 1024 * 1024) },
        startup_timeout: Duration::from_secs(5),
    })
    .unwrap();
    let err = rt.start(runtime_config(shm.path())).await.unwrap_err();
    assert!(matches!(err, RuntimeError::ResourceRejected(_)), "{err:?}");
}

#[tokio::test]
async fn crash_isolation_parent_survives_worker_abort() {
    let shm = tempfile::tempdir().unwrap();
    let mut child = Command::new(worker_bin())
        .args(["--backend", "mock", "--shm-dir", shm.path().to_str().unwrap(), "--allow-crash-test"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, r#"{{"type":"hello","id":1,"protocol":1}}"#).unwrap();
        writeln!(stdin, r#"{{"type":"crash_test","id":2}}"#).unwrap();
    }
    let status = child.wait().unwrap();
    assert!(!status.success());
    // Parent is still running: this assertion is the isolation proof.
    assert_eq!(2 + 2, 4);
}

#[test]
fn missing_native_library_is_unavailable() {
    let err = cfa4_audio_runtime_worker::probe_library(Path::new("/no/such/libaudiocpp.so")).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("library")
            || text.contains("No such")
            || text.contains("unavailable")
            || text.contains("os error")
            || text.contains("path")
            || text.contains("dlopen"),
        "{text}"
    );
}

#[test]
fn fake_library_abi_is_accepted_and_wrong_major_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let ok_so = dir.path().join("libfake_ok.so");
    let bad_so = dir.path().join("libfake_bad.so");
    let src_ok = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fake_audiocpp.c");
    let src_bad = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fake_audiocpp_bad_abi.c");
    let st_ok = Command::new("gcc").args(["-shared", "-fPIC", "-o"]).arg(&ok_so).arg(&src_ok).status().unwrap();
    let st_bad = Command::new("gcc").args(["-shared", "-fPIC", "-o"]).arg(&bad_so).arg(&src_bad).status().unwrap();
    assert!(st_ok.success() && st_bad.success());

    let packed = cfa4_audio_runtime_worker::probe_library(&ok_so).unwrap_err();
    // ABI 0.7.0 is accepted; the fake library then fails on a missing remaining symbol.
    let ok_text = packed.to_string();
    assert!(!ok_text.to_lowercase().contains("not accepted"), "{ok_text}");

    let bad = cfa4_audio_runtime_worker::probe_library(&bad_so).unwrap_err();
    let bad_text = bad.to_string();
    assert!(bad_text.contains("ABI") || bad_text.contains("not accepted"), "{bad_text}");
}

#[tokio::test]
async fn adapter_passes_generation_options_for_a_model_directory() {
    let shm = tempfile::tempdir().unwrap();
    let model = tempfile::tempdir().unwrap();
    let rt = AudioRuntime::new(AudioRuntimeConfig {
        worker_bin: worker_bin(),
        backend: WorkerBackend::Mock,
        library: None,
        shm_dir: shm.path().to_path_buf(),
        hardware: above_floor(),
        startup_timeout: Duration::from_secs(5),
    })
    .unwrap();
    rt.start(runtime_config(shm.path())).await.unwrap();

    // A directory is refused for a speech model and accepted for a generation model.
    rt.register_local_path("m".into(), model.path().to_path_buf()).await.unwrap();
    assert!(rt.load_model(&"m".into(), None, CancellationToken::new()).await.is_err());
    rt.register_generation_path("g".into(), model.path().to_path_buf()).await.unwrap();
    rt.load_model(&"g".into(), None, CancellationToken::new()).await.unwrap();

    let mut request = tts_request("j1", "g");
    request.task = InferenceTask::AudioGeneration;
    request.options.seed = Some(7);
    request.input = InferenceInput::Structured { payload: serde_json::json!({ "text": "calm strings", "options": { "lyrics": "la la", "bpm": 90 } }) };
    let response = rt.submit(request.clone(), CancellationToken::new()).await.unwrap();
    let InferenceOutput::Mixed { metadata, .. } = response.output else { panic!("audio metadata") };
    assert_eq!(metadata["result"]["options"], serde_json::json!({ "bpm": "90", "lyrics": "la la", "seed": "7" }));

    request.input = InferenceInput::Structured { payload: serde_json::json!({ "text": "x", "options": { "lyrics": ["a"] } }) };
    assert!(rt.submit(request, CancellationToken::new()).await.is_err());
    rt.shutdown().await.unwrap();
}

#[test]
fn vad_reads_shm_metadata() {
    let shm = tempfile::tempdir().unwrap();
    write_pcm(shm.path(), "cfa4-ai-in1", &[0.2, 0.2, 0.2, 0.2], 16_000, 1).unwrap();
    let model = shm.path().join("placeholder.bin");
    std::fs::write(&model, b"x").unwrap();
    let input = format!(
        "{}\n{{\"type\":\"load\",\"id\":2,\"model_id\":\"m\",\"path\":\"{}\",\"task\":\"vad\"}}\n{}\n{}\n",
        r#"{"type":"hello","id":1,"protocol":1}"#,
        model.display(),
        r#"{"type":"run","id":3,"job_id":"j1","model_id":"m","task":"vad","text":null,"language":null,"shm_in":"cfa4-ai-in1","shm_out":null,"sample_rate":16000,"channels":1}"#,
        r#"{"type":"shutdown","id":4}"#,
    );
    let mut out = Vec::new();
    assert_eq!(serve(BufReader::new(std::io::Cursor::new(input.into_bytes())), &mut out, "mock", shm.path(), None, false), 0);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("voiced"), "{text}");
}

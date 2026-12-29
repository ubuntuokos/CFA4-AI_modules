//! The llama.cpp provider over a scripted fake worker process (CFA4-MODEL-RUNTIME-MANAGER-001
//! MR-04): start → load → submit → stream → unload → shutdown, through the real host client and
//! the real protocol v5 wire. The fake worker is this test binary itself, started through a small
//! shell wrapper that sets `MRM_FAKE_WORKER=1` (the provider clears the environment).

use std::io::{BufReader, BufWriter, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use cfa4_ai_protocol::{
    Caps, Feature, Limits, Loaded, Message, MessageReader, Partial, PartialChannel, Residency, RunResult, Stats, WorkerInfo, write_message,
};
use cfa4_ai_runtime_api::{
    BackendKind, DevicePreference, InferenceChunk, InferenceInput, InferenceOptions, InferenceOutput, InferenceRequest, InferenceTask, ModelState,
    ResourcePolicy, RuntimeConfig, RuntimeProviderFactory, RuntimeState,
};
use cfa4_llm_worker::provider::{LlamaCppConfig, LlamaCppFactory};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

const SHM_DIR: &str = "/dev/shm";

fn shm_path(shm: &str) -> PathBuf {
    Path::new(SHM_DIR).join(shm.trim_start_matches('/'))
}

/// The scripted worker: answers `hello`, `load`, `run`, `unload`, `shutdown`.
fn fake_worker() {
    let Ok(socket) = std::env::var("CFA4_AI_SOCKET") else { return };
    let Ok(stream) = UnixStream::connect(&socket) else { return };
    let mut r = MessageReader::new(BufReader::new(stream.try_clone().expect("clone")));
    let mut w = BufWriter::new(stream);
    let mut loaded = false;
    // the run id of a job that waits for `cancel` (prompt "wait")
    let mut waiting = None;
    while let Ok(Some(msg)) = r.next_message() {
        match msg {
            Message::Hello(h) => {
                let caps = Caps {
                    id: 1,
                    reply_to: h.id,
                    protocol: 5,
                    worker: WorkerInfo { name: "fake-llm-worker".into(), version: "0.0.1".into(), license: None },
                    impls: vec!["llm-llamacpp".into()],
                    limits: Limits { max_jobs: 1, max_buffer_bytes: None },
                    devices: None,
                    features: Some(vec![Feature::Cancel, Feature::Stream]),
                };
                write_message(&mut w, &Message::Caps(caps)).expect("caps");
            }
            Message::Load(l) => {
                loaded = l.weights_dir.as_deref().is_some_and(|d| Path::new(d).is_dir());
                let reply = if loaded {
                    Message::Loaded(Loaded { id: 2, reply_to: l.id, implementation: "llm-llamacpp".into(), vram_mb: 0 })
                } else {
                    Message::Error(cfa4_ai_protocol::ErrorMessage {
                        id: 2,
                        reply_to: Some(l.id),
                        job: None,
                        code: cfa4_ai_protocol::ErrorCode::ModelMissing,
                        message: "no model folder".into(),
                        retryable: None,
                        subcode: None,
                    })
                };
                write_message(&mut w, &reply).expect("load reply");
            }
            Message::Run(run) => {
                assert!(loaded, "run before load");
                let prompt = run.inputs.get("prompt").expect("prompt buffer");
                let body: Value = serde_json::from_slice(&std::fs::read(shm_path(&prompt.shm)).expect("read prompt")).expect("prompt json");
                let content = body["messages"][0]["content"].as_str().unwrap_or_default().to_owned();
                if content == "wait" {
                    let p = Partial { id: 9, reply_to: run.id, job: run.job.clone(), seq: 0, text: content, channel: Some(PartialChannel::Answer) };
                    write_message(&mut w, &Message::Partial(p)).expect("partial");
                    w.flush().expect("flush");
                    waiting = Some(run.id);
                    continue;
                }
                for (seq, piece) in [content.clone(), "!".to_owned()].into_iter().enumerate() {
                    let p = Partial {
                        id: 10 + seq as u64,
                        reply_to: run.id,
                        job: run.job.clone(),
                        seq: seq as u64,
                        text: piece,
                        channel: Some(PartialChannel::Answer),
                    };
                    write_message(&mut w, &Message::Partial(p)).expect("partial");
                }
                let answer = json!({"text": format!("{content}!"), "reasoning": "", "finish_reason": "stop",
                    "usage": {"prompt_tokens": 3, "completion_tokens": 2}});
                let bytes = serde_json::to_vec(&answer).expect("answer json");
                let out = run.outputs.get("text").expect("text buffer");
                let mut file = std::fs::OpenOptions::new().write(true).open(shm_path(&out.shm)).expect("open out");
                file.write_all(&bytes).expect("write out");
                file.set_len(bytes.len() as u64).expect("truncate out");
                let done = run.outputs.get("text").cloned().map(|mut b| {
                    b.len = bytes.len() as u64;
                    b
                });
                let result = RunResult {
                    id: 20,
                    reply_to: run.id,
                    job: run.job.clone(),
                    outputs: done.into_iter().map(|b| ("text".to_owned(), b)).collect(),
                    metrics: Some(cfa4_ai_protocol::Metrics { elapsed_ms: Some(7), peak_vram_mb: None }),
                    watermarked: None,
                    state: None,
                };
                write_message(&mut w, &Message::Result(result)).expect("result");
            }
            Message::Cancel(c) => {
                if let Some(run_id) = waiting.take() {
                    let e = cfa4_ai_protocol::ErrorMessage {
                        id: 25,
                        reply_to: Some(run_id),
                        job: Some(c.job),
                        code: cfa4_ai_protocol::ErrorCode::Cancelled,
                        message: "cancelled".into(),
                        retryable: None,
                        subcode: None,
                    };
                    write_message(&mut w, &Message::Error(e)).expect("cancelled");
                }
            }
            Message::Unload(u) => {
                loaded = false;
                let stats = Stats { id: 30, reply_to: Some(u.id), loaded: Vec::<Residency>::new(), rss_mb: Some(64) };
                write_message(&mut w, &Message::Stats(stats)).expect("stats");
            }
            Message::Shutdown(_) => break,
            _ => {}
        }
        w.flush().expect("flush");
    }
}

#[test]
fn fake_worker_entry() {
    if std::env::var_os("MRM_FAKE_WORKER").is_some() {
        fake_worker();
    }
}

fn private_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cfa4-mrm04-{name}-{}-{:x}", std::process::id(), {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
    }));
    std::fs::create_dir_all(&dir).expect("dir");
    dir
}

/// A wrapper that starts this test binary as the fake worker.
fn fake_worker_script(dir: &Path) -> PathBuf {
    let exe = std::env::current_exe().expect("current exe");
    let script = dir.join("fake-worker.sh");
    std::fs::write(&script, format!("#!/bin/sh\nMRM_FAKE_WORKER=1 exec '{}' --exact fake_worker_entry --nocapture\n", exe.display())).expect("script");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    script
}

fn runtime_config() -> RuntimeConfig {
    RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cpu],
        default_device: None,
        max_parallel_jobs: 1,
        max_resident_models: 1,
        memory_reserve_percent: 10,
        allow_cpu_fallback: false,
        local_only: true,
        startup_timeout: Duration::from_secs(30),
        shutdown_timeout: Duration::from_secs(5),
    }
}

fn text_request(prompt: &str) -> InferenceRequest {
    InferenceRequest {
        job_id: "job-1".into(),
        model_id: "unused".into(),
        task: InferenceTask::TextGeneration,
        input: InferenceInput::Text { prompt: prompt.into() },
        options: InferenceOptions {
            max_output_tokens: Some(16),
            temperature: Some(0.0),
            top_p: None,
            seed: Some(7),
            stop_sequences: vec![],
            stream: false,
            structured_output_schema: None,
        },
        device_preference: DevicePreference::Auto,
        resource_policy: ResourcePolicy::Interactive,
        deadline_ms: Some(30_000),
        trace_id: "t-1".into(),
    }
}

#[tokio::test]
async fn the_provider_drives_the_worker_through_load_submit_stream_unload_and_shutdown() {
    let dir = private_dir("provider");
    let script = fake_worker_script(&dir);
    let model = private_dir("model");
    let config = LlamaCppConfig::new(&script, &script, &dir);
    assert!(config.validate().is_ok(), "{:?}", config.validate());
    let factory = LlamaCppFactory::new(config);
    assert_eq!(factory.provider_id(), "llm-llamacpp");
    let probe = factory.probe().await.expect("probe");
    assert!(probe.available && probe.incompatibilities.is_empty());
    assert!(probe.backends.contains(&BackendKind::Cuda));

    let runtime = factory.create(runtime_config()).await.expect("create");
    let health = runtime.start(runtime_config()).await.expect("start");
    assert_eq!(health.state, RuntimeState::Ready);
    assert_eq!(health.resident_models, 0);
    assert_eq!(runtime.enumerate_devices().await.expect("devices").len(), 1);

    let model_id = model.to_string_lossy().into_owned();
    let status = runtime.load_model(&model_id, Some("cpu0".into()), CancellationToken::new()).await.expect("load");
    assert_eq!(status.state, ModelState::Resident);
    assert_eq!(status.resident_devices, vec!["cpu0".to_owned()]);
    assert_eq!(runtime.health().await.expect("health").resident_models, 1);

    let response = runtime.submit(text_request("hello"), CancellationToken::new()).await.expect("submit");
    assert_eq!(response.output, InferenceOutput::Text { content: "hello!".into() });
    assert_eq!(response.device_used.as_deref(), Some("cpu0"));
    let usage = response.usage.expect("usage");
    assert_eq!((usage.input_tokens, usage.output_tokens, usage.elapsed_ms), (Some(3), Some(2), 7));

    // streamed: two answer pieces, then the final chunk
    let mut stream = runtime.submit_stream(text_request("hi"), CancellationToken::new()).await.expect("stream");
    let mut pieces = String::new();
    let mut final_seen = false;
    while let Some(item) = stream.recv().await {
        match item.expect("chunk") {
            InferenceChunk::Text { delta } => pieces.push_str(&delta),
            InferenceChunk::Final { finish_reason, device_used, .. } => {
                final_seen = true;
                assert_eq!(device_used.as_deref(), Some("cpu0"));
                assert_eq!(finish_reason, cfa4_ai_runtime_api::FinishReason::Completed);
            }
            other => panic!("unexpected chunk: {other:?}"),
        }
    }
    assert_eq!(pieces, "hi!");
    assert!(final_seen, "a stream ends with exactly one Final");

    // a cancelled token never starts a job
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(runtime.submit(text_request("x"), cancelled).await, Err(cfa4_ai_runtime_api::RuntimeError::Cancelled)));

    let metrics = runtime.metrics().await.expect("metrics");
    assert_eq!(metrics.restarts, 0);
    assert!(metrics.model_load_ms.is_some(), "the load time is measured");

    runtime.unload_model(&model_id).await.expect("unload");
    assert_eq!(runtime.health().await.expect("health").resident_models, 0);
    assert!(matches!(runtime.submit(text_request("x"), CancellationToken::new()).await, Err(cfa4_ai_runtime_api::RuntimeError::ModelIntegrity(_))));

    runtime.shutdown().await.expect("shutdown");
    assert_eq!(runtime.health().await.expect("health").state, RuntimeState::Stopped);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&model);
}

/// A running stream must not block `health`, `metrics` or `cancel_job` (AC-05, AC-13).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_stream_can_be_observed_and_cancelled() {
    let dir = private_dir("cancel");
    let script = fake_worker_script(&dir);
    let model = private_dir("cancel-model");
    let factory = LlamaCppFactory::new(LlamaCppConfig::new(&script, &script, &dir));
    let runtime = std::sync::Arc::new(factory.create(runtime_config()).await.expect("create"));
    runtime.start(runtime_config()).await.expect("start");
    let model_id = model.to_string_lossy().into_owned();
    runtime.load_model(&model_id, Some("cpu0".into()), CancellationToken::new()).await.expect("load");

    let mut stream = runtime.submit_stream(text_request("wait"), CancellationToken::new()).await.expect("stream");
    assert!(matches!(stream.recv().await, Some(Ok(InferenceChunk::Text { .. }))));

    let r = runtime.clone();
    let observed = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::spawn(async move {
            let health = r.health().await.expect("health");
            r.metrics().await.expect("metrics");
            r.cancel_job(&"job-1".into()).await.expect("cancel");
            health
        }),
    )
    .await;
    let health = observed.expect("health, metrics and cancel must not wait for the run").expect("task");
    assert_eq!((health.state, health.resident_models), (RuntimeState::Ready, 1));
    let end = tokio::time::timeout(Duration::from_secs(5), stream.recv()).await.expect("the stream ends");
    assert!(matches!(end, Some(Err(cfa4_ai_runtime_api::RuntimeError::Cancelled))), "{end:?}");

    // the connection is usable again
    runtime.submit(text_request("hello"), CancellationToken::new()).await.expect("submit after cancel");
    runtime.shutdown().await.expect("shutdown");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&model);
}

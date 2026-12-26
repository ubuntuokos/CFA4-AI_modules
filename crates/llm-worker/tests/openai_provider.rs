//! The vLLM and SGLang providers over a scripted OpenAI-compatible fake engine process
//! (CFA4-MODEL-RUNTIME-MANAGER-001 MR-07, AC-07): start → load → submit → stream → cancel → unload
//! → shutdown, through the real host client and the real child process case. The fake engine is
//! this test binary itself, started through a small shell wrapper that sets `MRM_FAKE_OPENAI=1`
//! (the provider clears the environment).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cfa4_ai_runtime_api::{
    BackendKind, DevicePreference, InferenceChunk, InferenceInput, InferenceOptions, InferenceOutput, InferenceRequest, InferenceTask, ModelState,
    ResourcePolicy, RuntimeConfig, RuntimeError, RuntimeProviderFactory, RuntimeState,
};
use cfa4_llm_worker::openai::{CANCEL_STOP_TIMEOUT, OpenAiConfig, OpenAiEngine, SGLANG_PROVIDER_ID, SglangFactory, VLLM_PROVIDER_ID, VllmFactory};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

fn read_request(conn: &mut dyn Stream) -> Option<(String, String, String)> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 1024];
    let end = loop {
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        match conn.read(&mut buf) {
            Ok(0) | Err(_) => return None,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
        }
    };
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default().to_owned();
    let mut content_length = 0usize;
    let mut authorization = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            if k == "content-length" {
                content_length = v.parse().unwrap_or(0);
            } else if k == "authorization" {
                authorization = v.to_owned();
            }
        }
    }
    let mut body = raw[end + 4..].to_vec();
    while body.len() < content_length {
        match conn.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&buf[..n]),
        }
    }
    body.truncate(content_length);
    Some((request_line, authorization, String::from_utf8_lossy(&body).into_owned()))
}

/// The scripted OpenAI-compatible engine: `/health` and `/v1/chat/completions` (stream and
/// non-stream). A prompt that starts with `slow` streams chunks until the client goes away.
fn fake_engine() {
    let args: Vec<String> = std::env::var("MRM_FAKE_OPENAI_ARGS").unwrap_or_default().split_whitespace().map(str::to_owned).collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let key = arg("--api-key").unwrap_or_default();
    let expect = format!("Bearer {key}");
    let handle = move |conn: &mut dyn Stream, key: &str| {
        let Some((request_line, authorization, body)) = read_request(conn) else { return };
        if key.is_empty() || authorization != expect {
            let resp = r#"{"error":{"message":"bad api key"}}"#;
            let _ = write!(conn, "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}", resp.len());
            return;
        }
        if request_line.starts_with("GET /health") {
            let _ = write!(conn, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            return;
        }
        let request: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        if request["model"] != json!("cfa4") {
            let resp = r#"{"error":{"message":"unknown model"}}"#;
            let _ = write!(conn, "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}", resp.len());
            return;
        }
        let prompt = request["messages"].as_array().and_then(|m| m.last()).and_then(|m| m["content"].as_str()).unwrap_or_default().to_owned();
        if prompt.starts_with("fail") {
            let resp = r#"{"error":{"message":"synthetic engine failure"}}"#;
            let _ = write!(conn, "HTTP/1.1 500 Internal Server Error\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}", resp.len());
            return;
        }
        let stream = request["stream"].as_bool().unwrap_or(false);
        let answer = format!("echo: {prompt}");
        if prompt.starts_with("slow") {
            // A generation that keeps sending: it ends when the client's connection goes away.
            let content_type = if stream { "text/event-stream" } else { "application/json" };
            let _ = write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n");
            if stream {
                let first = json!({"choices":[{"delta":{"content":"x"},"finish_reason":null}]});
                let _ = write!(conn, "data: {first}\n\n");
            }
            let _ = conn.flush();
            for _ in 0..500 {
                std::thread::sleep(Duration::from_millis(20));
                let piece = if stream { json!({"choices":[{"delta":{"content":"y"},"finish_reason":null}]}).to_string() + "\n" } else { " \n".to_owned() };
                if write!(conn, "{piece}").is_err() || conn.flush().is_err() {
                    return;
                }
            }
            return;
        }
        if stream {
            let _ = write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n");
            let (head, tail) = answer.split_at(answer.len() / 2);
            for piece in [head, tail] {
                let chunk = json!({"choices":[{"delta":{"content":piece},"finish_reason":null}]});
                let _ = write!(conn, "data: {chunk}\n\n");
            }
            let done = json!({"choices":[{"delta":{},"finish_reason":"stop"}]});
            let _ = write!(conn, "data: {done}\n\n");
            let usage = json!({"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":2}});
            let _ = write!(conn, "data: {usage}\n\ndata: [DONE]\n\n");
            let _ = conn.flush();
            return;
        }
        let resp = json!({"choices":[{"message":{"content":answer},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2}});
        let text = resp.to_string();
        let _ = write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
        let _ = conn.flush();
    };
    if let Some(socket) = arg("--uds") {
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).expect("bind uds");
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { break };
            handle(&mut conn, &key);
        }
        return;
    }
    if let Some(port) = arg("--port").and_then(|p| p.parse::<u16>().ok()) {
        let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind tcp");
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { break };
            handle(&mut conn, &key);
        }
    }
}

#[test]
fn fake_engine_entry() {
    if std::env::var_os("MRM_FAKE_OPENAI").is_some() {
        fake_engine();
    }
}

fn private_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cfa4-mrm07-{name}-{}-{:x}", std::process::id(), {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
    }));
    std::fs::create_dir_all(&dir).expect("dir");
    dir
}

/// A wrapper that starts this test binary as the fake engine; it keeps the arguments it gets.
fn fake_engine_script(dir: &Path) -> PathBuf {
    let exe = std::env::current_exe().expect("current exe");
    let script = dir.join("fake-engine.sh");
    std::fs::write(
        &script,
        format!("#!/bin/sh\nMRM_FAKE_OPENAI=1 MRM_FAKE_OPENAI_ARGS=\"$*\" exec '{}' --exact fake_engine_entry --nocapture\n", exe.display()),
    )
    .expect("script");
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

fn text_request(job: &str, prompt: &str) -> InferenceRequest {
    InferenceRequest {
        job_id: job.into(),
        model_id: "unused".into(),
        task: InferenceTask::ChatCompletion,
        input: InferenceInput::Text { prompt: prompt.into() },
        options: InferenceOptions {
            max_output_tokens: Some(16),
            temperature: Some(0.0),
            top_p: None,
            seed: Some(7),
            stop_sequences: Vec::new(),
            stream: false,
            structured_output_schema: None,
        },
        device_preference: DevicePreference::Auto,
        resource_policy: ResourcePolicy::Interactive,
        deadline_ms: Some(30_000),
        trace_id: "t-1".into(),
    }
}

async fn lifecycle(factory: Box<dyn RuntimeProviderFactory>, expected_id: &str, dir: &Path) {
    let _ = dir;
    let model = private_dir("model");
    assert_eq!(factory.provider_id(), expected_id);
    let probe = factory.probe().await.expect("probe");
    assert!(probe.available && probe.incompatibilities.is_empty(), "{probe:?}");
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
    assert_eq!(status.manifest.runtime_compatibility, vec![expected_id.to_owned()]);
    assert_eq!(runtime.health().await.expect("health").resident_models, 1);

    let response = runtime.submit(text_request("job-1", "hello"), CancellationToken::new()).await.expect("submit");
    assert_eq!(response.output, InferenceOutput::Text { content: "echo: hello".into() });
    assert_eq!(response.device_used.as_deref(), Some("cpu0"));
    let usage = response.usage.expect("usage");
    assert_eq!((usage.input_tokens, usage.output_tokens), (Some(3), Some(2)));

    // a stream: answer pieces, then exactly one Final
    let mut stream = runtime.submit_stream(text_request("job-2", "hi"), CancellationToken::new()).await.expect("stream");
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
    assert_eq!(pieces, "echo: hi");
    assert!(final_seen, "a stream ends with exactly one Final");

    // an engine error is a typed error
    let error = runtime.submit(text_request("job-3", "fail"), CancellationToken::new()).await.expect_err("failure");
    assert!(matches!(error, RuntimeError::EngineCrashed(_)), "{error:?}");

    // a cancelled token stops the job within the stated timeout (AC-07)
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        token.cancel();
    });
    let started = Instant::now();
    let error = runtime.submit(text_request("job-4", "slow please"), cancel).await.expect_err("cancelled");
    assert_eq!(error, RuntimeError::Cancelled);
    assert!(started.elapsed() < CANCEL_STOP_TIMEOUT + Duration::from_secs(1), "stopped in {:?}", started.elapsed());

    let metrics = runtime.metrics().await.expect("metrics");
    assert_eq!(metrics.restarts, 0);
    assert!(metrics.model_load_ms.is_some(), "the load time is measured");

    runtime.unload_model(&model_id).await.expect("unload");
    assert_eq!(runtime.health().await.expect("health").resident_models, 0);
    assert!(matches!(runtime.submit(text_request("job-5", "x"), CancellationToken::new()).await, Err(RuntimeError::ModelIntegrity(_))));

    runtime.shutdown().await.expect("shutdown");
    assert_eq!(runtime.health().await.expect("health").state, RuntimeState::Stopped);
    let _ = std::fs::remove_dir_all(&model);
}

#[tokio::test]
async fn the_vllm_provider_drives_its_engine_over_a_unix_socket() {
    let dir = private_dir("vllm");
    let script = fake_engine_script(&dir);
    let config = OpenAiConfig::new(OpenAiEngine::Vllm, &script, &dir);
    lifecycle(Box::new(VllmFactory::new(config)), VLLM_PROVIDER_ID, &dir).await;
    assert_eq!(VLLM_PROVIDER_ID, "llm-vllm");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_sglang_provider_drives_its_engine_over_loopback() {
    let dir = private_dir("sglang");
    let script = fake_engine_script(&dir);
    let config = OpenAiConfig::new(OpenAiEngine::Sglang, &script, &dir);
    lifecycle(Box::new(SglangFactory::new(config)), SGLANG_PROVIDER_ID, &dir).await;
    assert_eq!(SGLANG_PROVIDER_ID, "llm-sglang");
    let _ = std::fs::remove_dir_all(&dir);
}

/// AC-07: `cancel_job` stops a job that is running, through the existing trait.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_job_stops_a_running_job_within_the_stated_timeout() {
    let dir = private_dir("cancel");
    let model = private_dir("cancel-model");
    let script = fake_engine_script(&dir);
    let config = OpenAiConfig::new(OpenAiEngine::Vllm, &script, &dir);
    let runtime: Arc<dyn cfa4_ai_runtime_api::InferenceRuntime> = VllmFactory::new(config).create(runtime_config()).await.expect("create").into();
    runtime.start(runtime_config()).await.expect("start");
    let model_id = model.to_string_lossy().into_owned();
    runtime.load_model(&model_id, Some("cpu0".into()), CancellationToken::new()).await.expect("load");

    let job = "job-cancel".to_owned();
    let runner = runtime.clone();
    let job2 = job.clone();
    let handle = tokio::spawn(async move { runner.submit(text_request("job-cancel", "slow please"), CancellationToken::new()).await });
    tokio::time::sleep(Duration::from_millis(250)).await;
    let started = Instant::now();
    runtime.cancel_job(&job2).await.expect("cancel_job");
    let error = handle.await.expect("join").expect_err("cancelled job");
    assert_eq!(error, RuntimeError::Cancelled);
    assert!(started.elapsed() < CANCEL_STOP_TIMEOUT + Duration::from_secs(1), "stopped in {:?}", started.elapsed());

    runtime.shutdown().await.expect("shutdown");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&model);
}

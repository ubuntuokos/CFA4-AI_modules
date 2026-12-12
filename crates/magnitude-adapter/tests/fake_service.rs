//! F4 inference path against a FAKE service (a python script speaking the managed-launch
//! protocol and an OpenAI-shaped `/v1/chat/completions`). This proves the adapter's request
//! mapping, streaming, cancellation, deadline and error handling. It does NOT prove anything
//! about the real engine or a real model (Blocked: no local GGUF).

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};

use cfa4_ai_runtime_api::*;
use cfa4_magnitude_adapter::*;
use tokio_util::sync::CancellationToken;

const FAKE_PY: &str = r#"
import json, sys, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
bind, iid = sys.argv[1], sys.argv[2]
host, port = bind.rsplit(":", 1)
import os
TOKEN = os.environ["MAGNITUDE_ICN_AUTH_TOKEN"]
class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def send_json(self, code, obj):
        b = json.dumps(obj).encode()
        self.send_response(code); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b))); self.send_header("Connection", "close"); self.end_headers()
        self.wfile.write(b)
    def do_GET(self):
        self.send_json(200, {"status": "ok"})
    def do_POST(self):
        if self.headers.get("Authorization") != "Bearer " + TOKEN:
            return self.send_json(401, {"error": "token"})
        n = int(self.headers.get("Content-Length", "0"))
        req = json.loads(self.rfile.read(n))
        text = req["messages"][0]["content"]
        if req["model"] == "missing":
            return self.send_json(404, {"error": "no such model"})
        if not req.get("stream"):
            if text == "slow":
                time.sleep(30)
            return self.send_json(200, {"choices": [{"message": {"role": "assistant", "content": "echo:" + text}, "finish_reason": "stop"}],
                                        "usage": {"prompt_tokens": 2, "completion_tokens": 3}})
        self.send_response(200); self.send_header("Content-Type", "text/event-stream")
        self.send_header("Transfer-Encoding", "chunked"); self.send_header("Connection", "close"); self.end_headers()
        def chunk(s):
            b = s.encode(); self.wfile.write(b"%x\r\n" % len(b) + b + b"\r\n"); self.wfile.flush()
        def ev(o): chunk("data: " + (o if isinstance(o, str) else json.dumps(o)) + "\n\n")
        if text == "slow":
            while True:
                ev({"choices": [{"delta": {"content": "x"}}]}); time.sleep(0.1)
        for t in ["a", "b", "c"]:
            ev({"choices": [{"delta": {"content": t}}]}); time.sleep(0.02)
        if text != "nostop":
            ev({"choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 2, "completion_tokens": 3}})
        ev("[DONE]"); self.wfile.write(b"0\r\n\r\n"); self.wfile.flush()
srv = ThreadingHTTPServer((host, int(port)), H)
threading.Thread(target=srv.serve_forever, daemon=True).start()
print('MAGNITUDE_ICN_READY ' + json.dumps({"type": "icn_ready", "protocolVersion": 1, "origin": "http://" + bind, "instanceId": iid, "pid": os.getpid(), "apiVersion": 2, "nativeBuild": "fake"}), flush=True)
sys.stdin.read()
"#;

fn setup(tag: &str) -> MagnitudeInstall {
    let d = std::env::temp_dir().join(format!("cfa4-fake-svc-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("bin")).unwrap();
    fs::write(d.join("fake.py"), FAKE_PY).unwrap();
    let bin = d.join("bin/magnitude-inference");
    fs::write(&bin, format!("#!/bin/sh\nexec /usr/bin/python3 -I {} \"$3\" \"$5\"\n", d.join("fake.py").display())).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(d.join("installation.json"), r#"{"schemaVersion":1,"nativeBuild":"fake"}"#).unwrap();
    MagnitudeInstall { installation: d.join("installation.json"), data_dir: d.join("data"), upstream_revision: "test".into() }
}

fn config() -> RuntimeConfig {
    RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cpu],
        default_device: None,
        max_parallel_jobs: 2,
        max_resident_models: 1,
        memory_reserve_percent: 10,
        allow_cpu_fallback: true,
        local_only: true,
        startup_timeout: Duration::from_secs(10),
        shutdown_timeout: Duration::from_secs(5),
    }
}

fn request(job: &str, model: &str, text: &str, deadline_ms: Option<u64>) -> InferenceRequest {
    InferenceRequest {
        job_id: job.into(),
        model_id: model.into(),
        task: InferenceTask::ChatCompletion,
        input: InferenceInput::Text { prompt: text.into() },
        options: InferenceOptions {
            max_output_tokens: Some(8),
            temperature: None,
            top_p: None,
            seed: None,
            stop_sequences: vec![],
            stream: false,
            structured_output_schema: None,
        },
        device_preference: DevicePreference::Auto,
        resource_policy: ResourcePolicy::Interactive,
        deadline_ms,
        trace_id: "t".into(),
    }
}

async fn started(tag: &str) -> MagnitudeRuntime {
    let rt = MagnitudeRuntime::new(setup(tag));
    rt.start(config()).await.expect("fake service starts");
    rt
}

#[tokio::test]
async fn submit_returns_text_usage_and_maps_errors() {
    let rt = started("submit").await;
    let r = rt.submit(request("j1", "m", "hi", None), CancellationToken::new()).await.unwrap();
    assert!(matches!(&r.output, InferenceOutput::Text { content } if content == "echo:hi"));
    assert_eq!(r.finish_reason, FinishReason::Completed);
    assert_eq!(r.usage.unwrap().output_tokens, Some(3));
    let e = rt.submit(request("j2", "missing", "hi", None), CancellationToken::new()).await.unwrap_err();
    assert!(matches!(e, RuntimeError::ModelIncompatible(_)), "{e:?}");
    let e = rt.submit(InferenceRequest { task: InferenceTask::Embedding, ..request("j3", "m", "hi", None) }, CancellationToken::new()).await.unwrap_err();
    assert!(matches!(e, RuntimeError::ModelIncompatible(_)));
    rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn stream_ends_with_exactly_one_final_chunk() {
    let rt = started("stream").await;
    let mut rx = rt.submit_stream(request("s1", "m", "hi", None), CancellationToken::new()).await.unwrap();
    let mut text = String::new();
    let mut finals = 0;
    while let Some(c) = rx.recv().await {
        match c.unwrap() {
            InferenceChunk::Text { delta } => text.push_str(&delta),
            InferenceChunk::Final { finish_reason, usage, .. } => {
                finals += 1;
                assert_eq!(finish_reason, FinishReason::Completed);
                assert_eq!(usage.unwrap().input_tokens, Some(2));
            }
            InferenceChunk::Json { .. } => panic!("unexpected json chunk"),
        }
    }
    assert_eq!((text.as_str(), finals), ("abc", 1));
    // A stream that stops without a finish event is an error, never a silent success.
    let mut rx = rt.submit_stream(request("s2", "m", "nostop", None), CancellationToken::new()).await.unwrap();
    let mut last = None;
    while let Some(c) = rx.recv().await {
        last = Some(c);
    }
    assert!(matches!(last, Some(Err(RuntimeError::AdapterIncompatible(_)))));
    rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn cancel_and_deadline_stop_the_job() {
    let rt = started("cancel").await;
    // cancel_job on a stream ends it with a Cancelled final chunk
    let mut rx = rt.submit_stream(request("c1", "m", "slow", None), CancellationToken::new()).await.unwrap();
    assert!(matches!(rx.recv().await, Some(Ok(InferenceChunk::Text { .. }))));
    rt.cancel_job(&"c1".into()).await.unwrap();
    let mut last = None;
    while let Some(c) = rx.recv().await {
        last = Some(c);
    }
    assert!(matches!(last, Some(Ok(InferenceChunk::Final { finish_reason: FinishReason::Cancelled, .. }))), "{last:?}");
    assert!(rt.cancel_job(&"c1".into()).await.is_err(), "a finished job is unknown");
    // the caller's own token cancels a blocking request
    let token = CancellationToken::new();
    let t2 = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        t2.cancel();
    });
    assert!(matches!(rt.submit(request("c2", "m", "slow", None), token).await, Err(RuntimeError::Cancelled)));
    // the deadline stops a slow request
    let started = std::time::Instant::now();
    assert!(matches!(rt.submit(request("c3", "m", "slow", Some(400)), CancellationToken::new()).await, Err(RuntimeError::Timeout)));
    assert!(started.elapsed() < Duration::from_secs(5));
    // a job id cannot run twice at once
    let mut rx = rt.submit_stream(request("dup", "m", "slow", None), CancellationToken::new()).await.unwrap();
    assert!(rt.submit(request("dup", "m", "hi", None), CancellationToken::new()).await.is_err());
    rt.cancel_job(&"dup".into()).await.unwrap();
    while rx.recv().await.is_some() {}
    rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn without_a_running_service_inference_is_unavailable() {
    let rt = MagnitudeRuntime::new(setup("none"));
    assert!(matches!(rt.submit(request("n1", "m", "hi", None), CancellationToken::new()).await, Err(RuntimeError::RuntimeUnavailable)));
    let _: PathBuf = std::env::temp_dir();
}

struct ReadyRegistry;

#[async_trait::async_trait]
impl ModelRegistry for ReadyRegistry {
    async fn register_local(&self, m: ModelManifest) -> Result<ModelId, RuntimeError> {
        Ok(m.id)
    }
    async fn inspect(&self, id: &ModelId) -> Result<ModelStatus, RuntimeError> {
        let manifest = ModelManifest {
            id: id.clone(),
            display_name: id.clone(),
            local_path: "/nonexistent/m.gguf".into(),
            format: "gguf".into(),
            file_size_bytes: 1,
            sha256: None,
            source_uri: None,
            model_license: None,
            accepted_license: true,
            user_installed: true,
            runtime_compatibility: vec![],
            task_capabilities: vec![],
        };
        let state = if id == "m" { ModelState::Ready } else { ModelState::LicensePending };
        Ok(ModelStatus { manifest, state, estimate: None, resident_devices: vec![], last_error: None })
    }
    async fn assess(&self, _: &ModelId, _: Option<DeviceId>) -> Result<ResourceEstimate, RuntimeError> {
        Err(RuntimeError::DeviceUnavailable("none".into()))
    }
    async fn list(&self) -> Result<Vec<ModelStatus>, RuntimeError> {
        Ok(vec![])
    }
    async fn unregister(&self, _: &ModelId) -> Result<(), RuntimeError> {
        Ok(())
    }
}

#[tokio::test]
async fn inference_needs_an_admitted_model_when_a_registry_is_attached() {
    let rt = MagnitudeRuntime::new(setup("gate")).with_registry(std::sync::Arc::new(ReadyRegistry));
    // Not started yet: loading is refused.
    assert!(matches!(rt.load_model(&"m".into(), None, CancellationToken::new()).await, Err(RuntimeError::RuntimeUnavailable)));
    rt.start(config()).await.expect("fake service starts");
    let e = rt.submit(request("g1", "m", "hi", None), CancellationToken::new()).await.unwrap_err();
    assert!(matches!(e, RuntimeError::InvalidRequest(_)), "{e:?}");
    assert!(matches!(rt.load_model(&"other".into(), None, CancellationToken::new()).await, Err(RuntimeError::LicenseRequired(_))));
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(rt.load_model(&"m".into(), None, cancelled).await, Err(RuntimeError::Cancelled)));
    let st = rt.load_model(&"m".into(), None, CancellationToken::new()).await.unwrap();
    assert_eq!(st.state, ModelState::Resident);
    let r = rt.submit(request("g2", "m", "hi", None), CancellationToken::new()).await.unwrap();
    assert!(matches!(&r.output, InferenceOutput::Text { content } if content == "echo:hi"));
    rt.unload_model(&"m".into()).await.unwrap();
    assert!(rt.submit(request("g3", "m", "hi", None), CancellationToken::new()).await.is_err());
    rt.shutdown().await.unwrap();
}

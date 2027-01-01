//! A FAKE Magnitude service for the lifecycle and contract tests (no real engine, no model).
//! It speaks the managed-launch protocol and keeps a "cache": a set in process memory and one
//! file below its `HOME`, so a test can see whether a cache outlives a process or a project.

#![allow(dead_code)]

use std::{fs, os::unix::fs::PermissionsExt, time::Duration};

use cfa4_ai_runtime_api::*;
use cfa4_magnitude_adapter::*;

const FAKE_PY: &str = r#"
import json, os, sys, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
bind, iid = sys.argv[1], sys.argv[2]
host, port = bind.rsplit(":", 1)
TOKEN = os.environ["MAGNITUDE_ICN_AUTH_TOKEN"]
HOME = os.environ["HOME"]
MEM = set()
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
        req = json.loads(self.rfile.read(int(self.headers.get("Content-Length", "0"))))
        text = req["messages"][0]["content"]
        if text.startswith("remember:"):
            key = text[9:]
            MEM.add(key)
            os.makedirs(HOME + "/cache", exist_ok=True)
            open(HOME + "/cache/" + key, "w").write("x")
            out = "ok"
        elif text.startswith("recall:"):
            key = text[7:]
            out = json.dumps({"pid": os.getpid(), "home": HOME, "mem": key in MEM, "disk": os.path.exists(HOME + "/cache/" + key)})
        elif text == "slow":
            import time; time.sleep(30); out = "late"
        else:
            out = "echo:" + text
        self.send_json(200, {"choices": [{"message": {"role": "assistant", "content": out}, "finish_reason": "stop"}],
                             "usage": {"prompt_tokens": 1, "completion_tokens": 1}})
srv = ThreadingHTTPServer((host, int(port)), H)
threading.Thread(target=srv.serve_forever, daemon=True).start()
print('MAGNITUDE_ICN_READY ' + json.dumps({"type": "icn_ready", "protocolVersion": 1, "origin": "http://" + bind, "instanceId": iid, "pid": os.getpid(), "apiVersion": 2, "nativeBuild": "fake"}), flush=True)
sys.stdin.read()
"#;

pub fn setup(tag: &str) -> MagnitudeInstall {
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

pub fn config() -> RuntimeConfig {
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

pub fn request(job: &str, model: &str, text: &str) -> InferenceRequest {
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
        deadline_ms: None,
        trace_id: "t".into(),
    }
}

/// A registry that calls every model `m*` ready; the state of the others is `other`.
pub struct StubRegistry {
    pub other: ModelState,
}

#[async_trait::async_trait]
impl ModelRegistry for StubRegistry {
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
        let state = if id.starts_with('m') { ModelState::Ready } else { self.other.clone() };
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

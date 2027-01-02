//! The service over real loopback sockets with the scripted mock runtime, plus the binary itself.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    process::Command,
    sync::Arc,
    time::Duration,
};

#[cfg(feature = "magnitude")]
use std::process::Stdio;

use cfa4_ai_model_registry::LocalModelRegistry;
use cfa4_ai_runtime_api::{
    mock::{MockRuntime, StreamScript},
    *,
};
use cfa4_ai_service::{
    api::Service,
    server::{self, Handler},
};
use serde_json::{Value, json};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

/// One NVIDIA card at a fixed address; `fail` stands for a computer whose probes all fail.
struct FakeHardware {
    fail: bool,
}

#[async_trait::async_trait]
impl HardwareProvider for FakeHardware {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        if self.fail {
            return Err(HardwareDiscoveryError::ProviderUnavailable { provider: "nvml".into(), reason: "no library".into() });
        }
        let mut card = DeviceProfile::empty("gpu:pci:0000:07:00.0".into(), DeviceKind::Gpu, Vendor::Nvidia, "card".into());
        card.topology.pci_bus_id = Some("0000:07:00.0".into());
        Ok(HardwareProbeResult { devices: vec![card], partial: false, errors: Vec::new() })
    }
}

fn start_server() -> (SocketAddr, tokio::runtime::Runtime) {
    start_with(StreamScript::Complete, false)
}

fn start_scripted(script: StreamScript) -> (SocketAddr, tokio::runtime::Runtime) {
    start_with(script, false)
}

fn start_server_with(no_hardware: bool) -> (SocketAddr, tokio::runtime::Runtime) {
    start_with(StreamScript::Complete, no_hardware)
}

fn start_with(script: StreamScript, no_hardware: bool) -> (SocketAddr, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let svc = Arc::new(Service {
        runtime: Arc::new(MockRuntime::new(script)),
        registry: Arc::new(LocalModelRegistry::new()),
        accept_license: Arc::new(|id: &str| if id == "m" { Ok(()) } else { Err(RuntimeError::InvalidRequest("unknown model".into())) }),
        hardware: Arc::new(FakeHardware { fail: no_hardware }),
        rt: rt.handle().clone(),
        jobs: Default::default(),
        onnx: Default::default(),
        recon: Arc::new(cfa4_ai_service::recon_jobs::ReconJobs::new(
            None,
            std::path::PathBuf::from("/nonexistent"),
            std::sync::Arc::new(tokio::sync::Semaphore::new(1)),
            std::path::PathBuf::from("/nonexistent"),
        )),
    });
    let handler: Arc<Handler> = Arc::new(move |r| svc.handle(&r));
    let listener = server::bind_loopback(0).unwrap();
    let addr = listener.local_addr().unwrap();
    assert!(addr.ip().is_loopback());
    std::thread::spawn(move || server::serve(&listener, TOKEN, &handler));
    (addr, rt)
}

fn raw(addr: SocketAddr, request: &[u8]) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(request).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (status, text.split("\r\n\r\n").nth(1).unwrap_or("").to_owned())
}

fn call(addr: SocketAddr, method: &str, path: &str, token: Option<&str>, body: &str) -> (u16, Value) {
    let auth = token.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    let req = format!("{method} {path} HTTP/1.1\r\nHost: x\r\n{auth}Content-Length: {}\r\n\r\n{body}", body.len());
    let (s, b) = raw(addr, req.as_bytes());
    (s, serde_json::from_str(&b).unwrap_or(Value::Null))
}

fn config() -> Value {
    serde_json::to_value(RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cpu],
        default_device: None,
        max_parallel_jobs: 1,
        max_resident_models: 1,
        memory_reserve_percent: 10,
        allow_cpu_fallback: true,
        local_only: true,
        startup_timeout: Duration::from_secs(1),
        shutdown_timeout: Duration::from_secs(1),
    })
    .unwrap()
}

#[test]
fn health_is_open_everything_else_needs_the_token() {
    let (a, _rt) = start_server();
    assert_eq!(call(a, "GET", "/health", None, "").0, 200);
    for p in ["/v1/status", "/v1/models", "/v1/devices"] {
        assert_eq!(call(a, "GET", p, None, "").0, 401, "{p}");
        assert_eq!(call(a, "GET", p, Some("0123456789abcdef0123456789abcdeX"), "").0, 401, "{p}");
        assert_eq!(call(a, "GET", p, Some("short"), "").0, 401, "{p}");
    }
    assert_eq!(call(a, "POST", "/v1/infer", None, "{}").0, 401);
}

#[test]
fn unknown_routes_methods_and_the_licence_route() {
    let (a, _rt) = start_server();
    assert_eq!(call(a, "GET", "/nope", Some(TOKEN), "").0, 404);
    assert_eq!(call(a, "DELETE", "/v1/models", Some(TOKEN), "").0, 405);
    // Licence acceptance needs the token like every route, and a known model.
    assert_eq!(call(a, "POST", "/v1/models/accept-license", None, r#"{"model_id":"m"}"#).0, 401);
    assert_eq!(call(a, "POST", "/v1/models/accept-license", Some(TOKEN), r#"{"model_id":"m"}"#).0, 200);
    assert_eq!(call(a, "POST", "/v1/models/accept-license", Some(TOKEN), r#"{"model_id":"x"}"#).0, 400);
    assert_eq!(call(a, "GET", "/v1/models/accept-license", Some(TOKEN), "").0, 405);
    assert_eq!(call(a, "POST", "/v1/models/acceptLicense", Some(TOKEN), "{}").0, 404);
}

#[test]
fn hostile_requests_are_refused_without_dying() {
    let (a, _rt) = start_server();
    assert_eq!(raw(a, b"garbage\r\n\r\n").0, 400);
    assert_eq!(raw(a, b"GET /health FTP/9\r\n\r\n").0, 400);
    assert_eq!(raw(a, b"POST /v1/infer HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n").0, 501);
    assert_eq!(raw(a, b"POST /v1/infer HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n").0, 413);
    assert_eq!(raw(a, b"POST /v1/infer HTTP/1.1\r\nContent-Length: abc\r\n\r\n").0, 400);
    let big = format!("GET /health HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(20_000));
    assert_eq!(raw(a, big.as_bytes()).0, 431);
    assert_eq!(call(a, "POST", "/v1/infer", Some(TOKEN), "{not json").0, 400);
    assert_eq!(raw(a, b"GET /health HTTP/1.1\r\n\r\n").0, 200, "still serving");
}

#[test]
fn runtime_lifecycle_and_inference_round_trip() {
    let (a, _rt) = start_server();
    assert_eq!(call(a, "GET", "/v1/status", Some(TOKEN), "").0, 200);
    let (s, b) = call(a, "POST", "/v1/runtime/start", Some(TOKEN), &config().to_string());
    assert_eq!(s, 200, "{b}");
    assert_eq!(call(a, "GET", "/v1/devices", Some(TOKEN), "").0, 200);
    let req = InferenceRequest {
        job_id: "j1".into(),
        model_id: "m".into(),
        task: InferenceTask::TextGeneration,
        input: InferenceInput::Text { prompt: "hi".into() },
        options: InferenceOptions {
            max_output_tokens: None,
            temperature: None,
            top_p: None,
            seed: None,
            stop_sequences: vec![],
            stream: false,
            structured_output_schema: None,
        },
        device_preference: DevicePreference::Auto,
        resource_policy: ResourcePolicy::Balanced,
        deadline_ms: None,
        trace_id: "t".into(),
    };
    let (s, b) = call(a, "POST", "/v1/infer", Some(TOKEN), &serde_json::to_string(&req).unwrap());
    assert!(s == 200 || s == 400, "{s} {b}");
    let (s, b) = call(a, "POST", "/v1/infer", Some(TOKEN), &json!({"job_id": 1}).to_string());
    assert_eq!(s, 400, "{b}");
    assert_eq!(call(a, "POST", "/v1/runtime/stop", Some(TOKEN), "").0, 200);
}

fn text_request(job: &str) -> String {
    json!({
        "job_id": job, "model_id": "m", "task": InferenceTask::TextGeneration,
        "input": InferenceInput::Text { prompt: "hi".into() },
        "options": {"max_output_tokens": null, "temperature": null, "top_p": null, "seed": null,
                    "stop_sequences": [], "stream": true, "structured_output_schema": null},
        "device_preference": DevicePreference::Auto, "resource_policy": ResourcePolicy::Balanced,
        "deadline_ms": null, "trace_id": "t"
    })
    .to_string()
}

/// Polls until the job is done, returning every chunk and the final reply.
fn drain(a: SocketAddr, job: &str) -> (Vec<Value>, Value) {
    let mut chunks = Vec::new();
    for _ in 0..500 {
        let body = json!({"job_id": job, "after": chunks.len()}).to_string();
        let (s, b) = call(a, "POST", "/v1/infer/poll", Some(TOKEN), &body);
        assert_eq!(s, 200, "{b}");
        chunks.extend(b["chunks"].as_array().unwrap().iter().cloned());
        if b["done"] == json!(true) {
            return (chunks, b);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the job never finished");
}

#[test]
fn a_streamed_job_is_read_in_parts_and_forgotten_when_done() {
    for (script, chunks_expected, error) in
        [(StreamScript::Complete, 3, None), (StreamScript::Fail, 1, Some("engine_crashed")), (StreamScript::SilentEnd, 2, Some("engine_crashed"))]
    {
        let (a, _rt) = start_scripted(script);
        let (s, b) = call(a, "POST", "/v1/infer/start", Some(TOKEN), &text_request("j1"));
        assert_eq!(s, 200, "{b}");
        assert_eq!(b["job_id"], "j1");
        let (chunks, last) = drain(a, "j1");
        assert_eq!(chunks.len(), chunks_expected, "{chunks:?}");
        assert_eq!(last["error"]["kind"].as_str(), error, "{last}");
        assert_eq!(call(a, "POST", "/v1/infer/poll", Some(TOKEN), r#"{"job_id":"j1"}"#).0, 400);
    }
}

#[test]
fn job_routes_need_the_token_and_a_known_job() {
    let (a, _rt) = start_server();
    for p in ["/v1/infer/start", "/v1/infer/poll"] {
        assert_eq!(call(a, "POST", p, None, "{}").0, 401, "{p}");
        assert_eq!(call(a, "POST", p, Some(TOKEN), "{}").0, 400, "{p}");
        assert_eq!(call(a, "GET", p, Some(TOKEN), "").0, 405, "{p}");
    }
    assert_eq!(call(a, "POST", "/v1/infer/poll", Some(TOKEN), r#"{"job_id":"none","after":7}"#).0, 400);
    assert_eq!(call(a, "POST", "/v1/infer/start", Some(TOKEN), &text_request("")).0, 400);
}

// Starts the default provider, Magnitude, with `--installation`: needs the `magnitude` feature.
#[cfg(feature = "magnitude")]
#[test]
fn the_binary_needs_a_strong_token_listens_on_loopback_and_stops_with_stdin() {
    let exe = env!("CARGO_BIN_EXE_cfa4-ai-service");
    let no_token =
        Command::new(exe).env_remove("CFA4_AI_SERVICE_TOKEN").args(["--installation", "/x", "--data-dir", "/y", "--revision", "r"]).output().unwrap();
    assert_eq!(no_token.status.code(), Some(2));
    let weak = Command::new(exe).env("CFA4_AI_SERVICE_TOKEN", "short").args(["--installation", "/x", "--data-dir", "/y", "--revision", "r"]).output().unwrap();
    assert_eq!(weak.status.code(), Some(2));
    let mut child = Command::new(exe)
        .env("CFA4_AI_SERVICE_TOKEN", TOKEN)
        .args(["--installation", "/nonexistent/installation.json", "--data-dir", "/tmp/cfa4-ai-service-test", "--revision", "r"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut out = child.stdout.take().unwrap();
    let mut buf = [0u8; 1];
    while out.read(&mut buf).unwrap_or(0) == 1 && buf[0] != b'\n' {
        line.push(buf[0] as char);
    }
    let v: Value = serde_json::from_str(line.strip_prefix("CFA4_AI_SERVICE_READY ").unwrap()).unwrap();
    let addr = SocketAddr::from(([127, 0, 0, 1], u16::try_from(v["port"].as_u64().unwrap()).unwrap()));
    assert_eq!(call(addr, "GET", "/health", None, "").0, 200);
    let (s, b) = call(addr, "GET", "/v1/status", Some(TOKEN), "");
    assert_eq!(s, 200);
    assert_ne!(b["state"], Value::Null);
    drop(child.stdin.take());
    assert!(child.wait().is_ok());
}

/// AC-10: the request reader answers every hostile byte string with `Ok` or `Err`, never a panic,
/// and the limits hold (the same function the `ai_service_request` fuzz target drives).
#[test]
fn the_request_reader_survives_hostile_bytes_and_keeps_its_limits() {
    let read = |bytes: &[u8]| server::read_request(bytes, TOKEN);
    let ok = read(format!("GET /v1/status HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 2\r\n\r\n{{}}").as_bytes()).unwrap();
    assert!(ok.authorised && ok.body == b"{}");
    assert!(!read(b"GET /v1/status HTTP/1.1\r\nAuthorization: Bearer wrong\r\n\r\n").unwrap().authorised);
    for bad in [
        &b""[..],
        b"\r\n\r\n",
        b"GET\r\n\r\n",
        b"GET x HTTP/1.1\r\n\r\n",
        b"GET /x FTP/1.0\r\n\r\n",
        b"GET /x HTTP/1.1\r\nno-colon\r\n\r\n",
        b"GET /x HTTP/1.1\r\nContent-Length: -1\r\n\r\n",
        b"GET /x HTTP/1.1\r\nContent-Length: 99999999999999999999\r\n\r\n",
        b"POST /x HTTP/1.1\r\nContent-Length: 10\r\n\r\nshort",
        b"POST /x HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
        b"\xff\xfe\x00\x80 /x HTTP/1.1\r\n\r\n",
    ] {
        assert!(read(bad).is_err(), "{bad:?}");
    }
    let too_big = format!("POST /x HTTP/1.1\r\nContent-Length: {}\r\n\r\n", server::MAX_BODY_BYTES + 1);
    assert_eq!(read(too_big.as_bytes()).unwrap_err().0, 413);
    let long_header = format!("GET /x HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(server::MAX_HEADER_BYTES));
    assert_eq!(read(long_header.as_bytes()).unwrap_err().0, 431);
}

#[test]
fn the_local_model_provider_needs_no_magnitude_but_needs_its_engine() {
    let out = Command::new(env!("CARGO_BIN_EXE_cfa4-ai-service"))
        .env("CFA4_AI_SERVICE_TOKEN", TOKEN)
        .args(["--data-dir", "/tmp/cfa4-ai-service-test", "--llm-worker", "/nonexistent/worker", "--llama-server", "/nonexistent/llama-server"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("the local language model is not installed"), "{err}");
}

#[test]
fn hardware_report_applies_the_editor_card_switches() {
    let (a, _rt) = start_server();
    assert_eq!(call(a, "GET", "/v1/hardware", None, "").0, 401);
    let role = |method: &str, body: &str| {
        let (status, v) = call(a, method, "/v1/hardware", Some(TOKEN), body);
        assert_eq!(status, 200, "{v}");
        v["devices"][0]["role"].clone()
    };
    let auto = role("GET", "");
    let off = role("POST", r#"{"cards":{"0000:07:00.0/10de:24b0":false}}"#);
    let on = role("POST", r#"{"cards":{"00000000:07:00.0":true}}"#);
    assert!(auto != off && auto != on && off != on, "{auto} {off} {on}");
    // Nothing is stored, and a card that is not named stays as it was.
    assert_eq!(role("POST", r#"{"cards":{"0000:08:00.0":false}}"#), auto);
    assert_eq!(role("GET", ""), auto);
    // A key that names no card is refused, not silently dropped.
    assert_eq!(call(a, "POST", "/v1/hardware", Some(TOKEN), r#"{"cards":{"A4000":false}}"#).0, 400);
}

#[test]
fn a_failed_hardware_probe_is_an_error_not_a_supported_card() {
    let (a, _rt) = start_server_with(true);
    let (status, v) = call(a, "GET", "/v1/hardware", Some(TOKEN), "");
    assert!(status >= 400 && v["error"]["message"].is_string(), "{status} {v}");
}

#[test]
fn the_runtime_views_need_the_database_and_say_so() {
    let (addr, _rt) = start_server();
    for (method, path, body) in
        [("GET", "/v1/overview", ""), ("POST", "/v1/cache/delete", r#"{"key":"x"}"#), ("POST", "/v1/cache/limit", r#"{"limit_bytes":0}"#)]
    {
        let (status, reply) = call(addr, method, path, Some(TOKEN), body);
        assert_eq!((status, reply["error"]["kind"].as_str()), (503, Some("startup_failed")), "{path}: {reply}");
    }
    assert_eq!(call(addr, "POST", "/v1/overview", Some(TOKEN), "").0, 405);
    assert_eq!(call(addr, "GET", "/v1/overview", None, "").0, 401);
}

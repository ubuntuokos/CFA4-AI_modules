//! CFA4-MAGNITUDE-RUNTIME-ADOPTION-001 AC-13 (optionality and rollback), plan 10.1: the service
//! works without Magnitude, never falls back silently to another provider, and a removed or missing
//! installation leaves the service itself intact. The tests use the real `cfa4-ai-service` binary and
//! nothing that needs a model, a GPU or the network.

// The harness below serves only the tests that start the service with Magnitude.
#![cfg_attr(not(feature = "magnitude"), allow(dead_code, unused_imports))]

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    process::{Child, Command, Stdio},
    time::Duration,
};

use serde_json::{Value, json};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const EXE: &str = env!("CARGO_BIN_EXE_cfa4-ai-service");

fn base() -> Command {
    let mut c = Command::new(EXE);
    c.env("CFA4_AI_SERVICE_TOKEN", TOKEN).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

/// Starts the service and returns it with the loopback address it announced.
fn spawn(mut cmd: Command) -> (Child, SocketAddr) {
    let mut child = cmd.spawn().unwrap();
    let mut out = child.stdout.take().unwrap();
    let (mut line, mut b) = (String::new(), [0u8; 1]);
    while out.read(&mut b).unwrap_or(0) == 1 && b[0] != b'\n' {
        line.push(b[0] as char);
    }
    let v: Value = serde_json::from_str(line.strip_prefix("CFA4_AI_SERVICE_READY ").unwrap_or("null")).unwrap();
    let port = u16::try_from(v["port"].as_u64().unwrap()).unwrap();
    (child, SocketAddr::from(([127, 0, 0, 1], port)))
}

fn call(addr: SocketAddr, method: &str, path: &str, body: &str) -> (u16, Value) {
    let req = format!("{method} {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (status, serde_json::from_str(text.split("\r\n\r\n").nth(1).unwrap_or("")).unwrap_or(Value::Null))
}

fn stop(mut child: Child) {
    drop(child.stdin.take());
    assert!(child.wait().is_ok());
}

fn start_body() -> String {
    json!({
        "enabled": true, "allowed_backends": ["cpu"], "default_device": null, "max_parallel_jobs": 1, "max_resident_models": 1,
        "memory_reserve_percent": 10, "allow_cpu_fallback": false, "local_only": true,
        "startup_timeout": {"secs": 1, "nanos": 0}, "shutdown_timeout": {"secs": 1, "nanos": 0}
    })
    .to_string()
}

#[test]
fn an_unknown_provider_is_refused_not_replaced() {
    let out = base().args(["--data-dir", "/tmp/cfa4-ac13", "--provider", "nope"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown provider: nope"));
}

#[test]
fn an_explicit_local_model_provider_does_not_fall_back_to_magnitude() {
    // An installation is named, but the user chose the local language model, whose engine is missing:
    // the service stops with the language-model error, it does not start Magnitude instead.
    let out = base()
        .args(["--data-dir", "/tmp/cfa4-ac13", "--provider", "llm-llamacpp", "--installation", "/nonexistent/installation.json", "--revision", "r"])
        .args(["--llm-worker", "/nonexistent/worker", "--llama-server", "/nonexistent/llama-server"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("the local language model is not installed"));
}

#[cfg(feature = "magnitude")]
#[test]
fn the_magnitude_provider_needs_its_own_arguments_and_nothing_replaces_it() {
    let out = base().args(["--data-dir", "/tmp/cfa4-ac13", "--provider", "magnitude"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--installation is required"));
}

#[cfg(not(feature = "magnitude"))]
#[test]
fn a_build_without_the_feature_refuses_magnitude_and_does_not_pick_another_provider() {
    for extra in [vec![], vec!["--installation", "/x/installation.json", "--revision", "r"]] {
        let out = base().args(["--data-dir", "/tmp/cfa4-ac13", "--provider", "magnitude"]).args(extra).output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("no Magnitude provider"), "{err}");
    }
    // The default provider with an installation named is Magnitude too: also refused.
    let out = base().args(["--data-dir", "/tmp/cfa4-ac13", "--installation", "/x/installation.json", "--revision", "r"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

/// Removal without damage: with the installation gone the service still runs and answers, reports
/// that nothing is running, refuses to start the engine with an error (no success, no other engine),
/// and keeps serving its other routes.
#[cfg(feature = "magnitude")]
#[test]
fn a_removed_installation_leaves_the_service_up_and_the_engine_off() {
    let mut cmd = base();
    cmd.args(["--data-dir", "/tmp/cfa4-ac13", "--installation", "/nonexistent/installation.json", "--revision", "r"]);
    let (child, addr) = spawn(cmd);
    assert_eq!(call(addr, "GET", "/health", "").0, 200);
    let (s, status) = call(addr, "GET", "/v1/status", "");
    assert_eq!(s, 200);
    assert!(status["state"].is_string() || status["state"].is_object(), "{status}");
    let (s, v) = call(addr, "POST", "/v1/runtime/start", &start_body());
    assert!(s >= 400, "start must not succeed without an engine: {s} {v}");
    assert!(v["error"]["kind"].is_string(), "{v}");
    // Still no engine afterwards, and the other routes keep working (404/405 would mean a broken service).
    let (s, after) = call(addr, "GET", "/v1/status", "");
    assert_eq!(s, 200);
    assert_ne!(after["state"], "ready", "{after}");
    assert_eq!(call(addr, "GET", "/v1/models", "").0, 200);
    let hardware = call(addr, "GET", "/v1/hardware", "").0;
    assert!(hardware == 200 || hardware == 503 || hardware == 500, "hardware route must answer, not vanish: {hardware}");
    // Loading a model on the engine-less runtime is an error (4xx/5xx), never a success.
    assert!(call(addr, "POST", "/v1/models/load", r#"{"model_id":"m"}"#).0 >= 400);
    stop(child);
}

#[test]
fn amperite_needs_its_local_build_and_is_never_replaced() {
    let out = base().args(["--data-dir", "/tmp/cfa4-sz4d", "--provider", "amperite"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--amperite is required"));
}

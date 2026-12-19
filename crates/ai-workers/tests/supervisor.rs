//! Supervisor tests against scripted shell workers (no model, no network).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cfa4_ai_workers::*;
use serde_json::json;

const READY: &str = r#"printf '{"type":"ready","protocol":1}\n'; "#;

fn cmd(script: &str) -> WorkerCommand {
    WorkerCommand { program: "/bin/sh".into(), args: vec!["-c".into(), script.into()], env: vec![] }
}

fn quick() -> Timeouts {
    Timeouts { ready: Duration::from_secs(5), grace: Duration::from_millis(300) }
}

fn req() -> RunRequest {
    RunRequest { job_id: "j1".into(), seed: 7, params: json!({"a": 1}), input: json!({"x": "y"}) }
}

fn start(script: &str) -> Worker {
    Worker::start(&cmd(&format!("{READY}{script}")), quick()).unwrap()
}

fn run(w: &mut Worker) -> Result<RunOutcome, WorkerFailure> {
    w.run(&req(), Duration::from_secs(5), &AtomicBool::new(false), |_| {})
}

#[test]
fn runs_a_job_with_progress_and_takes_a_second_one() {
    let mut w = start(
        r#"while read -r l; do case "$l" in *shutdown*) exit 0;; *) printf '{"type":"progress","permille":500}\n{"type":"result","output":{"ok":true}}\n';; esac; done"#,
    );
    let seen = Arc::new(Mutex::new(Vec::new()));
    for _ in 0..2 {
        let s = seen.clone();
        let out = w.run(&req(), Duration::from_secs(5), &AtomicBool::new(false), move |p| s.lock().unwrap().push(p)).unwrap();
        assert_eq!(out, RunOutcome::Done(json!({"ok": true})));
        assert!(w.is_alive());
    }
    assert_eq!(*seen.lock().unwrap(), vec![500, 500]);
    w.shutdown();
}

#[test]
fn the_run_line_carries_the_pinned_seed_and_params() {
    // the worker echoes the line it received back as the result
    let mut w = start(r#"read -r l; printf '{"type":"result","output":{"echo":%s}}\n' "$l"; read -r l"#);
    let RunOutcome::Done(v) = run(&mut w).unwrap() else { panic!("not done") };
    assert_eq!(v["echo"]["type"], "run");
    assert_eq!(v["echo"]["seed"], 7);
    assert_eq!(v["echo"]["params"], json!({"a": 1}));
    assert_eq!(v["echo"]["jobId"], "j1");
}

#[test]
fn worker_reported_error_keeps_its_kind() {
    let mut w = start(r#"read -r l; printf '{"type":"error","kind":"model_integrity","message":"hash differs"}\n'; sleep 1"#);
    let e = run(&mut w).unwrap_err();
    assert_eq!(e.kind, FailureKind::ModelIntegrity);
    assert_eq!(e.detail, "hash differs");
    assert!(!w.is_alive());
    assert!(!e.kind.retryable());
}

#[test]
fn crash_exit_code_is_worker_crash() {
    let mut w = start("read -r l; exit 3");
    let e = run(&mut w).unwrap_err();
    assert_eq!(e.kind, FailureKind::WorkerCrash);
    assert!(e.detail.contains("exit code 3"), "{}", e.detail);
    assert!(e.kind.retryable());
}

#[test]
fn sigkill_we_did_not_send_is_out_of_memory() {
    let mut w = start("read -r l; kill -9 $$");
    let e = run(&mut w).unwrap_err();
    assert_eq!(e.kind, FailureKind::OutOfMemory, "{}", e.detail);
    assert!(!e.kind.retryable());
}

#[test]
fn other_signal_is_a_crash() {
    let mut w = start("read -r l; kill -SEGV $$");
    let e = run(&mut w).unwrap_err();
    assert_eq!(e.kind, FailureKind::WorkerCrash);
    assert!(e.detail.contains("signal 11"), "{}", e.detail);
}

#[test]
fn a_hanging_worker_is_killed_at_the_deadline() {
    let mut w = start("read -r l; exec sleep 30");
    let t = Instant::now();
    let e = w.run(&req(), Duration::from_millis(300), &AtomicBool::new(false), |_| {}).unwrap_err();
    assert_eq!(e.kind, FailureKind::Timeout);
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(!w.is_alive());
    // a dead worker is refused cleanly, no panic
    assert!(run(&mut w).is_err());
}

#[test]
fn cancel_is_honoured_by_a_cooperating_worker() {
    let mut w = start(r#"read -r l; printf '{"type":"progress","permille":100}\n'; read -r c; printf '{"type":"cancelled"}\n'; read -r s"#);
    let flag = Arc::new(AtomicBool::new(false));
    let f = flag.clone();
    let out = w.run(&req(), Duration::from_secs(5), &flag, move |_| f.store(true, Ordering::SeqCst)).unwrap();
    assert_eq!(out, RunOutcome::Cancelled);
    assert!(w.is_alive());
}

#[test]
fn cancel_kills_a_worker_that_ignores_it_after_the_grace() {
    let mut w = start("read -r l; exec sleep 30");
    let t = Instant::now();
    let out = w.run(&req(), Duration::from_secs(10), &AtomicBool::new(true), |_| {}).unwrap();
    assert_eq!(out, RunOutcome::Cancelled);
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(!w.is_alive());
}

#[test]
fn hostile_output_kills_the_worker() {
    for body in [
        r#"read -r l; printf 'not json\n'; sleep 5"#,
        r#"read -r l; printf '{"type":"progress","permille":5000}\n'; sleep 5"#,
        r#"read -r l; printf '{"type":"cancelled"}\n'; sleep 5"#,
        r#"read -r l; printf '{"type":"ready","protocol":1}\n'; sleep 5"#,
        r#"read -r l; printf '{"type":"result","output":1,"extra":2}\n'; sleep 5"#,
        r#"read -r l; printf '\377\376\n'; sleep 5"#,
    ] {
        let mut w = start(body);
        let e = run(&mut w).unwrap_err();
        assert_eq!(e.kind, FailureKind::WorkerCrash, "{body}: {}", e.detail);
        assert!(!w.is_alive());
    }
}

#[test]
fn an_oversize_line_is_refused_not_buffered() {
    // 2 MiB of one line, above MAX_LINE
    let mut w = start(r#"read -r l; head -c 2097152 /dev/zero | tr '\0' 'a'; printf '\n'; sleep 5"#);
    let e = run(&mut w).unwrap_err();
    assert_eq!(e.kind, FailureKind::WorkerCrash);
    assert!(e.detail.contains("longer than"), "{}", e.detail);
}

#[test]
fn start_failures_are_classified() {
    // never ready
    let e = Worker::start(&cmd("exec sleep 30"), Timeouts { ready: Duration::from_millis(200), grace: Duration::from_millis(100) }).err().unwrap();
    assert_eq!(e.kind, FailureKind::Timeout);
    // wrong protocol
    let e = Worker::start(&cmd(r#"printf '{"type":"ready","protocol":99}\n'; sleep 5"#), quick()).err().unwrap();
    assert_eq!(e.kind, FailureKind::WorkerCrash);
    // exits at once
    let e = Worker::start(&cmd("exit 1"), quick()).err().unwrap();
    assert_eq!(e.kind, FailureKind::WorkerCrash);
    // program missing
    let e = Worker::start(&WorkerCommand { program: "/nonexistent/worker".into(), args: vec![], env: vec![] }, quick()).err().unwrap();
    assert_eq!(e.kind, FailureKind::WorkerCrash);
}

#[test]
fn environment_is_cleared_and_only_given_variables_pass() {
    let mut c = cmd(&format!(r#"{READY}read -r l; printf '{{"type":"result","output":{{"v":"%s","home":"%s"}}}}\n' "$CFA4_TEST_VAR" "$HOME"; read -r s"#));
    c.env = vec![("CFA4_TEST_VAR".into(), "given".into())];
    let mut w = Worker::start(&c, quick()).unwrap();
    let RunOutcome::Done(v) = run(&mut w).unwrap() else { panic!("not done") };
    assert_eq!(v["v"], "given");
    assert_eq!(v["home"], "");
}

#[test]
fn an_unserialisable_oversize_request_is_invalid_not_a_crash() {
    let mut w = start(r#"read -r l; read -r s"#);
    let mut r = req();
    r.input = json!("x".repeat(MAX_LINE));
    let e = w.run(&r, Duration::from_secs(5), &AtomicBool::new(false), |_| {}).unwrap_err();
    assert_eq!(e.kind, FailureKind::InvalidRequest);
}

#[test]
fn dropping_a_worker_kills_it() {
    let w = start("exec sleep 30");
    let t = Instant::now();
    drop(w);
    assert!(t.elapsed() < Duration::from_secs(2));
}

//! CFA4-AI-JOBS-001 WP9a: reconstruction jobs through the service route, the job runner and a real
//! PostgreSQL, with a worker that only speaks the protocol. The real worker has its own tests in
//! `cfa4-recon`. Without a test harness: the binary starts itself again as the worker.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cfa4_ai_model_registry::LocalModelRegistry;
use cfa4_ai_runtime_api::mock::{MockRuntime, StreamScript};
use cfa4_ai_service::{api::Service, hardware::system_provider, onnx_jobs::OnnxJobs, recon_jobs::ReconJobs, server::Request};
use cfa4_ai_store::{AiStore, NewAiJob};
use cfa4_ai_workers::{FailureKind, FromWorker, PROTOCOL, ToWorker};
use cfa4_recon::adapter::{BRUSH, EngineSpec};
use cfa4_store::testdb::setup;
use serde_json::{Value, json};

const AS_WORKER: &str = "CFA4_TEST_AS_RECON_WORKER";

/// The fake worker: `params.mode` says how the run goes.
fn worker() {
    let mut out = std::io::stdout().lock();
    let mut send = |message: &FromWorker| {
        writeln!(out, "{}", serde_json::to_string(message).unwrap()).unwrap();
        out.flush().unwrap();
    };
    send(&FromWorker::Ready { protocol: PROTOCOL });
    for line in std::io::stdin().lock().lines() {
        match serde_json::from_str(&line.unwrap()).unwrap() {
            ToWorker::Run { params, input, .. } => {
                send(&FromWorker::Progress { permille: 500 });
                match params["mode"].as_str() {
                    Some("slow") => {}
                    Some("crash") => std::process::exit(3),
                    Some("fail") => send(&FromWorker::Error { kind: FailureKind::InvalidRequest, message: "no usable graphics card".into() }),
                    _ => send(&FromWorker::Result { output: json!({ "input": input }) }),
                }
            }
            ToWorker::Cancel => send(&FromWorker::Cancelled),
            ToWorker::Shutdown => return,
        }
    }
}

fn main() {
    if std::env::var_os(AS_WORKER).is_some() {
        return worker();
    }
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("engine");
    std::fs::write(&program, b"fake engine").unwrap();
    let sha256: &'static str = cfa4_recon::prepare::hash(&program).unwrap().leak();
    let engines: &'static [EngineSpec] = Box::leak(Box::new([EngineSpec { sha256, ..BRUSH }]));
    without_a_database(&rt, dir.path(), &program, engines);
    let Some((db, store)) = rt.block_on(setup()) else {
        println!("recon_jobs: no PostgreSQL, the end-to-end part is skipped");
        return;
    };
    let ai = AiStore::new(store);
    let locks = dir.path().join("locks");
    let onnx = OnnxJobs::new(Some(db.config()), PathBuf::from("/nonexistent"), Vec::new());
    let recon = ReconJobs::new(Some(db.config()), std::env::current_exe().unwrap(), onnx.turn(), locks.clone())
        .with_engines(engines)
        .with_worker_env(vec![(AS_WORKER.into(), "1".into())]);
    let svc = service(&rt, onnx, recon);
    from_the_route_to_the_end(&svc, &program, sha256);
    assert_eq!(std::fs::read_dir(&locks).unwrap().count(), 0, "every ended job gives up its lock file");
    interrupted_jobs_are_closed(&rt, &svc, &ai, &locks);
    println!("recon_jobs: ok");
}

fn service(rt: &tokio::runtime::Runtime, onnx: OnnxJobs, recon: ReconJobs) -> Service {
    let registry = Arc::new(LocalModelRegistry::new());
    let accept = registry.clone();
    Service {
        runtime: Arc::new(MockRuntime::new(StreamScript::Complete)),
        registry,
        accept_license: Arc::new(move |id: &str| accept.accept_license(id)),
        hardware: system_provider(),
        rt: rt.handle().clone(),
        jobs: Default::default(),
        onnx: Arc::new(onnx),
        recon: Arc::new(recon),
    }
}

fn post(svc: &Service, path: &str, body: &Value) -> (u16, Value) {
    let (status, text) = svc.handle(&Request { method: "POST".into(), path: path.into(), body: body.to_string().into_bytes(), authorised: true });
    (status, serde_json::from_str(&text).unwrap())
}

fn request(job: &str, mode: &str, engine: &Path) -> Value {
    json!({"kind": "reconstruction", "job_id": job, "params": {"mode": mode}, "input": {"engine": engine, "dataset": "/data/set"}})
}

fn refused(svc: &Service, path: &str, body: &Value, kind: &str, part: &str) {
    let (status, reply) = post(svc, path, body);
    assert_ne!(status, 200, "{reply}");
    assert_eq!(reply["error"]["kind"], kind, "{reply}");
    assert!(reply["error"]["message"].as_str().unwrap().contains(part), "{reply}");
}

fn start(svc: &Service, job: &str, mode: &str, engine: &Path) {
    let (status, reply) = post(svc, "/v1/jobs/start", &request(job, mode, engine));
    assert_eq!(status, 200, "{reply}");
}

fn status(svc: &Service, job: &str) -> Value {
    let (status, reply) = post(svc, "/v1/jobs/status", &json!({"job_id": job}));
    assert_eq!(status, 200, "{reply}");
    reply
}

fn wait_for(svc: &Service, job: &str, done: impl Fn(&Value) -> bool) -> Value {
    let started = Instant::now();
    loop {
        let reply = status(svc, job);
        if done(&reply) {
            return reply;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "{reply}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait(svc: &Service, job: &str) -> Value {
    wait_for(svc, job, |reply| !matches!(reply["phase"].as_str(), Some("pending" | "running")))
}

fn cancel(svc: &Service, job: &str) {
    assert_eq!(post(svc, "/v1/jobs/cancel", &json!({"job_id": job})).0, 200);
}

fn without_a_database(rt: &tokio::runtime::Runtime, dir: &Path, program: &Path, engines: &'static [EngineSpec]) {
    let worker = std::env::current_exe().unwrap();
    let recon = |worker: &Path| ReconJobs::new(None, worker.to_path_buf(), Arc::new(tokio::sync::Semaphore::new(1)), dir.join("none")).with_engines(engines);
    let svc = service(rt, OnnxJobs::default(), recon(&worker));
    refused(&svc, "/v1/jobs/start", &request("j", "ok", program), "startup_failed", "database is not available");
    refused(&svc, "/v1/jobs/start", &request("j", "ok", Path::new("engine")), "invalid_request", "absolute path");
    refused(&svc, "/v1/jobs/start", &request("j", "ok", &worker), "model_integrity", "not a version CFA4 knows");
    refused(&svc, "/v1/jobs/accept-engine", &json!({"sha256": "0".repeat(64)}), "invalid_request", "not an engine version");
    refused(&svc, "/v1/jobs/start", &json!({"kind": "depth"}), "invalid_request", "kind");
    refused(&svc, "/v1/jobs/start", &json!({"kind": 1}), "invalid_request", "kind");
    let mut extra = request("j", "ok", program);
    extra["worker"] = json!("/bin/sh");
    refused(&svc, "/v1/jobs/start", &extra, "invalid_request", "worker");
    let svc = service(rt, OnnxJobs::default(), recon(Path::new("/nonexistent")));
    refused(&svc, "/v1/jobs/start", &request("j", "ok", program), "startup_failed", "worker is not installed");
}

fn from_the_route_to_the_end(svc: &Service, engine: &Path, sha256: &str) {
    // the licence is not accepted yet: the job ends, no worker runs
    start(svc, "l1", "ok", engine);
    let ended = wait(svc, "l1");
    assert_eq!(ended["phase"], "failed", "{ended}");
    assert!(ended["error"].as_str().unwrap().starts_with("license_missing"), "{ended}");
    assert_eq!(ended["permille"], 0);

    let (code, reply) = post(svc, "/v1/jobs/accept-engine", &json!({"sha256": sha256}));
    assert_eq!(code, 200, "{reply}");
    start(svc, "j1", "ok", engine);
    let done = wait(svc, "j1");
    assert_eq!(done["phase"], "succeeded", "{done}");
    assert_eq!(done["permille"], 1000);
    assert_eq!(done["output"]["input"], json!({"engine": engine, "dataset": "/data/set", "modelSha256": sha256, "licenseAccepted": true}));
    refused(svc, "/v1/jobs/start", &request("j1", "ok", engine), "invalid_request", "already used");

    // progress is seen while the job runs; the next one waits for its turn
    start(svc, "s1", "slow", engine);
    let running = wait_for(svc, "s1", |r| r["permille"] == 500);
    assert_eq!(running["phase"], "running", "{running}");
    start(svc, "s2", "slow", engine);
    start(svc, "s3", "ok", engine);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(status(svc, "s2")["phase"], "pending");
    // a waiting job is cancelled at once, a running one through its worker
    cancel(svc, "s2");
    assert_eq!(wait(svc, "s2")["phase"], "cancelled");
    assert_eq!(status(svc, "s1")["phase"], "running");
    assert!(svc.recon.busy());
    cancel(svc, "s1");
    assert_eq!(wait(svc, "s1")["phase"], "cancelled");
    assert_eq!(wait(svc, "s3")["phase"], "succeeded");

    for (job, mode, kind, detail) in [("c1", "crash", "worker_crash", ""), ("f1", "fail", "invalid_request", "no usable graphics card")] {
        start(svc, job, mode, engine);
        let ended = wait(svc, job);
        assert_eq!(ended["phase"], "failed", "{ended}");
        let error = ended["error"].as_str().unwrap();
        assert!(error.starts_with(kind) && error.contains(detail), "{ended}");
    }
    assert!(!svc.recon.busy());
    assert_eq!(post(svc, "/v1/jobs/status", &json!({"job_id": "nope"})).0, 400);
}

fn interrupted_jobs_are_closed(rt: &tokio::runtime::Runtime, svc: &Service, ai: &AiStore, locks: &Path) {
    let job = |n: u32| {
        let task = format!("interrupted-{n}");
        rt.block_on(ai.put_job(&NewAiJob {
            id: format!("00000000-0000-7000-8000-00000000000{n}"),
            task_id: task.clone(),
            capability: "spatial.reconstruct.splat".into(),
            implementation: "brush-0.3.0".into(),
            route_decision: json!({}),
        }))
        .unwrap();
        std::fs::write(locks.join(&task), b"").unwrap();
        task
    };
    let (gone, held) = (job(1), job(2));
    rt.block_on(ai.advance_phase(&gone, "pending", "preparing_model", None)).unwrap();
    rt.block_on(ai.advance_phase(&gone, "preparing_model", "loading", None)).unwrap();
    rt.block_on(ai.advance_phase(&held, "pending", "preparing_model", None)).unwrap();
    // another running service holds the second one
    let lock = std::fs::File::open(locks.join(&held)).unwrap();
    lock.lock().unwrap();
    assert_eq!(rt.block_on(svc.recon.recover()).unwrap(), 1);
    let unfinished = rt.block_on(ai.unfinished_jobs()).unwrap();
    assert_eq!(unfinished.iter().map(|(task, _)| task.as_str()).collect::<Vec<_>>(), [held.as_str()]);
    assert!(!locks.join(&gone).exists() && locks.join(&held).exists());
}

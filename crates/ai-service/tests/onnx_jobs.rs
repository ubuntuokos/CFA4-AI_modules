//! MR-25.4 from end to end: the service route, the planner, the decision record, the job runner and
//! the real ONNX worker on a real PostgreSQL. The model is made in the test (`Y = Relu(X)`).
//! Without a test harness: the binary starts itself again as the worker.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../../ai-onnx-worker/tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cfa4_ai_model_registry::LocalModelRegistry;
use cfa4_ai_runtime_api::{
    mock::{MockRuntime, StreamScript},
    *,
};
use cfa4_ai_service::{api::Service, hardware::system_provider, onnx_jobs::OnnxJobs, server::Request};
use cfa4_ai_store::{AiStore, DecisionOutcome, OutcomeStatus};
use cfa4_runtime_supervisor::AiHardwareFloor;
use cfa4_store::testdb::setup;
use cfa4_tasks::resources::{Current, GpuCurrent, GpuNominal, Nominal, Snapshot};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const AS_WORKER: &str = "CFA4_TEST_AS_ONNX_WORKER";

fn main() {
    if let Ok(behaviour) = std::env::var(AS_WORKER) {
        if behaviour == "crash" {
            std::process::exit(3);
        }
        if behaviour == "engine" {
            std::process::exit(engine_worker());
        }
        // Slow to start, so that a job is surely still in progress when it is cancelled.
        std::thread::sleep(Duration::from_millis(500));
        let stdin = std::io::stdin();
        let mut out = std::io::stdout().lock();
        std::process::exit(cfa4_ai_onnx_worker::serve(std::io::BufReader::new(stdin.lock()), &mut out));
    }
    without_a_database_a_job_is_an_explicit_error();
    a_machine_without_a_cuda_gpu_is_refused();
    a_cuda_gpu_is_used_only_when_listed();
    from_the_route_to_the_output_and_back_from_the_database();
    without_room_no_worker_is_started();
    a_built_engine_is_stored_verified_and_built_again_when_damaged();
    println!("onnx_jobs: ok");
}

fn service(rt: &tokio::runtime::Runtime, registry: Arc<LocalModelRegistry>, onnx: OnnxJobs) -> Service {
    let accept = registry.clone();
    Service {
        runtime: Arc::new(MockRuntime::new(StreamScript::Complete)),
        registry,
        accept_license: Arc::new(move |id: &str| accept.accept_license(id)),
        hardware: Arc::new(WithGpu),
        rt: rt.handle().clone(),
        jobs: Default::default(),
        onnx: Arc::new(onnx),
        recon: Arc::new(cfa4_ai_service::recon_jobs::ReconJobs::new(
            None,
            PathBuf::from("/nonexistent"),
            std::sync::Arc::new(tokio::sync::Semaphore::new(1)),
            PathBuf::from("/nonexistent"),
        )),
    }
}

/// This computer plus an idle 16 GiB GPU, so that the AI floor (MR-28) is met everywhere the test runs.
struct WithGpu;

#[async_trait::async_trait]
impl HardwareProvider for WithGpu {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        let mut found = system_provider().probe().await?;
        found.devices.retain(|d| d.kind == DeviceKind::Cpu);
        let mut gpu = DeviceProfile::empty("gpu:test".into(), DeviceKind::Gpu, Vendor::Unknown, "test".into());
        gpu.memory.dedicated_vram_total_bytes = Some(16 << 30);
        gpu.topology.display_attached_known = true;
        found.devices.push(gpu);
        Ok(found)
    }
}

/// The floor of the tests: the RAM of the test machine does not matter.
fn jobs_of(database: Option<cfa4_store::StoreConfig>, env: Vec<(String, String)>) -> OnnxJobs {
    OnnxJobs::new(database, std::env::current_exe().unwrap(), env).with_floor(AiHardwareFloor { vram_bytes: 12 << 30, ram_bytes: 1 })
}

fn post(svc: &Service, path: &str, body: &Value) -> (u16, Value) {
    let (status, text) = svc.handle(&Request { method: "POST".into(), path: path.into(), body: body.to_string().into_bytes(), authorised: true });
    (status, serde_json::from_str(&text).unwrap())
}

fn get(svc: &Service, path: &str) -> (u16, Value) {
    let (status, text) = svc.handle(&Request { method: "GET".into(), path: path.into(), body: Vec::new(), authorised: true });
    (status, serde_json::from_str(&text).unwrap())
}

fn refused(svc: &Service, body: &Value, kind: &str, part: &str) {
    let (status, reply) = post(svc, "/v1/jobs/start", body);
    assert_ne!(status, 200, "{reply}");
    assert_eq!(reply["error"]["kind"], kind, "{reply}");
    assert!(reply["error"]["message"].as_str().unwrap().contains(part), "{reply}");
}

fn wait(svc: &Service, job: &str) -> Value {
    let started = Instant::now();
    loop {
        let (status, reply) = post(svc, "/v1/jobs/status", &json!({"job_id": job}));
        assert_eq!(status, 200, "{reply}");
        if !matches!(reply["phase"].as_str(), Some("pending" | "running")) {
            return reply;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "{reply}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn request(job: &str, model: &str, device: &str, allow: bool) -> Value {
    json!({"job_id": job, "model_id": model, "shape": [1, 4], "data": [1.0, -2.0, 3.0, -4.0], "device": device, "allow_experimental": allow})
}

fn manifest(id: &str, path: PathBuf, size: usize) -> ModelManifest {
    ModelManifest {
        id: id.into(),
        display_name: id.into(),
        local_path: path,
        format: "onnx".into(),
        file_size_bytes: size as u64,
        sha256: None,
        source_uri: None,
        model_license: Some("MIT".into()),
        accepted_license: false,
        user_installed: true,
        runtime_compatibility: Vec::new(),
        task_capabilities: vec!["onnx.inference".into()],
    }
}

fn without_a_database_a_job_is_an_explicit_error() {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("relu.onnx");
    let model = common::relu_model();
    std::fs::write(&path, &model).unwrap();
    let registry = Arc::new(LocalModelRegistry::new());
    rt.block_on(registry.register_local(manifest("relu", path, model.len()))).unwrap();
    registry.accept_license("relu").unwrap();
    let jobs = jobs_of(None, Vec::new());
    let svc = service(&rt, registry, jobs);
    refused(&svc, &request("j", "relu", "cpu", true), "startup_failed", "database is not available");
    let (status, reply) = get(&svc, "/v1/gpu/decisions");
    assert_eq!((status, reply["error"]["kind"].as_str()), (503, Some("database_unavailable")), "{reply}");
}

/// A computer with a processor and no graphics card.
struct CpuOnly;

#[async_trait::async_trait]
impl HardwareProvider for CpuOnly {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        let mut cpu = DeviceProfile::empty("cpu:0".into(), DeviceKind::Cpu, Vendor::Unknown, "cpu".into());
        cpu.supported_backends = vec![BackendKind::Cpu];
        Ok(HardwareProbeResult { devices: vec![cpu], partial: false, errors: Vec::new() })
    }
}

fn a_machine_without_a_cuda_gpu_is_refused() {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("relu.onnx");
    let model = common::relu_model();
    std::fs::write(&path, &model).unwrap();
    let registry = Arc::new(LocalModelRegistry::new());
    rt.block_on(registry.register_local(manifest("relu", path, model.len()))).unwrap();
    registry.accept_license("relu").unwrap();
    let env = vec![("ORT_DYLIB_PATH".to_owned(), "/nonexistent".to_owned())];
    let mut svc = service(&rt, registry, jobs_of(None, env));
    svc.hardware = Arc::new(CpuOnly);
    refused(&svc, &request("j", "relu", "cuda", true), "device_unavailable", "no CUDA GPU");
    refused(&svc, &request("j", "relu", "tensorrt", true), "device_unavailable", "no CUDA GPU");
}

/// A computer with one CUDA card.
struct OneCard;

#[async_trait::async_trait]
impl HardwareProvider for OneCard {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        let mut card = DeviceProfile::empty("gpu-0".into(), DeviceKind::Gpu, Vendor::Nvidia, "card".into());
        card.supported_backends = vec![BackendKind::Cuda];
        card.topology.pci_bus_id = Some("0000:01:00.0".into());
        card.memory.dedicated_vram_total_bytes = Some(24 << 30);
        card.memory.available_ram_bytes = Some(32 << 30);
        card.memory.total_ram_bytes = Some(32 << 30);
        card.topology.display_attached_known = true;
        Ok(HardwareProbeResult { devices: vec![card], partial: false, errors: Vec::new() })
    }
}

fn a_cuda_gpu_is_used_only_when_listed() {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("relu.onnx");
    let model = common::relu_model();
    std::fs::write(&path, &model).unwrap();
    let registry = Arc::new(LocalModelRegistry::new());
    rt.block_on(registry.register_local(manifest("relu", path, model.len()))).unwrap();
    registry.accept_license("relu").unwrap();
    let env = vec![("ORT_DYLIB_PATH".to_owned(), "/nonexistent".to_owned())];
    let jobs = || jobs_of(None, env.clone());
    for (allowed, kind, part) in
        [("", "device_unavailable", "allowed"), ("0000:02:00.0", "device_unavailable", "allowed"), ("0000:01:00.0", "startup_failed", "database")]
    {
        let onnx = jobs().with_allowed_gpus(cfa4_ai_service::gpus::parse_pci_list(allowed).unwrap());
        let mut svc = service(&rt, registry.clone(), onnx);
        svc.hardware = Arc::new(OneCard);
        refused(&svc, &request("j", "relu", "cuda", true), kind, part);
    }
}

fn from_the_route_to_the_output_and_back_from_the_database() {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let Some((db, store)) = rt.block_on(setup()) else {
        println!("onnx_jobs: no PostgreSQL, the end-to-end part is skipped");
        return;
    };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("relu.onnx");
    let model = common::relu_model();
    std::fs::write(&path, &model).unwrap();
    let registry = Arc::new(LocalModelRegistry::new());
    rt.block_on(registry.register_local(manifest("relu", path.clone(), model.len()))).unwrap();
    let jobs = jobs_of(Some(db.config()), vec![(AS_WORKER.into(), "slow".into())]);
    let svc = service(&rt, registry.clone(), jobs);
    // every way out gives the reservation back
    let nothing_reserved = |svc: &Service| assert_eq!(rt.block_on(svc.onnx.active_reservations()), 0);

    refused(&svc, &request("j0", "nope", "cpu", true), "invalid_request", "unknown model id");
    refused(&svc, &request("j0", "relu", "cpu", true), "license_required", "relu");
    registry.accept_license("relu").unwrap();
    // no ONNX Runtime library configured: CUDA is a missing dependency, never a run on the CPU
    refused(&svc, &request("j0", "relu", "cuda", true), "startup_failed", "ORT_DYLIB_PATH");
    refused(&svc, &request("j0", "relu", "tensorrt", true), "startup_failed", "ORT_DYLIB_PATH");
    // below the AI floor nothing starts, not even on the processor
    let high = AiHardwareFloor { vram_bytes: 17 << 30, ram_bytes: 1 };
    let below = service(&rt, registry.clone(), jobs_of(Some(db.config()), Vec::new()).with_floor(high));
    refused(&below, &request("j0", "relu", "cpu", true), "resource_rejected", "AI hardware floor");
    assert_eq!(post(&below, "/v1/jobs/status", &json!({"job_id": "j0"})).0, 400);
    // nothing validated this path: it runs only on the user's choice
    refused(&svc, &request("j0", "relu", "cpu", false), "resource_rejected", "allow_experimental");

    let (status, started) = post(&svc, "/v1/jobs/start", &request("j1", "relu", "cpu", true));
    assert_eq!(status, 200, "{started}");
    let done = wait(&svc, "j1");
    assert_eq!(done["phase"], "succeeded", "{done}");
    assert_eq!(done["output"], json!({"shape": [1, 4], "data": [1.0, 0.0, 3.0, 0.0]}));
    nothing_reserved(&svc);
    let report = &done["report"];
    assert_eq!((&report["backend"], &report["device_used"], &report["compatibility"]), (&json!("tract"), &json!("cpu:0"), &json!("Experimental")));
    assert_eq!(report["error_code"], Value::Null);
    assert!(report["inference_ms"].is_u64(), "{report}");

    // the plan and the decision can be read back
    let plan_id = done["plan_id"].as_str().unwrap();
    let decision_id = done["decision_id"].as_str().unwrap();
    assert!(rt.block_on(ai.latest_execution_plan(plan_id)).unwrap().is_some());
    let record = rt.block_on(ai.decision_record(decision_id)).unwrap().unwrap();
    assert_eq!(record.plan_id, plan_id);
    for (key, value) in [("agent_id", "user"), ("policy_version", "gpu-rules-0"), ("confidence", "low"), ("snapshot.device", "cpu:0")] {
        assert_eq!(record.inputs.get(key).map(String::as_str), Some(value), "{key}: {:?}", record.inputs);
    }
    assert!(record.inputs.contains_key("task_id") && record.inputs.contains_key("model_hash"), "{:?}", record.inputs);
    let outcome_of = |reply: &Value| -> DecisionOutcome {
        let mut all = rt.block_on(ai.decision_outcomes(reply["decision_id"].as_str().unwrap())).unwrap();
        assert_eq!(all.len(), 1, "{reply}");
        all.remove(0)
    };
    let outcome = outcome_of(&done);
    assert_eq!((outcome.status, outcome.failure_class, outcome.device.as_deref()), (OutcomeStatus::Succeeded, None, Some("cpu:0")));

    refused(&svc, &request("j1", "relu", "cpu", true), "invalid_request", "already used");
    assert_eq!(post(&svc, "/v1/jobs/status", &json!({"job_id": "nope"})).0, 400);
    assert_eq!(post(&svc, "/v1/jobs/cancel", &json!({"job_id": "nope"})).0, 400);

    // a shape the data does not fill: the job fails, with the report saying why
    let mut bad = request("j2", "relu", "cpu", true);
    bad["shape"] = json!([1, 5]);
    assert_eq!(post(&svc, "/v1/jobs/start", &bad).0, 200);
    let failed = wait(&svc, "j2");
    assert_eq!(failed["phase"], "failed", "{failed}");
    assert_eq!(failed["report"]["error_code"], "invalid_request", "{failed}");
    assert_eq!(failed["output"], Value::Null);
    nothing_reserved(&svc);
    let outcome = outcome_of(&failed);
    assert_eq!((outcome.status, outcome.failure_class.as_deref()), (OutcomeStatus::Failed, Some("invalid_request")));

    // tensors as files: the input is read from one, the output is written to a directory
    let values: Vec<u8> = [1.0f32, -2.0, 3.0, -4.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let tensor = dir.path().join("in.f32");
    std::fs::write(&tensor, &values).unwrap();
    let sha: String = Sha256::digest(&values).iter().map(|b| format!("{b:02x}")).collect();
    let mut by_file = request("f1", "relu", "cpu", true);
    by_file.as_object_mut().unwrap().remove("data");
    by_file["data_file"] = json!({"path": tensor, "sha256": sha});
    by_file["output_dir"] = json!(dir.path());
    assert_eq!(post(&svc, "/v1/jobs/start", &by_file).0, 200);
    let done = wait(&svc, "f1");
    assert_eq!(done["phase"], "succeeded", "{done}");
    assert_eq!(done["output"]["data"], Value::Null);
    let written = done["output"]["dataFile"]["path"].as_str().unwrap();
    let out: Vec<f32> = std::fs::read(written).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    assert_eq!(out, [1.0, 0.0, 3.0, 0.0]);

    // a file that does not match its hash fails the job
    by_file["job_id"] = json!("f2");
    by_file["data_file"]["sha256"] = json!("0".repeat(64));
    assert_eq!(post(&svc, "/v1/jobs/start", &by_file).0, 200);
    assert_eq!(wait(&svc, "f2")["report"]["error_code"], "invalid_request");

    // both or neither: nothing is recorded or started
    let mut both = request("f3", "relu", "cpu", true);
    both["data_file"] = json!({"path": tensor, "sha256": sha});
    refused(&svc, &both, "invalid_request", "either data or data_file");
    both.as_object_mut().unwrap().remove("data");
    both.as_object_mut().unwrap().remove("data_file");
    refused(&svc, &both, "invalid_request", "either data or data_file");

    // cancel: a job that waits for its turn, and the one that is being run
    assert_eq!(post(&svc, "/v1/jobs/start", &request("j3", "relu", "cpu", true)).0, 200);
    assert_eq!(post(&svc, "/v1/jobs/start", &request("j4", "relu", "cpu", true)).0, 200);
    assert_eq!(post(&svc, "/v1/jobs/cancel", &json!({"job_id": "j4"})).0, 200);
    assert_eq!(wait(&svc, "j3")["phase"], "succeeded");
    let cancelled = wait(&svc, "j4");
    assert_eq!((cancelled["phase"].as_str(), cancelled["report"]["error_code"].as_str()), (Some("cancelled"), Some("cancelled")), "{cancelled}");
    let outcome = outcome_of(&cancelled);
    assert_eq!((outcome.status, outcome.failure_class), (OutcomeStatus::Cancelled, None));
    nothing_reserved(&svc);
    assert_eq!(post(&svc, "/v1/jobs/start", &request("j5", "relu", "cpu", true)).0, 200);
    while post(&svc, "/v1/jobs/status", &json!({"job_id": "j5"})).1["phase"] != "running" {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(post(&svc, "/v1/jobs/cancel", &json!({"job_id": "j5"})).0, 200);
    let cancelled = wait(&svc, "j5");
    // the worker reads a cancel only between runs: a short run may already have its result
    assert!(matches!(cancelled["phase"].as_str(), Some("cancelled" | "succeeded")), "{cancelled}");
    nothing_reserved(&svc);

    gpu_routes(&rt, &svc, &ai);

    // a worker that dies is a failed job, and the service goes on
    let jobs = jobs_of(Some(db.config()), vec![(AS_WORKER.into(), "crash".into())]);
    let crashing = service(&rt, registry, jobs);
    assert_eq!(post(&crashing, "/v1/jobs/start", &request("c1", "relu", "cpu", true)).0, 200);
    let failed = wait(&crashing, "c1");
    assert_eq!((failed["phase"].as_str(), failed["report"]["error_code"].as_str()), (Some("failed"), Some("engine_crashed")), "{failed}");
    assert_eq!(rt.block_on(crashing.onnx.active_reservations()), 0);
    let all = rt.block_on(ai.decision_outcomes(failed["decision_id"].as_str().unwrap())).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].status, all[0].failure_class.as_deref()), (OutcomeStatus::Failed, Some("engine_crashed")));
    assert_eq!(rt.block_on(ai.reconcile_decision_outcomes()).unwrap(), 0, "every started job already has its outcome");
}

/// The registry as the editor reads it (9.1): pages, one decision, experience, the verdict on a
/// proposed rule and the export.
fn gpu_routes(rt: &tokio::runtime::Runtime, svc: &Service, ai: &AiStore) {
    // newest first, page by page, every decision exactly once
    let (status, all) = get(svc, "/v1/gpu/decisions?limit=100");
    assert_eq!((status, &all["next"]), (200, &Value::Null), "{all}");
    let all = all["decisions"].as_array().unwrap().clone();
    assert!(all.len() >= 4, "{all:?}");
    let (mut paged, mut path) = (Vec::new(), "/v1/gpu/decisions?limit=2".to_owned());
    loop {
        let (status, page) = get(svc, &path);
        assert_eq!(status, 200, "{page}");
        paged.extend(page["decisions"].as_array().unwrap().clone());
        let Some(next) = page["next"].as_str() else { break };
        path = format!("/v1/gpu/decisions?limit=2&before={next}");
    }
    assert_eq!(paged, all);

    let id = all[0]["decision_id"].as_str().unwrap();
    let (status, detail) = get(svc, &format!("/v1/gpu/decisions?id={id}"));
    assert_eq!((status, &detail["record"]["decision_id"]), (200, &json!(id)), "{detail}");
    assert_eq!(detail["state"], "closed", "{detail}");
    assert_eq!(detail["outcomes"][0]["status"], all[0]["outcome"]);
    assert!(!detail["record"]["rationale"].as_str().unwrap().is_empty());
    assert_eq!(get(svc, "/v1/gpu/decisions?id=nope").0, 400);
    assert_eq!(get(svc, "/v1/gpu/decisions?id=a%20b").0, 400);
    assert_eq!(get(svc, "/v1/gpu/decisions?nope=1").0, 400);
    assert_eq!(get(svc, "/v1/gpu/experience?x=1").0, 404);
    assert_eq!(post(svc, "/v1/gpu/decisions", &json!({})).0, 405);

    let (status, experience) = get(svc, "/v1/gpu/experience");
    assert!(status == 200 && !experience["rows"].as_array().unwrap().is_empty(), "{experience}");

    let rule = GpuRuleContent::Exclude { technology: "onnxruntime-cuda".into(), device_fingerprint: "test-card".into(), model_id: None };
    rt.block_on(ai.propose_policy("rule-1", &rule, &[id.to_owned()], "analysis")).unwrap();
    let (status, policies) = get(svc, "/v1/gpu/policies");
    assert_eq!((status, &policies["version"], &policies["candidates"][0]["state"]), (200, &json!(0), &json!("proposed")), "{policies}");
    // the verdict names no actor: a request that tries to is refused
    let forged = json!({"candidate_id": "rule-1", "action": "approve", "reason": "seen", "decided_by": "agent"});
    assert_eq!(post(svc, "/v1/gpu/policies/decide", &forged).0, 400);
    let approve = json!({"candidate_id": "rule-1", "action": "approve", "reason": "seen"});
    let (status, decided) = post(svc, "/v1/gpu/policies/decide", &approve);
    assert_eq!(status, 200, "{decided}");
    assert_eq!(post(svc, "/v1/gpu/policies/decide", &approve).0, 400, "a second verdict");
    let (_, policies) = get(svc, "/v1/gpu/policies");
    assert_eq!((&policies["version"], &policies["candidates"][0]["decided_by"]), (&decided["version"], &json!("user")), "{policies}");

    let dir = tempfile::tempdir().unwrap();
    let (status, exported) = post(svc, "/v1/gpu/export", &json!({"folder": dir.path()}));
    assert_eq!((status, exported["decisions"].as_u64()), (200, Some(all.len() as u64)), "{exported}");
    assert!(dir.path().join("GPU-AGENT-DECISIONS/reports/summary.json").is_file());
    assert_eq!(post(svc, "/v1/gpu/export", &json!({"folder": dir.path()})).0, 400, "never overwrites");
    assert_eq!(post(svc, "/v1/gpu/export", &json!({"folder": "relative"})).0, 400);
}

/// A job that does not fit fails with its reason, and the worker (which would crash here) never runs.
fn without_room_no_worker_is_started() {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let Some((db, store)) = rt.block_on(setup()) else {
        return;
    };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("relu.onnx");
    let model = common::relu_model();
    std::fs::write(&path, &model).unwrap();
    let registry = Arc::new(LocalModelRegistry::new());
    rt.block_on(registry.register_local(manifest("relu", path, model.len()))).unwrap();
    registry.accept_license("relu").unwrap();
    let jobs = jobs_of(Some(db.config()), vec![(AS_WORKER.into(), "crash".into())])
        // a machine of which nothing is known: nothing is enough
        .with_sampler(Arc::new(Snapshot::default));
    let svc = service(&rt, registry, jobs);
    assert_eq!(post(&svc, "/v1/jobs/start", &request("r1", "relu", "cpu", true)).0, 200);
    let failed = wait(&svc, "r1");
    assert_eq!((failed["phase"].as_str(), failed["report"]["error_code"].as_str()), (Some("failed"), Some("resource_rejected")), "{failed}");
    assert_eq!(rt.block_on(svc.onnx.active_reservations()), 0);
    let all = rt.block_on(ai.decision_outcomes(failed["decision_id"].as_str().unwrap())).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].status, all[0].failure_class.as_deref()), (OutcomeStatus::Failed, Some("resource_rejected")));
    assert_eq!(rt.block_on(ai.reconcile_decision_outcomes()).unwrap(), 0);
}

/// Stands in for the worker with TensorRT: it builds `trt.engine` in `engineCacheDir` unless one is there,
/// and answers which of the two happened.
fn engine_worker() -> i32 {
    use std::io::{BufRead, Write};
    let mut out = std::io::stdout().lock();
    let mut say = |line: Value| writeln!(out, "{line}").and_then(|()| out.flush()).is_ok();
    if !say(json!({"type": "ready", "protocol": 1})) {
        return 1;
    }
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let message: Value = serde_json::from_str(&line).unwrap();
        if message["type"] != "run" {
            return 0;
        }
        let engine = PathBuf::from(message["input"]["engineCacheDir"].as_str().unwrap()).join("trt.engine");
        let found = std::fs::read(&engine).ok();
        if found.is_none() {
            std::fs::write(&engine, b"compiled engine").unwrap();
        }
        let mut report = ExecutionReport::new("onnxruntime-tensorrt", "relu");
        report.diagnostics = vec![format!("fake worker: {}", if found.is_some() { "loaded" } else { "compiled" })];
        say(json!({"type": "result", "output": {"report": report}}));
    }
    0
}

/// This computer plus a CUDA GPU with a known driver.
struct WithCuda;

#[async_trait::async_trait]
impl HardwareProvider for WithCuda {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        let mut found = WithGpu.probe().await?;
        for gpu in found.devices.iter_mut().filter(|d| d.kind == DeviceKind::Gpu) {
            gpu.supported_backends = vec![BackendKind::Cuda];
            gpu.driver_version = Some("620.1".into());
        }
        Ok(found)
    }
}

/// MR-29 c: cold, then warm in a new service, then a damaged file.
fn a_built_engine_is_stored_verified_and_built_again_when_damaged() {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let Some((db, store)) = rt.block_on(setup()) else {
        println!("onnx_jobs: no PostgreSQL, the engine cache part is skipped");
        return;
    };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("relu.onnx");
    let model = common::relu_model();
    std::fs::write(&path, &model).unwrap();
    let registry = Arc::new(LocalModelRegistry::new());
    rt.block_on(registry.register_local(manifest("relu", path, model.len()))).unwrap();
    registry.accept_license("relu").unwrap();
    let root = dir.path().join("engines");

    // every call is a new service, as after a restart
    let run = |job: &str| -> String {
        let env = vec![(AS_WORKER.into(), "engine".into()), ("ORT_DYLIB_PATH".into(), "unused".into())];
        // RAM enough for the model; the fake GPU reports no VRAM use
        let sample: cfa4_ai_service::admission::Sampler = Arc::new(|| Snapshot {
            nominal: Nominal {
                ram_physical_bytes: Some(32 << 30),
                cpus_online: Some(4),
                // matched to the probed GPU by its name
                gpus: vec![
                    serde_json::from_value::<GpuNominal>(
                        json!({"node": "gpu:test", "vendor": "nvidia", "driver": "nvidia", "vramTotalBytes": 16_u64 << 30, "drivesDisplay": false}),
                    )
                    .unwrap(),
                ],
                ..Nominal::default()
            },
            current: Current {
                ram_available_bytes: Some(28 << 30),
                gpus: vec![GpuCurrent { node: "gpu:test".into(), vram_used_bytes: Some(0), busy_percent: Some(0) }],
                ..Current::default()
            },
            ..Snapshot::default()
        });
        let jobs = jobs_of(Some(db.config()), env).with_sampler(sample).with_engine_cache(root.clone(), Some("11.4.0".into()));
        let mut svc = service(&rt, registry.clone(), jobs);
        svc.hardware = Arc::new(WithCuda);
        let (status, reply) = post(&svc, "/v1/jobs/start", &request(job, "relu", "tensorrt", true));
        assert_eq!(status, 200, "{reply}");
        let done = wait(&svc, job);
        assert_eq!(done["phase"], "succeeded", "{done}");
        done["report"]["diagnostics"].to_string()
    };
    let cold = run("cold");
    assert!(cold.contains("fake worker: compiled") && cold.contains("was stored"), "{cold}");
    let warm = run("warm");
    assert!(warm.contains("fake worker: loaded") && warm.contains("verified and loaded"), "{warm}");
    let entries = rt.block_on(ai.engine_cache_entries()).unwrap();
    assert_eq!(entries.len(), 1);
    std::fs::write(&entries[0].artifact_path, b"damaged").unwrap();
    let again = run("damaged");
    assert!(again.contains("fake worker: compiled") && again.contains("not usable") && again.contains("was stored"), "{again}");
    // only the bundle stays: the run directories are gone
    let entry_dir = PathBuf::from(&entries[0].artifact_path).parent().unwrap().to_path_buf();
    assert_eq!(std::fs::read_dir(entry_dir).unwrap().count(), 1);
}

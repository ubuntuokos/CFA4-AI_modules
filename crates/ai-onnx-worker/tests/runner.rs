//! The AI-F2 gate end to end: the real ONNX worker, run by the job runner, on a real PostgreSQL.
//! The model is made in the test (`Y = Relu(X)`); the licence flag comes from the database.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use cfa4_ai_jobs::{FailureKind, JobClass, JobProfile};
use cfa4_ai_runner::{Finished, JobRun, Runner};
use cfa4_ai_store::{AiStore, NewAiJob};
use cfa4_ai_workers::{Timeouts, WorkerCommand};
use cfa4_store::testdb::setup;
use common::{relu_model, sha};
use serde_json::json;

const INPUT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn uuid(n: u32) -> String {
    format!("0190a000-0000-7000-8000-{n:012x}")
}

fn job(task: &str, path: &std::path::Path, model_sha: &str) -> JobRun {
    JobRun {
        task_id: task.into(),
        profile: JobProfile {
            capability: "test.relu".into(),
            implementation: "relu-test".into(),
            class: JobClass::Final,
            seed: 1,
            params: json!({}),
            model_sha256: model_sha.into(),
            input_sha256: INPUT.into(),
            ram_bytes: 1 << 20,
            cpu_milli: 1000,
            vram_bytes: None,
            vendor: None,
        },
        project_ref: "project-1".into(),
        worker: WorkerCommand { program: env!("CARGO_BIN_EXE_cfa4-ai-onnx-worker").into(), args: vec![], env: vec![] },
        timeouts: Timeouts { ready: Duration::from_secs(20), grace: Duration::from_secs(2) },
        deadline: Duration::from_secs(60),
        input: json!({"modelPath": path, "shape": [1, 4], "data": [1.0, -2.0, 3.0, -4.0]}),
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

#[tokio::test]
async fn the_onnx_worker_runs_through_the_runner_and_every_phase_is_in_the_database() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let model = relu_model();
    let path = dir.path().join("relu.onnx");
    std::fs::write(&path, &model).unwrap();
    let model_sha = sha(&model);
    for (n, task) in [(1u32, "t-ok"), (2, "t-nolic"), (3, "t-hash")] {
        ai.put_job(&NewAiJob {
            id: uuid(n),
            task_id: task.into(),
            capability: "test.relu".into(),
            implementation: "relu-test".into(),
            route_decision: json!({}),
        })
        .await
        .unwrap();
    }
    let runner = Runner::new(ai.clone());

    // no acceptance in the database: the worker is never started
    let out = runner.run(job("t-nolic", &path, &model_sha)).await.unwrap();
    assert_eq!(out, Finished::Failed(FailureKind::LicenseMissing));

    ai.accept_license(&uuid(900), "relu-test", &model_sha, "project-1", "").await.unwrap();
    let Finished::Succeeded(out) = runner.run(job("t-ok", &path, &model_sha)).await.unwrap() else { panic!("not succeeded") };
    assert_eq!(out["shape"], json!([1, 4]));
    assert_eq!(out["data"], json!([1.0, 0.0, 3.0, 0.0]));
    let seen: Vec<String> = ai.phase_history("t-ok").await.unwrap().into_iter().map(|r| r.to).collect();
    assert_eq!(seen, ["preparing_model", "loading", "running", "finishing", "succeeded"]);

    // the file on disk is not the model the user accepted: the worker refuses it, recorded
    let wrong = "0".repeat(64);
    ai.accept_license(&uuid(901), "relu-test", &wrong, "project-1", "").await.unwrap();
    let out = runner.run(job("t-hash", &path, &wrong)).await.unwrap();
    assert_eq!(out, Finished::Failed(FailureKind::ModelIntegrity));
    assert_eq!(ai.job_state("t-hash").await.unwrap().unwrap().failure.as_deref(), Some("model_integrity"));
}

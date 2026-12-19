//! The PyTorch worker (`workers/pytorch`, AI-F6-2) through the real supervisor, on a tiny model written in the
//! test (no model file is committed, R6.4). It needs an interpreter with torch and safetensors:
//! set `CFA4_PYTORCH_PYTHON` (the `workers/pytorch` environment, or any CPU wheel); without it the test skips.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use cfa4_ai_workers::{FailureKind, RunOutcome, RunRequest, Timeouts, Worker, WorkerCommand};
use serde_json::{Value, json};

/// F32 safetensors: weight [2,3] = [[1,0,-1],[0,1,1]], bias [2] = [0.5,-10].
fn model_bytes() -> Vec<u8> {
    let vals: [f32; 8] = [1.0, 0.0, -1.0, 0.0, 1.0, 1.0, 0.5, -10.0];
    let header = r#"{"weight":{"dtype":"F32","shape":[2,3],"data_offsets":[0,24]},"bias":{"dtype":"F32","shape":[2],"data_offsets":[24,32]}}"#;
    let mut head = header.as_bytes().to_vec();
    while !head.len().is_multiple_of(8) {
        head.push(b' ');
    }
    let mut out = (head.len() as u64).to_le_bytes().to_vec();
    out.extend_from_slice(&head);
    for v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn sha256(path: &std::path::Path) -> String {
    let out = Command::new("sha256sum").arg(path).output().unwrap();
    String::from_utf8(out.stdout).unwrap().split_whitespace().next().unwrap().to_string()
}

fn run(w: &mut Worker, input: Value) -> Result<RunOutcome, cfa4_ai_workers::WorkerFailure> {
    let req = RunRequest { job_id: "j".into(), seed: 1, params: json!({}), input };
    w.run(&req, Duration::from_secs(120), &AtomicBool::new(false), |_| {})
}

#[test]
fn the_pytorch_worker_runs_a_tiny_model_and_names_its_failures() {
    let Ok(python) = std::env::var("CFA4_PYTORCH_PYTHON") else {
        eprintln!("skipped: CFA4_PYTORCH_PYTHON is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("cfa4-pytorch-worker-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("m.safetensors");
    std::fs::write(&path, model_bytes()).unwrap();
    let sha = sha256(&path);
    let pkg: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", "..", "workers", "pytorch"].iter().collect();
    let cmd = WorkerCommand {
        program: python.into(),
        args: vec!["-m".into(), "cfa4_pytorch_worker".into()],
        env: vec![("PYTHONPATH".into(), pkg.to_string_lossy().into_owned())],
    };
    let start = || Worker::start(&cmd, Timeouts { ready: Duration::from_secs(120), grace: Duration::from_secs(2) }).unwrap();
    let mut w = start();
    let input = |accepted: bool, device: &str, data: Value| {
        json!({"modelPath": path, "modelSha256": sha, "licenseAccepted": accepted, "arch": "linear_relu",
               "device": device, "shape": [1, 3], "data": data})
    };

    let RunOutcome::Done(out) = run(&mut w, input(true, "cpu", json!([4.0, 20.0, 1.0]))).unwrap() else { panic!("not done") };
    assert_eq!(out["shape"], json!([1, 2]));
    assert_eq!(out["data"], json!([3.5, 11.0]));
    let RunOutcome::Done(again) = run(&mut w, input(true, "cpu", json!([0.0, 0.0, 0.0]))).unwrap() else { panic!("not done") };
    assert_eq!(again["data"], json!([0.5, 0.0]));
    assert!(w.is_alive());
    w.shutdown();
    // the supervisor ends a worker that reports an error (the Job Manager starts a new one): one worker each
    let mut w = start();
    assert_eq!(run(&mut w, input(false, "cpu", json!([1.0, 2.0, 3.0]))).unwrap_err().kind, FailureKind::LicenseMissing);
    let mut w = start();
    assert_eq!(run(&mut w, input(true, "cuda:63", json!([1.0, 2.0, 3.0]))).unwrap_err().kind, FailureKind::InvalidRequest);
    let _ = std::fs::remove_dir_all(&dir);
}

//! The ONNX worker through the real supervisor (`cfa4-ai-workers`), on a tiny model made in the
//! test (no model file is committed, R6.4): `Y = Relu(X)`.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use cfa4_ai_workers::{FailureKind, RunOutcome, RunRequest, Timeouts, Worker, WorkerCommand};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

// --- a minimal protobuf writer for the ONNX messages we need ---
fn varint(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}
fn int(field: u64, v: u64, out: &mut Vec<u8>) {
    varint(field << 3, out);
    varint(v, out);
}
fn bytes(field: u64, b: &[u8], out: &mut Vec<u8>) {
    varint((field << 3) | 2, out);
    varint(b.len() as u64, out);
    out.extend_from_slice(b);
}
fn value_info(name: &str, dims: &[u64]) -> Vec<u8> {
    let mut shape = Vec::new();
    for d in dims {
        let mut dim = Vec::new();
        int(1, *d, &mut dim);
        bytes(1, &dim, &mut shape);
    }
    let mut tensor = Vec::new();
    int(1, 1, &mut tensor); // float
    bytes(2, &shape, &mut tensor);
    let mut ty = Vec::new();
    bytes(1, &tensor, &mut ty);
    let mut vi = Vec::new();
    bytes(1, name.as_bytes(), &mut vi);
    bytes(2, &ty, &mut vi);
    vi
}
/// `Y = Relu(X)` on a [1, 4] float input.
fn relu_model() -> Vec<u8> {
    let mut node = Vec::new();
    bytes(1, b"X", &mut node);
    bytes(2, b"Y", &mut node);
    bytes(3, b"relu", &mut node);
    bytes(4, b"Relu", &mut node);
    let mut graph = Vec::new();
    bytes(1, &node, &mut graph);
    bytes(2, b"g", &mut graph);
    bytes(11, &value_info("X", &[1, 4]), &mut graph);
    bytes(12, &value_info("Y", &[1, 4]), &mut graph);
    let mut opset = Vec::new();
    int(2, 13, &mut opset);
    let mut model = Vec::new();
    int(1, 8, &mut model); // ir_version
    bytes(8, &opset, &mut model);
    bytes(7, &graph, &mut model);
    model
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

struct Fixture {
    dir: PathBuf,
    path: PathBuf,
    sha: String,
}

fn fixture(name: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("cfa4-onnx-worker-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let model = relu_model();
    let path = dir.join("relu.onnx");
    std::fs::write(&path, &model).unwrap();
    Fixture { dir, path, sha: sha(&model) }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn input(path: &Path, sha: &str, accepted: bool, data: Value) -> Value {
    json!({"modelPath": path, "modelSha256": sha, "licenseAccepted": accepted, "shape": [1, 4], "data": data})
}

fn start() -> Worker {
    let cmd = WorkerCommand { program: env!("CARGO_BIN_EXE_cfa4-ai-onnx-worker").into(), args: vec![], env: vec![] };
    Worker::start(&cmd, Timeouts { ready: Duration::from_secs(20), grace: Duration::from_secs(2) }).unwrap()
}

fn run(w: &mut Worker, input: Value) -> Result<RunOutcome, cfa4_ai_workers::WorkerFailure> {
    let req = RunRequest { job_id: "j".into(), seed: 1, params: json!({}), input };
    w.run(&req, Duration::from_secs(60), &AtomicBool::new(false), |_| {})
}

#[test]
fn runs_the_model_and_keeps_it_resident() {
    let f = fixture("ok");
    let mut w = start();
    for data in [json!([1.0, -2.0, 3.0, -4.0]), json!([-1.0, 5.0, 0.0, 2.5])] {
        let RunOutcome::Done(out) = run(&mut w, input(&f.path, &f.sha, true, data.clone())).unwrap() else { panic!("not done") };
        let want: Vec<f64> = data.as_array().unwrap().iter().map(|v| v.as_f64().unwrap().max(0.0)).collect();
        assert_eq!(out["shape"], json!([1, 4]));
        assert_eq!(out["data"], json!(want));
    }
    assert!(w.is_alive());
    w.shutdown();
}

#[test]
fn licence_hash_and_input_checks_come_first() {
    let f = fixture("checks");
    let ok = json!([1.0, 2.0, 3.0, 4.0]);
    // no acceptance: never loads
    let mut w = start();
    assert_eq!(run(&mut w, input(&f.path, &f.sha, false, ok.clone())).unwrap_err().kind, FailureKind::LicenseMissing);
    // wrong hash
    let mut w = start();
    let wrong = "0".repeat(64);
    assert_eq!(run(&mut w, input(&f.path, &wrong, true, ok.clone())).unwrap_err().kind, FailureKind::ModelIntegrity);
    // missing file
    let mut w = start();
    assert_eq!(run(&mut w, input(&f.dir.join("nope.onnx"), &f.sha, true, ok.clone())).unwrap_err().kind, FailureKind::ModelIntegrity);
    // a file that is not an ONNX model, with a matching hash
    let junk = f.dir.join("junk.onnx");
    std::fs::write(&junk, b"not a model").unwrap();
    let mut w = start();
    assert_eq!(run(&mut w, input(&junk, &sha(b"not a model"), true, ok.clone())).unwrap_err().kind, FailureKind::ModelIntegrity);
    // hostile input
    for bad in [
        json!({"modelPath": f.path, "modelSha256": f.sha, "licenseAccepted": true, "shape": [1, 4], "data": [1.0]}),
        json!({"modelPath": f.path, "modelSha256": f.sha, "licenseAccepted": true, "shape": [0, 4], "data": []}),
        json!({"modelPath": f.path, "modelSha256": f.sha, "licenseAccepted": true, "shape": [4294967296u64, 4294967296u64], "data": []}),
        json!({"modelPath": f.path, "modelSha256": f.sha, "licenseAccepted": true, "shape": [], "data": []}),
        json!({"modelPath": f.path, "modelSha256": "ABC", "licenseAccepted": true, "shape": [1, 4], "data": [1.0, 2.0, 3.0, 4.0]}),
        json!({"modelPath": f.path, "modelSha256": f.sha, "licenseAccepted": true, "shape": [1, 4], "data": [1.0, 2.0, 3.0, 4.0], "extra": 1}),
        json!("not an object"),
    ] {
        let mut w = start();
        assert_eq!(run(&mut w, bad.clone()).unwrap_err().kind, FailureKind::InvalidRequest, "{bad}");
    }
}

#[test]
fn a_model_changed_after_the_hash_was_taken_is_refused() {
    let f = fixture("changed");
    let mut w = start();
    let mut tampered = relu_model();
    tampered.push(0);
    std::fs::write(&f.path, &tampered).unwrap();
    assert_eq!(run(&mut w, input(&f.path, &f.sha, true, json!([1.0, 2.0, 3.0, 4.0]))).unwrap_err().kind, FailureKind::ModelIntegrity);
}

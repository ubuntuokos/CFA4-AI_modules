//! The ONNX worker through the real supervisor (`cfa4-ai-workers`), on a tiny model made in the
//! test (no model file is committed, R6.4): `Y = Relu(X)`.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use cfa4_ai_workers::{FailureKind, RunOutcome, RunRequest, Timeouts, Worker, WorkerCommand};
use serde_json::{Value, json};

mod common;
use common::{relu_model, sha};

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
        assert_eq!((&out["report"]["backend"], &out["report"]["device_used"]), (&json!("tract"), &json!("cpu")));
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

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A tensor the size of a depth model's input (1×3×518×518) does not fit in one protocol line.
#[test]
fn an_image_sized_tensor_goes_through_files() {
    let f = fixture("files");
    let shape = [1usize, 3, 518, 518];
    let data: Vec<f32> = (0..shape.iter().product()).map(|i: usize| (i % 7) as f32 - 3.0).collect();
    let bytes = floats(&data);
    let path = f.dir.join("in.f32");
    std::fs::write(&path, &bytes).unwrap();
    let job = json!({"modelPath": f.path, "modelSha256": f.sha, "licenseAccepted": true, "shape": shape,
        "dataFile": {"path": path, "sha256": sha(&bytes)}, "outputDir": f.dir});
    let mut w = start();
    for _ in 0..2 {
        let RunOutcome::Done(out) = run(&mut w, job.clone()).unwrap() else { panic!("not done") };
        assert_eq!(out["shape"], json!(shape));
        let written = std::fs::read(out["dataFile"]["path"].as_str().unwrap()).unwrap();
        let want: Vec<f32> = data.iter().map(|v| v.max(0.0)).collect();
        assert_eq!(written, floats(&want));
        assert_eq!(out["dataFile"]["sha256"], json!(sha(&written)));
        assert_eq!(out["dataFile"]["bytes"], json!(written.len()));
    }
    w.shutdown();
    // only the input, the model and the one result are left: no temporary file
    assert_eq!(std::fs::read_dir(&f.dir).unwrap().count(), 3);
}

#[test]
fn a_hostile_data_file_or_output_directory_is_refused() {
    let f = fixture("badfile");
    let bytes = floats(&[1.0, 2.0, 3.0, 4.0]);
    let path = f.dir.join("in.f32");
    std::fs::write(&path, &bytes).unwrap();
    let good = sha(&bytes);
    let zeros = "0".repeat(64);
    let base = json!({"modelPath": f.path, "modelSha256": f.sha, "licenseAccepted": true, "shape": [1, 4]});
    let file = |p: &Path, s: &str| json!({"path": p, "sha256": s});
    for (extra, why) in [
        (json!({"dataFile": file(&path, &zeros)}), "wrong hash"),
        (json!({"dataFile": file(&f.dir.join("nope"), &good)}), "missing"),
        (json!({"dataFile": file(&f.dir, &good)}), "a directory"),
        (json!({"dataFile": file(Path::new("/dev/zero"), &good)}), "a device"),
        (json!({"dataFile": file(Path::new("in.f32"), &good)}), "relative"),
        (json!({"dataFile": file(&f.path, &f.sha)}), "wrong size"),
        (json!({"dataFile": file(&path, &good), "data": [1.0, 2.0, 3.0, 4.0]}), "both"),
        (json!({}), "neither"),
        (json!({"data": [1.0, 2.0, 3.0, 4.0], "outputDir": f.dir.join("nope")}), "no directory"),
        (json!({"data": [1.0, 2.0, 3.0, 4.0], "outputDir": "."}), "relative directory"),
    ] {
        let mut job = base.clone();
        job.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let mut w = start();
        assert_eq!(run(&mut w, job).unwrap_err().kind, FailureKind::InvalidRequest, "{why}");
    }
}

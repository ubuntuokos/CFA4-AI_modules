//! The ONNX Runtime backend (X1, ADR-0021) next to the tract path, on the same tiny model made in the
//! test (`Y = Relu(X)`, no model file is committed, R6.4). Needs the `onnxruntime` feature and a
//! `libonnxruntime.so` named by `ORT_DYLIB_PATH`; without the library the tests print a note and pass.
#![cfg(feature = "onnxruntime")]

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

fn library_sha() -> String {
    let bytes = std::fs::read(std::env::var_os("ORT_DYLIB_PATH").unwrap()).unwrap();
    sha(&bytes)
}

/// `with_library`: path and the right hash; `Some(hash)` overrides the hash (a wrong or malformed one).
fn start(with_library: bool) -> Worker {
    start_with(with_library, None)
}

fn start_with(with_library: bool, hash: Option<&str>) -> Worker {
    let env = match (with_library, std::env::var("ORT_DYLIB_PATH")) {
        (true, Ok(p)) => {
            let h = hash.map_or_else(library_sha, str::to_owned);
            vec![("ORT_DYLIB_PATH".to_owned(), p), ("ORT_DYLIB_SHA256".to_owned(), h)]
        }
        _ => vec![],
    };
    let cmd = WorkerCommand { program: env!("CARGO_BIN_EXE_cfa4-ai-onnx-worker").into(), args: vec![], env };
    Worker::start(&cmd, Timeouts { ready: Duration::from_secs(20), grace: Duration::from_secs(2) }).unwrap()
}

fn run(w: &mut Worker, input: Value) -> Result<RunOutcome, cfa4_ai_workers::WorkerFailure> {
    let req = RunRequest { job_id: "j".into(), seed: 1, params: json!({}), input };
    w.run(&req, Duration::from_secs(60), &AtomicBool::new(false), |_| {})
}

fn have_library() -> bool {
    let ok = std::env::var_os("ORT_DYLIB_PATH").is_some_and(|p| std::path::Path::new(&p).is_file());
    if !ok {
        eprintln!("ORT_DYLIB_PATH does not name a libonnxruntime.so: ONNX Runtime test skipped");
    }
    ok
}

fn model_file(name: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("cfa4-onnx-ort-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let model = relu_model();
    let path = dir.join("relu.onnx");
    std::fs::write(&path, &model).unwrap();
    (path, sha(&model))
}

fn job(path: &std::path::Path, sha: &str, provider: Option<&str>) -> Value {
    let mut v = json!({"modelPath": path, "modelSha256": sha, "licenseAccepted": true, "shape": [1, 4], "data": [1.0, -2.0, 3.0, -4.0]});
    if let Some(p) = provider {
        v["provider"] = json!(p);
    }
    v
}

#[test]
fn onnx_runtime_cpu_gives_the_same_output_as_tract() {
    if !have_library() {
        return;
    }
    let (path, sha) = model_file("same");
    let mut w = start(true);
    let RunOutcome::Done(tract) = run(&mut w, job(&path, &sha, None)).unwrap() else { panic!("tract: not done") };
    let RunOutcome::Done(ort) = run(&mut w, job(&path, &sha, Some("cpu"))).unwrap() else { panic!("ort: not done") };
    assert_eq!((&tract["shape"], &tract["data"]), (&ort["shape"], &ort["data"]));
    assert_eq!(ort["data"], json!([1.0, 0.0, 3.0, 0.0]));
    assert_eq!((&tract["report"]["backend"], &ort["report"]["backend"]), (&json!("tract"), &json!("onnxruntime")));
    assert_eq!(ort["report"]["device_used"], json!("cpu"));
    w.shutdown();
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn an_unknown_provider_is_refused() {
    let (path, sha) = model_file("refuse");
    // an error ends the worker's job, so each provider gets a fresh worker
    for provider in ["rocm", "openvino", "gpu"] {
        let mut w = start(false);
        assert_eq!(run(&mut w, job(&path, &sha, Some(provider))).unwrap_err().kind, FailureKind::InvalidRequest, "{provider}");
        w.shutdown();
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_missing_runtime_library_is_an_error_line_not_a_crash() {
    let (path, sha) = model_file("nolib");
    let mut w = start(false);
    let e = run(&mut w, job(&path, &sha, Some("cpu"))).unwrap_err();
    assert_eq!(e.kind, FailureKind::ModelIntegrity);
    w.shutdown();
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_library_that_does_not_match_its_pinned_hash_is_never_loaded() {
    if !have_library() {
        return;
    }
    let (path, sha) = model_file("badlib");
    for bad in ["0".repeat(64), "not-a-hash".to_owned(), "A".repeat(64)] {
        let mut w = start_with(true, Some(&bad));
        let e = run(&mut w, job(&path, &sha, Some("cpu"))).unwrap_err();
        assert_eq!(e.kind, FailureKind::ModelIntegrity, "{bad}");
        w.shutdown();
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_library_path_without_a_pinned_hash_is_refused() {
    let Some(lib) = std::env::var_os("ORT_DYLIB_PATH") else {
        eprintln!("ORT_DYLIB_PATH is not set: test skipped");
        return;
    };
    let (path, sha) = model_file("nohash");
    let cmd = WorkerCommand {
        program: env!("CARGO_BIN_EXE_cfa4-ai-onnx-worker").into(),
        args: vec![],
        env: vec![("ORT_DYLIB_PATH".into(), lib.to_string_lossy().into_owned())],
    };
    let mut w = Worker::start(&cmd, Timeouts { ready: Duration::from_secs(20), grace: Duration::from_secs(2) }).unwrap();
    assert_eq!(run(&mut w, job(&path, &sha, Some("cpu"))).unwrap_err().kind, FailureKind::ModelIntegrity);
    w.shutdown();
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_missing_library_file_is_an_error_line() {
    let (path, sha) = model_file("nofile");
    let cmd = WorkerCommand {
        program: env!("CARGO_BIN_EXE_cfa4-ai-onnx-worker").into(),
        args: vec![],
        env: vec![("ORT_DYLIB_PATH".into(), "/nonexistent/libonnxruntime.so".into()), ("ORT_DYLIB_SHA256".into(), "0".repeat(64))],
    };
    let mut w = Worker::start(&cmd, Timeouts { ready: Duration::from_secs(20), grace: Duration::from_secs(2) }).unwrap();
    assert_eq!(run(&mut w, job(&path, &sha, Some("cpu"))).unwrap_err().kind, FailureKind::ModelIntegrity);
    w.shutdown();
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_gpu_provider_the_library_cannot_offer_is_an_error_and_never_a_cpu_run() {
    if !have_library() {
        return;
    }
    let (path, sha) = model_file("gpu");
    for provider in ["cuda", "tensorrt", "migraphx"] {
        let mut w = start(true);
        let e = run(&mut w, job(&path, &sha, Some(provider))).unwrap_err();
        assert_eq!(e.kind, FailureKind::InvalidRequest, "{provider}");
        w.shutdown();
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_migraphx_plugin_that_cannot_be_checked_is_never_loaded() {
    if !have_library() {
        return;
    }
    let (path, model_sha) = model_file("badplugin");
    let lib = std::env::var("ORT_DYLIB_PATH").unwrap();
    // the plugin path names a file that is not the recorded one, a relative one and a missing one
    for (plugin, hash) in
        [(path.to_string_lossy().into_owned(), "0".repeat(64)), ("plugin.so".into(), "0".repeat(64)), ("/nonexistent".into(), model_sha.clone())]
    {
        let env = vec![
            ("ORT_DYLIB_PATH".to_owned(), lib.clone()),
            ("ORT_DYLIB_SHA256".to_owned(), library_sha()),
            ("ORT_MIGRAPHX_EP_PATH".to_owned(), plugin.clone()),
            ("ORT_MIGRAPHX_EP_SHA256".to_owned(), hash),
        ];
        let cmd = WorkerCommand { program: env!("CARGO_BIN_EXE_cfa4-ai-onnx-worker").into(), args: vec![], env };
        let mut w = Worker::start(&cmd, Timeouts { ready: Duration::from_secs(20), grace: Duration::from_secs(2) }).unwrap();
        let e = run(&mut w, job(&path, &model_sha, Some("migraphx"))).unwrap_err();
        assert_eq!(e.kind, FailureKind::InvalidRequest, "{plugin}: {e:?}");
        w.shutdown();
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

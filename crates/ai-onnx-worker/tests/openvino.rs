//! The native OpenVINO backend (ADR-0033) next to the tract path, on the same tiny model made in the
//! test (`Y = Relu(X)`, no model file is committed, R6.4). Needs the `openvino` feature and a
//! `libopenvino_c` named by `OPENVINO_LIB_PATH`; without the library the tests print a note and pass.
//! Only the CPU device is tested: a GPU is claimed only after it is measured on one.
#![cfg(feature = "openvino")]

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

fn library() -> Option<std::path::PathBuf> {
    let path = std::env::var_os("OPENVINO_LIB_PATH").map(std::path::PathBuf::from).filter(|p| p.is_file());
    if path.is_none() {
        eprintln!("OPENVINO_LIB_PATH does not name a libopenvino_c: OpenVINO test skipped");
    }
    path
}

/// A worker with the library configured; `hash` overrides the right hash.
fn start(library: Option<&std::path::Path>, hash: Option<&str>) -> Worker {
    let env = library.map_or_else(Vec::new, |p| {
        let h = hash.map_or_else(|| sha(&std::fs::read(p).unwrap()), str::to_owned);
        vec![("OPENVINO_LIB_PATH".to_owned(), p.to_string_lossy().into_owned()), ("OPENVINO_LIB_SHA256".to_owned(), h)]
    });
    let cmd = WorkerCommand { program: env!("CARGO_BIN_EXE_cfa4-ai-onnx-worker").into(), args: vec![], env };
    Worker::start(&cmd, Timeouts { ready: Duration::from_secs(20), grace: Duration::from_secs(2) }).unwrap()
}

fn run(w: &mut Worker, input: Value) -> Result<RunOutcome, cfa4_ai_workers::WorkerFailure> {
    let req = RunRequest { job_id: "j".into(), seed: 1, params: json!({}), input };
    w.run(&req, Duration::from_secs(60), &AtomicBool::new(false), |_| {})
}

fn file(name: &str, ext: &str, bytes: &[u8]) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("cfa4-openvino-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("model.{ext}"));
    std::fs::write(&path, bytes).unwrap();
    (path, sha(bytes))
}

fn job(path: &std::path::Path, sha: &str, provider: Option<&str>) -> Value {
    let mut v = json!({"modelPath": path, "modelSha256": sha, "licenseAccepted": true, "shape": [1, 4], "data": [1.0, -2.0, 3.0, -4.0]});
    if let Some(p) = provider {
        v["provider"] = json!(p);
    }
    v
}

#[test]
fn openvino_cpu_gives_the_same_output_as_tract() {
    let Some(lib) = library() else { return };
    let (path, sha) = file("same", "onnx", &relu_model());
    let mut w = start(Some(&lib), None);
    let RunOutcome::Done(tract) = run(&mut w, job(&path, &sha, None)).unwrap() else { panic!("tract: not done") };
    // twice: the second run uses the compiled model that stayed resident
    for _ in 0..2 {
        let RunOutcome::Done(ov) = run(&mut w, job(&path, &sha, Some("openvino-cpu"))).unwrap() else { panic!("openvino: not done") };
        assert_eq!((&tract["shape"], &tract["data"]), (&ov["shape"], &ov["data"]));
        assert_eq!(ov["data"], json!([1.0, 0.0, 3.0, 0.0]));
        assert_eq!((&ov["report"]["backend"], &ov["report"]["device_used"]), (&json!("openvino"), &json!("cpu")));
    }
    w.shutdown();
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn openvino_ir_with_weights_runs_on_the_cpu() {
    let Some(lib) = library() else { return };
    // y = x + c, with c = [10, 20, 30, 40] in the weights file
    let xml = r#"<?xml version="1.0"?>
<net name="add" version="11">
  <layers>
    <layer id="0" name="x" type="Parameter" version="opset1"><data shape="1,4" element_type="f32"/>
      <output><port id="0" precision="FP32"><dim>1</dim><dim>4</dim></port></output></layer>
    <layer id="1" name="c" type="Const" version="opset1"><data element_type="f32" shape="1,4" offset="0" size="16"/>
      <output><port id="0" precision="FP32"><dim>1</dim><dim>4</dim></port></output></layer>
    <layer id="2" name="sum" type="Add" version="opset1"><data auto_broadcast="numpy"/>
      <input><port id="0"><dim>1</dim><dim>4</dim></port><port id="1"><dim>1</dim><dim>4</dim></port></input>
      <output><port id="2" precision="FP32"><dim>1</dim><dim>4</dim></port></output></layer>
    <layer id="3" name="y" type="Result" version="opset1">
      <input><port id="0"><dim>1</dim><dim>4</dim></port></input></layer>
  </layers>
  <edges>
    <edge from-layer="0" from-port="0" to-layer="2" to-port="0"/>
    <edge from-layer="1" from-port="0" to-layer="2" to-port="1"/>
    <edge from-layer="2" from-port="2" to-layer="3" to-port="0"/>
  </edges>
</net>"#;
    let weights: Vec<u8> = [10.0_f32, 20.0, 30.0, 40.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let (path, sha) = file("ir", "xml", xml.as_bytes());
    let (bin, bin_sha) = file("ir", "bin", &weights);
    let mut input = job(&path, &sha, Some("openvino-cpu"));
    input["weights"] = json!({"path": bin, "sha256": bin_sha});
    let mut w = start(Some(&lib), None);
    let RunOutcome::Done(out) = run(&mut w, input.clone()).unwrap() else { panic!("ir: not done") };
    assert_eq!(out["data"], json!([11.0, 18.0, 33.0, 36.0]));
    w.shutdown();
    input["weights"]["sha256"] = json!("0".repeat(64));
    let mut w = start(Some(&lib), None);
    assert_eq!(run(&mut w, input).unwrap_err().kind, FailureKind::ModelIntegrity);
    w.shutdown();
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_damaged_model_is_an_error_line_not_a_crash() {
    let Some(lib) = library() else { return };
    let (path, sha) = file("damaged", "onnx", b"not a model");
    let mut w = start(Some(&lib), None);
    assert_eq!(run(&mut w, job(&path, &sha, Some("openvino-cpu"))).unwrap_err().kind, FailureKind::ModelIntegrity);
    w.shutdown();
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn without_a_library_or_with_a_wrong_hash_nothing_runs() {
    let (path, sha) = file("nolib", "onnx", &relu_model());
    let mut w = start(None, None);
    let e = run(&mut w, job(&path, &sha, Some("openvino-cpu"))).unwrap_err();
    assert_eq!(e.kind, FailureKind::InvalidRequest, "{e:?}");
    w.shutdown();
    if let Some(lib) = library() {
        let mut w = start(Some(&lib), Some(&"0".repeat(64)));
        assert_eq!(run(&mut w, job(&path, &sha, Some("openvino-cpu"))).unwrap_err().kind, FailureKind::InvalidRequest);
        w.shutdown();
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
